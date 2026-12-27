//! The room turn queue and its admission fence (plan 09 p03, gate 09R-P03-D1 D1.5-D1.7, D1.10,
//! r2 F4/F5/F6), the deadline sweep (D1.11) and pause/resume (D1.12). Claims are fair per company and fenced by a generation; the admission
//! transaction rechecks the thread gate, both roster tenures and the turn under that fence,
//! in the gate's lock order: `room_threads` → roster rows (`KEY SHARE`) → the turn.
use super::*;
use crate::application::workflow::message_admission::MessageIntentWorkerId;
use crate::application::workflow::room_turns::*;
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::entities::message::CanonicalMessageId;

/// An operator-style cancel, for tests that end a turn's run.
#[cfg(test)]
pub(crate) use super::controls::cancel_for_archive_on;

/// The claim's fence, held for the statement that writes under it.
const FENCE: &str = "SELECT id FROM room_turns WHERE company_id = $1 AND id = $2 \
     AND state = 'queued' AND worker_id = $3 AND claim_generation = $4 AND lease_expires_at>clock_timestamp() FOR UPDATE";

#[derive(sqlx::FromRow)]
struct TurnRow {
    company_id: Uuid,
    id: Uuid,
    claim_generation: Uuid,
    intent_id: Uuid,
    message_id: Uuid,
    channel_id: Uuid,
    thread_id: Uuid,
    binding_id: Uuid,
    binding_revision: i64,
    actor_user_id: Option<Uuid>,
    actor_standin_principal_id: Option<Uuid>,
    run_as_user_id: Option<Uuid>,
    run_as_standin_principal_id: Option<Uuid>,
    delivery_policy: String,
    correlation_id: Uuid,
    attempts: i16,
    intent_state: String,
    intent_outcome: Option<String>,
}

impl TurnRow {
    fn claimed(self, worker: MessageIntentWorkerId) -> AppResult<ClaimedTurn> {
        let precondition = if self.intent_outcome.as_deref() == Some("matched") {
            TurnPrecondition::WaitAnswered
        } else if self.intent_state == "failed" {
            TurnPrecondition::IntentFailed
        } else if (self.run_as_user_id, self.run_as_standin_principal_id)
            != (self.actor_user_id, self.actor_standin_principal_id)
        {
            TurnPrecondition::ActorChanged
        } else {
            TurnPrecondition::Admissible
        };
        Ok(ClaimedTurn {
            claim: TurnClaim {
                company: CompanyId::new(self.company_id),
                turn: self.id,
                worker,
                generation: self.claim_generation,
            },
            precondition,
            intent: self.intent_id,
            message: CanonicalMessageId::new(self.message_id),
            room: self.channel_id,
            thread: self.thread_id,
            binding: WorkflowBindingId::new(self.binding_id),
            revision: BindingRevision::new(
                u64::try_from(self.binding_revision).map_err(|_| invalid())?,
            )
            .ok_or_else(invalid)?,
            actor: binding::BindingRunAs::from_columns(
                self.actor_user_id,
                self.actor_standin_principal_id,
            )?,
            delivery_policy: DeliveryPolicy::parse(&self.delivery_policy)?,
            correlation: CorrelationId::from(self.correlation_id),
            attempts: self.attempts,
        })
    }
}

const SANDBOX_ROOM_SLOTS: i64 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoomClaimLane {
    Production,
    Sandbox,
}

async fn claim_turn_page(
    db: &mut PgConnection,
    worker: MessageIntentWorkerId,
    page: u16,
    lane: RoomClaimLane,
) -> AppResult<Vec<ClaimedTurn>> {
    // Rank eligible heads by their lane's capacity owner before selecting a page.
    let rows = sqlx::query_as::<_, TurnRow>(
        "WITH heads AS ( \
           SELECT DISTINCT ON (turn.company_id, turn.thread_id) turn.company_id, turn.id, turn.thread_id, \
             turn.intent_id, turn.available_at, turn.lease_expires_at, turn.attempts \
           FROM room_turns AS turn JOIN companies AS tenant ON tenant.id=turn.company_id \
           WHERE turn.state = 'queued' AND company_is_production(tenant.id)=$6 \
           ORDER BY turn.company_id, turn.thread_id, turn.sequence \
         ), ready AS ( \
           SELECT head.company_id, head.id, head.available_at, \
             row_number() OVER (PARTITION BY COALESCE(tenant.source_company_id, head.company_id) ORDER BY head.available_at, head.id) AS rank \
           FROM heads AS head JOIN companies AS tenant ON tenant.id=head.company_id \
           JOIN workflow_message_intents AS intent ON intent.company_id = head.company_id \
             AND intent.id = head.intent_id AND intent.state IN ('done', 'failed') \
           JOIN room_threads AS gate ON gate.company_id = head.company_id AND gate.thread_id = head.thread_id \
           WHERE NOT gate.paused AND head.available_at <= clock_timestamp() AND head.attempts < $4 \
             AND (head.lease_expires_at IS NULL OR ($6 AND head.lease_expires_at <= clock_timestamp())) \
             AND NOT EXISTS (SELECT 1 FROM room_turns AS slot WHERE slot.company_id = head.company_id \
               AND slot.thread_id = head.thread_id AND slot.state IN ('active', 'cancelling')) \
         ), picked AS ( \
           SELECT company_id, id FROM ready WHERE rank <= $3 ORDER BY available_at, id LIMIT $2 \
         ), locked AS ( \
           SELECT turn.company_id, turn.id FROM room_turns AS turn \
           JOIN picked ON picked.company_id = turn.company_id AND picked.id = turn.id \
           WHERE turn.state = 'queued' AND turn.attempts < $4 \
             AND (turn.lease_expires_at IS NULL OR ($6 AND turn.lease_expires_at <= clock_timestamp())) \
           FOR UPDATE OF turn SKIP LOCKED \
         ) \
         UPDATE room_turns AS turn SET worker_id = $1, claim_generation = gen_random_uuid(), \
           attempts = turn.attempts + 1, lease_expires_at = clock_timestamp() + make_interval(secs => $5) \
         FROM locked, workflow_message_intents AS intent, room_discussions AS discussion, \
           workflow_binding_revisions AS configuration \
         WHERE turn.company_id = locked.company_id AND turn.id = locked.id \
           AND intent.company_id = turn.company_id AND intent.id = turn.intent_id \
           AND discussion.company_id = turn.company_id AND discussion.id = turn.discussion_id \
           AND configuration.company_id = turn.company_id AND configuration.binding_id = turn.binding_id \
           AND configuration.revision = turn.binding_revision \
         RETURNING turn.company_id, turn.id, turn.claim_generation, turn.intent_id, turn.message_id, \
           turn.channel_id, turn.thread_id, turn.binding_id, turn.binding_revision, discussion.actor_user_id, discussion.actor_standin_principal_id, \
           configuration.run_as_user_id, configuration.run_as_standin_principal_id, intent.delivery_policy, intent.correlation_id, turn.attempts, \
           intent.state AS intent_state, intent.outcome AS intent_outcome",
    )
    .bind(worker.0)
    .bind(i64::from(page))
    .bind(i64::from(crate::application::workflow::message_admission::MESSAGE_INTENTS_PER_COMPANY))
    .bind(MAX_TURN_ATTEMPTS)
    .bind(ROOM_TURN_LEASE.as_secs_f64())
    .bind(lane == RoomClaimLane::Production)
    .fetch_all(db)
    .await?;
    rows.into_iter().map(|row| row.claimed(worker)).collect()
}

async fn release_expired_sandbox_turns(db: &mut PgConnection) -> AppResult<()> {
    // A locked expired turn may have an activation in flight. Keep charging its committed
    // reservation until either the activation commits or a reaper actually owns its row.
    sqlx::query(
        "WITH expired AS (
           SELECT company_id,id,claim_generation FROM room_turns
           WHERE NOT company_is_production(company_id) AND state='queued'
             AND claim_generation IS NOT NULL AND lease_expires_at<=clock_timestamp()
           ORDER BY lease_expires_at,id LIMIT $2 FOR UPDATE SKIP LOCKED
         )
         UPDATE room_turns AS turn SET
           state=CASE WHEN attempts >= $1 THEN 'failed' ELSE 'queued' END,
           reason=CASE WHEN attempts >= $1 THEN 'room.admission_failed' ELSE NULL END,
           worker_id=NULL,claim_generation=NULL,lease_expires_at=NULL
         FROM expired WHERE turn.company_id=expired.company_id AND turn.id=expired.id
           AND turn.claim_generation=expired.claim_generation",
    )
    .bind(MAX_TURN_ATTEMPTS)
    .bind(SANDBOX_ROOM_SLOTS)
    .execute(db)
    .await?;
    Ok(())
}

#[async_trait]
impl RoomTurnQueue for PostgresPersistence {
    async fn claim_turns(
        &self,
        worker: MessageIntentWorkerId,
        page: u16,
    ) -> AppResult<Vec<ClaimedTurn>> {
        let mut production = self.pool.begin().await?;
        sqlx::query(
            "WITH expired AS (
               SELECT company_id,id FROM room_turns
               WHERE company_is_production(company_id) AND state='queued'
                 AND attempts >= $1 AND lease_expires_at<=clock_timestamp()
               ORDER BY lease_expires_at,id LIMIT $2 FOR UPDATE SKIP LOCKED
             )
             UPDATE room_turns AS turn SET state='failed',reason='room.admission_failed',
               worker_id=NULL,claim_generation=NULL,lease_expires_at=NULL
             FROM expired WHERE turn.company_id=expired.company_id AND turn.id=expired.id",
        )
        .bind(MAX_TURN_ATTEMPTS)
        .bind(i64::from(page))
        .execute(&mut *production)
        .await?;
        let mut claimed =
            claim_turn_page(&mut production, worker, page, RoomClaimLane::Production).await?;
        production.commit().await?;
        let remaining = i64::from(page) - claimed.len() as i64;
        if remaining == 0 {
            return Ok(claimed);
        }
        match claim_sandbox_turn_page(&self.pool, worker, remaining, !claimed.is_empty()).await {
            Ok(sandbox) => claimed.extend(sandbox),
            Err(error) if !claimed.is_empty() => {
                tracing::warn!(worker_id=%worker.0, %error, "Sandbox room claim failed after production claim");
            }
            Err(error) => return Err(error),
        }
        Ok(claimed)
    }

    async fn turn_input(&self, turn: &ClaimedTurn) -> AppResult<serde_json::Value> {
        // Exactly the message input, so the thread-input proof holds (gate r4/r5).
        Ok(message_intents::trigger_input_on(
            &mut *self.pool.acquire().await?,
            turn.claim.company,
            turn.message,
        )
        .await?
        .to_value())
    }

    async fn settle_turn(&self, claim: TurnClaim, failed: bool, reason: &str) -> AppResult<bool> {
        settle_on(&mut *self.pool.acquire().await?, claim, failed, reason).await
    }

    async fn admit_sandbox_turn(
        &self,
        turn: &ClaimedTurn,
        input: &serde_json::Value,
    ) -> AppResult<AdmissionResult> {
        let company = turn.claim.company;
        let mut tx = self.pool.begin().await?;
        lease::lock_lease_company_on(&mut tx, company).await?;
        if !claim_holds_on(
            &mut tx,
            turn.claim,
            turn.intent,
            turn.message.as_uuid(),
            turn.room,
            turn.thread,
        )
        .await?
        {
            return Ok(AdmissionResult::Stale);
        }
        let (control, level, exact): (Uuid,i16,Option<bool>) = sqlx::query_as(
            "SELECT discussion.sandbox_control_id,message.access_level::smallint,message.content_exact
               FROM room_turns AS turn
               JOIN room_discussions AS discussion ON discussion.company_id=turn.company_id AND discussion.id=turn.discussion_id
               JOIN messages AS message ON message.company_id=turn.company_id AND message.id=turn.message_id
              WHERE turn.company_id=$1 AND turn.id=$2",
        ).bind(company.as_uuid()).bind(turn.claim.turn).fetch_one(&mut *tx).await?;
        let binding =
            binding_rows::read_binding_at(&mut tx, company, turn.binding, Some(turn.revision))
                .await?
                .ok_or_else(missing)?;
        if binding.configuration.run_as() != turn.actor || !binding.active {
            return Ok(AdmissionResult::Stale);
        }
        let run = sandbox_run::admit_on(
            &mut tx,
            sandbox_run::ControlledAdmission {
                company,
                binding: &binding.configuration,
                association: RelatedAssociation::Thread {
                    target: AddressTarget::Desk(turn.room),
                    thread_id: RelatedThreadId::new(turn.thread),
                },
                content: level.try_into().map_err(|_| invalid())?,
                exact: exact.unwrap_or(false),
                trigger: TriggerRef::new(
                    company,
                    TriggerId::new(turn.intent),
                    TriggerSource::Message {
                        message_id: turn.message,
                    },
                )
                .map_err(|_| invalid())?,
                correlation: turn.correlation.as_uuid(),
                input,
                control,
                room: Some(agent_manifest::RoomCapture::Turn),
            },
        )
        .await?;
        activate_on(&mut tx, turn.claim, run).await?;
        tx.commit().await?;
        Ok(AdmissionResult::Created(run))
    }

    async fn settle_explained(&self, claim: TurnClaim) -> AppResult<bool> {
        let mut db = self.pool.acquire().await?;
        let Some(reason) = explain_on(&mut db, claim).await? else {
            return Ok(false);
        };
        settle_on(&mut db, claim, false, reason).await
    }

    async fn defer_turn(&self, claim: TurnClaim) -> AppResult<bool> {
        let deferred = sqlx::query(&format!(
            "WITH fence AS ({FENCE}) \
             UPDATE room_turns AS turn SET worker_id = NULL, claim_generation = NULL, lease_expires_at = NULL, \
               available_at = clock_timestamp() + make_interval(secs => 2 * power(2, turn.attempts - 1)) \
             FROM fence WHERE turn.company_id = $1 AND turn.id = fence.id"
        ))
        .bind(claim.company.as_uuid())
        .bind(claim.turn)
        .bind(claim.worker.0)
        .bind(claim.generation)
        .execute(&self.pool)
        .await?;
        Ok(deferred.rows_affected() == 1)
    }

    async fn hold_turn(&self, claim: TurnClaim) -> AppResult<bool> {
        let held = sqlx::query(&format!(
            "WITH fence AS ({FENCE}) \
             UPDATE room_turns AS turn SET worker_id = NULL, claim_generation = NULL, lease_expires_at = NULL, \
               attempts = turn.attempts - 1, available_at = clock_timestamp() + {} \
             FROM fence WHERE turn.company_id = $1 AND turn.id = fence.id",
            work_limits::deferral_wait("turn.created_at")
        ))
        .bind(claim.company.as_uuid())
        .bind(claim.turn)
        .bind(claim.worker.0)
        .bind(claim.generation)
        .execute(&self.pool)
        .await?;
        Ok(held.rows_affected() == 1)
    }

    async fn cancel_turn_runs(&self, page: u16) -> AppResult<usize> {
        let targets: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT turn.company_id, turn.run_id FROM room_turns AS turn \
             JOIN workflow_runs AS run ON run.company_id = turn.company_id AND run.id = turn.run_id \
             WHERE turn.state IN ('cancelling', 'cancelled') AND run.state IN ('queued', 'running', 'waiting') \
             ORDER BY turn.company_id, turn.run_id LIMIT $1",
        )
        .bind(i64::from(page))
        .fetch_all(&self.pool)
        .await?;
        // One run whose cancellation keeps failing must not hold the slots of the runs behind it
        // (09R-P03-B1-R1-S2): each run is its own transaction, and a failure moves on.
        let mut cancelled = 0;
        for (company, run) in targets {
            let reaped = async {
                let mut tx = self.pool.begin().await?;
                cancel_turn_runs_on(&mut tx, CompanyId::new(company), &[RunId::new(run)]).await?;
                tx.commit().await?;
                AppResult::Ok(())
            }
            .await;
            match reaped {
                Ok(()) => cancelled += 1,
                Err(error) => {
                    tracing::warn!(%company, %run, error = %error, "Cancelling a room turn's run failed");
                }
            }
        }
        Ok(cancelled)
    }

    async fn expire_discussions(&self, page: u16) -> AppResult<usize> {
        let due: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT company_id, id FROM room_discussions \
             WHERE state = 'open' AND deadline <= clock_timestamp() ORDER BY deadline, company_id, id LIMIT $1",
        )
        .bind(i64::from(page))
        .fetch_all(&self.pool)
        .await?;
        // Each discussion is its own transaction, so one failure does not hold the rest.
        let mut expired = 0;
        for (company, discussion) in due {
            let swept = async {
                let mut tx = self.pool.begin().await?;
                let swept =
                    expire_discussion_on(&mut tx, CompanyId::new(company), discussion).await?;
                tx.commit().await?;
                AppResult::Ok(swept)
            }
            .await;
            match swept {
                Ok(true) => expired += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%company, %discussion, error = %error, "Expiring a room discussion failed");
                }
            }
        }
        Ok(expired)
    }
}

async fn claim_sandbox_turn_page(
    pool: &sqlx::PgPool,
    worker: MessageIntentWorkerId,
    remaining: i64,
    production_claimed: bool,
) -> AppResult<Vec<ClaimedTurn>> {
    let Some(mut sandbox) =
        persistence_bound::begin_sandbox_claim(pool, production_claimed).await?
    else {
        return Ok(Vec::new());
    };
    let acquired: bool = sqlx::query_scalar(
        "SELECT pg_try_advisory_xact_lock(hashtextextended('openbot sandbox room capacity',0))",
    )
    .fetch_one(&mut *sandbox)
    .await?;
    if !acquired {
        return Ok(Vec::new());
    }
    release_expired_sandbox_turns(&mut sandbox).await?;
    let charged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_turns WHERE NOT company_is_production(company_id)
           AND (state IN ('active','cancelling') OR (state='queued' AND claim_generation IS NOT NULL))",
    )
    .fetch_one(&mut *sandbox)
    .await?;
    let available = (SANDBOX_ROOM_SLOTS - charged).clamp(0, remaining) as u16;
    let claimed = if available > 0 {
        claim_turn_page(&mut sandbox, worker, available, RoomClaimLane::Sandbox).await?
    } else {
        Vec::new()
    };
    sandbox.commit().await?;
    Ok(claimed)
}

/// D1.11: a discussion past its deadline ends `expired`; its open turns end `room.deadline`
/// through the shared cancellation, and a live run is cancelled in the same commit, so the slot
/// frees with it. Lock order (r2 F6, r3 F12): company `FOR NO KEY UPDATE` → the active run →
/// the discussion → turns. False when there is nothing to do or the active run moved meanwhile
/// (the next pass retries).
pub(super) async fn expire_discussion_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    discussion: Uuid,
) -> AppResult<bool> {
    sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .execute(&mut **tx)
        .await?;
    let runs = discussion_runs_on(tx, company, discussion).await?;
    sqlx::query("SELECT id FROM workflow_runs WHERE company_id = $1 AND id = ANY($2) ORDER BY id FOR UPDATE")
        .bind(company.as_uuid())
        .bind(&runs)
        .execute(&mut **tx)
        .await?;
    let due: bool = sqlx::query_scalar(
        "SELECT state = 'open' AND deadline <= clock_timestamp() FROM room_discussions \
         WHERE company_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(discussion)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(false);
    if !due || discussion_runs_on(tx, company, discussion).await? != runs {
        return Ok(false);
    }
    sqlx::query(
        "SELECT cancel_room_turns($1, ARRAY(SELECT id FROM room_turns WHERE company_id = $1 \
           AND discussion_id = $2 AND state IN ('queued', 'active')), 'room.deadline')",
    )
    .bind(company.as_uuid())
    .bind(discussion)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE room_discussions SET state = 'expired', stop_reason = 'room.deadline', \
           closed_at = clock_timestamp() WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(discussion)
    .execute(&mut **tx)
    .await?;
    let runs: Vec<RunId> = runs.into_iter().map(RunId::new).collect();
    cancel_turn_runs_on(tx, company, &runs).await?;
    Ok(true)
}

/// D1.12: pause (or resume) agent work on one room thread. Authority is a person room participant
/// with a live `participate` grant, or the company owner, read under the company lock. Pause bumps
/// the pause revision, cancels the thread's open turns `room.paused`, cancels their discussions and
/// the active turn's run in the same commit; resume only bumps the revision, so cancelled turns never
/// restart. Lock order (r2 F6, r3 F12): account → company `FOR NO KEY UPDATE` → the active run →
/// `room_threads` → turns. When the active run changed between reading and locking `room_threads`,
/// the transaction rolls back and retries once, then reports a conflict.
pub(crate) async fn set_room_thread_paused(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    room: Uuid,
    thread: Uuid,
    paused: bool,
) -> AppResult<()> {
    for _ in 0..2 {
        let mut tx = super::management::begin(persistence, company, actor).await?;
        // A false attempt drops (rolls back) its transaction before the retry.
        if pause_on(&mut tx, actor, company, room, thread, paused).await? {
            tx.commit().await?;
            return Ok(());
        }
    }
    Err(AppError::Conflict(
        "The thread's agent work changed while pausing; try again.".into(),
    ))
}

/// One attempt; false when the active run moved under it.
async fn pause_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company: CompanyId,
    room: Uuid,
    thread: Uuid,
    paused: bool,
) -> AppResult<bool> {
    let allowed: Option<bool> = sqlx::query_scalar(
        "SELECT actor.role = 'owner' OR EXISTS (SELECT 1 FROM room_members AS member \
             JOIN channel_principal_grants AS permission ON permission.company_id = member.company_id \
              AND permission.channel_id = member.channel_id AND permission.principal_id = member.principal_id \
              AND permission.capability = 'participate' \
             WHERE member.company_id = company.id AND member.channel_id = $2 AND member.principal_id = actor.principal_id) \
         FROM companies AS company \
         JOIN LATERAL membership_of($3, company.id) AS actor ON true \
         JOIN channels AS room ON room.company_id = company.id \
          AND room.id = $2 AND room.kind = 'room' \
         JOIN threads AS thread ON thread.company_id = room.company_id AND thread.channel_id = room.id \
          AND thread.id = $4 \
         WHERE company.id = $1 FOR NO KEY UPDATE OF company",
    )
    .bind(company.as_uuid())
    .bind(room)
    .bind(actor.user_id())
    .bind(thread)
    .fetch_optional(&mut **tx)
    .await?;
    // Someone who may not act on the room learns nothing about it.
    if allowed != Some(true) {
        return Err(crate::use_cases::channel::channel_not_found());
    }
    // 09R-P04-D2 D2.4: an archived owning unit takes no pause change. Exact under the company row,
    // which archive takes first.
    let archived: bool = sqlx::query_scalar(
        "SELECT unit.archived_at IS NOT NULL FROM channels AS room JOIN departments AS unit \
           ON unit.company_id = room.company_id AND unit.id = room.department_id \
          WHERE room.company_id = $1 AND room.id = $2",
    )
    .bind(company.as_uuid())
    .bind(room)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(false);
    if archived {
        return Err(AppError::UnitArchived);
    }
    let run = slot_run_on(tx, company, thread).await?;
    if let Some(run) = run {
        sqlx::query("SELECT id FROM workflow_runs WHERE company_id = $1 AND id = $2 FOR UPDATE")
            .bind(company.as_uuid())
            .bind(run)
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query(
        "INSERT INTO room_threads (company_id, channel_id, thread_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(company.as_uuid())
    .bind(room)
    .bind(thread)
    .execute(&mut **tx)
    .await?;
    let current: bool = sqlx::query_scalar(
        "SELECT paused FROM room_threads WHERE company_id = $1 AND thread_id = $2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(thread)
    .fetch_one(&mut **tx)
    .await?;
    if slot_run_on(tx, company, thread).await? != run {
        return Ok(false);
    }
    if current == paused {
        return Ok(true);
    }
    sqlx::query(
        "UPDATE room_threads SET paused = $3, pause_revision = pause_revision + 1, \
           paused_by = CASE WHEN $3 THEN $4::uuid END, paused_at = CASE WHEN $3 THEN clock_timestamp() END \
         WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(company.as_uuid())
    .bind(thread)
    .bind(paused)
    .bind(actor.user_id())
    .execute(&mut **tx)
    .await?;
    if !paused {
        return Ok(true);
    }
    sqlx::query(
        "SELECT cancel_room_turns($1, ARRAY(SELECT id FROM room_turns WHERE company_id = $1 \
           AND thread_id = $2 AND state IN ('queued', 'active')), 'room.paused')",
    )
    .bind(company.as_uuid())
    .bind(thread)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE room_discussions SET state = 'cancelled', stop_reason = 'room.paused', closed_at = clock_timestamp() \
         WHERE company_id = $1 AND thread_id = $2 AND state = 'open'",
    )
    .bind(company.as_uuid())
    .bind(thread)
    .execute(&mut **tx)
    .await?;
    if let Some(run) = run {
        cancel_turn_runs_on(tx, company, &[RunId::new(run)]).await?;
    }
    Ok(true)
}

/// The runs of a discussion's active turns, in id order.
async fn discussion_runs_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    discussion: Uuid,
) -> AppResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT run_id FROM room_turns WHERE company_id = $1 AND discussion_id = $2 \
           AND state = 'active' ORDER BY run_id",
    )
    .bind(company.as_uuid())
    .bind(discussion)
    .fetch_all(&mut **tx)
    .await?)
}

/// The run of the turn holding a thread's agent slot, if any.
async fn slot_run_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    thread: Uuid,
) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2 \
           AND state IN ('active', 'cancelling')",
    )
    .bind(company.as_uuid())
    .bind(thread)
    .fetch_optional(&mut **tx)
    .await?
    .flatten())
}

/// After a roster removal commits: cancel the runs its cancelled turns left live, so the slot frees
/// without waiting for the room pass (09R-P03-D1 r2 F5). Best effort; the pass retries.
pub(crate) async fn reap_company_on(persistence: &PostgresPersistence, company: CompanyId) {
    let reaped = async {
        let runs: Vec<Uuid> = sqlx::query_scalar(
            "SELECT turn.run_id FROM room_turns AS turn \
             JOIN workflow_runs AS run ON run.company_id = turn.company_id AND run.id = turn.run_id \
             WHERE turn.company_id = $1 AND turn.state IN ('cancelling', 'cancelled') \
               AND run.state IN ('queued', 'running', 'waiting') ORDER BY turn.run_id LIMIT $2",
        )
        .bind(company.as_uuid())
        .bind(i64::from(REAP_PAGE))
        .fetch_all(&persistence.pool)
        .await?;
        if runs.is_empty() {
            return Ok::<_, AppError>(());
        }
        let mut tx = persistence.pool.begin().await?;
        let runs: Vec<RunId> = runs.into_iter().map(RunId::new).collect();
        cancel_turn_runs_on(&mut tx, company, &runs).await?;
        tx.commit().await?;
        Ok(())
    }
    .await;
    if let Err(error) = reaped {
        tracing::warn!(company_id = %company.as_uuid(), error = %error,
            "Cancelling the runs of removed room members failed; the room pass retries");
    }
}

/// Cancel runs of turns that were cancelled while their run was live (D1.7, r2 F5): the company
/// row `FOR NO KEY UPDATE` first, as controls and archive take it before runs (r3 F12), then
/// each run as its actor, so the run history names who ended it.
pub(crate) async fn cancel_turn_runs_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    runs: &[RunId],
) -> AppResult<()> {
    sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .execute(&mut **tx)
        .await?;
    let mut runs = runs.to_vec();
    runs.sort_by_key(|run| run.as_uuid());
    for run in runs {
        let actor: Option<Uuid> = sqlx::query_scalar(
            "SELECT run.actor_id FROM workflow_runs AS run JOIN room_turns AS turn \
               ON turn.company_id = run.company_id AND turn.run_id = run.id \
             WHERE run.company_id = $1 AND run.id = $2 AND turn.state IN ('cancelling', 'cancelled')",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(actor) = actor {
            controls::cancel_for_archive_on(
                tx,
                company,
                run,
                WorkflowActor::authenticated(actor).map_err(|_| invalid())?,
            )
            .await?;
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Explanation {
    held: bool,
    paused: bool,
    stale: bool,
    room_use: bool,
    actor_user_id: Option<Uuid>,
    actor_standin_principal_id: Option<Uuid>,
    channel_id: Uuid,
}

/// Why a turn whose admission found nothing to run cannot run (D1.4, D1.5), in the order the
/// admission fence checks them; `None` while the claim no longer holds the turn: a lapsed lease is
/// reclaimed, never refused (09R-P03-B1-R1-F4). An unclaimed row has NULL claim columns, so `held`
/// is coalesced to false rather than failing the decode (09R-P03-B1-R2-F1).
async fn explain_on(db: &mut PgConnection, claim: TurnClaim) -> AppResult<Option<&'static str>> {
    let Some(facts) = sqlx::query_as::<_, Explanation>(
        "SELECT COALESCE(turn.state = 'queued' AND turn.worker_id = $3 AND turn.claim_generation = $4 \
                 AND turn.lease_expires_at > clock_timestamp(), false) AS held, \
               (gate.paused OR gate.pause_revision <> turn.pause_revision) AS paused, \
               (binding.id IS NULL OR NOT binding.active OR binding.configuration_revision <> turn.binding_revision \
                 OR settings.revision IS DISTINCT FROM turn.settings_revision) AS stale, \
               EXISTS (SELECT 1 FROM membership_of(discussion.actor_user_id, turn.company_id) AS actor \
                 WHERE actor.role = 'owner' OR EXISTS (SELECT 1 FROM room_members AS member \
                   WHERE member.company_id = turn.company_id AND member.channel_id = turn.channel_id \
                     AND member.principal_id = actor.principal_id)) AS room_use, \
               discussion.actor_user_id,discussion.actor_standin_principal_id, turn.channel_id \
         FROM room_turns AS turn \
         JOIN room_threads AS gate ON gate.company_id = turn.company_id AND gate.thread_id = turn.thread_id \
         JOIN room_discussions AS discussion ON discussion.company_id = turn.company_id \
           AND discussion.id = turn.discussion_id \
         LEFT JOIN workflow_bindings AS binding ON binding.company_id = turn.company_id AND binding.id = turn.binding_id \
         LEFT JOIN channel_reply_settings AS settings ON settings.company_id = turn.company_id \
           AND settings.channel_id = turn.channel_id AND settings.member_principal_id = turn.member_principal_id \
         WHERE turn.company_id = $1 AND turn.id = $2",
    )
    .bind(claim.company.as_uuid())
    .bind(claim.turn)
    .bind(claim.worker.0)
    .bind(claim.generation)
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(None);
    };
    if !facts.held {
        return Ok(None);
    }
    if facts.paused {
        return Ok(Some("room.paused"));
    }
    if facts.stale {
        return Ok(Some("room.stale_binding"));
    }
    // Room use, then the unit management `authorize_association_on` requires (D1.4).
    let association = RelatedAssociation::Channel(RelatedChannelId::new(facts.channel_id));
    let allowed = match binding::BindingRunAs::from_columns(
        facts.actor_user_id,
        facts.actor_standin_principal_id,
    )? {
        binding::BindingRunAs::User(actor) => {
            facts.room_use
                && management::association_role_on(db, claim.company, actor, association)
                    .await?
                    .is_some()
        }
        binding::BindingRunAs::StandIn(standin) => {
            bindings::check_standin_association_on(db, claim.company, standin, association)
                .await
                .is_ok()
        }
    };
    if !allowed {
        return Ok(Some("room.actor_unauthorized"));
    }
    Ok(Some("room.unavailable"))
}

async fn settle_on(
    db: &mut PgConnection,
    claim: TurnClaim,
    failed: bool,
    reason: &str,
) -> AppResult<bool> {
    let settled = sqlx::query(&format!(
        "WITH fence AS ({FENCE}) \
         UPDATE room_turns AS turn SET state = $5, reason = $6, worker_id = NULL, \
           claim_generation = NULL, lease_expires_at = NULL \
         FROM fence WHERE turn.company_id = $1 AND turn.id = fence.id"
    ))
    .bind(claim.company.as_uuid())
    .bind(claim.turn)
    .bind(claim.worker.0)
    .bind(claim.generation)
    .bind(if failed { "failed" } else { "refused" })
    .bind(reason)
    .execute(db)
    .await?;
    Ok(settled.rows_affected() == 1)
}

/// The admission transaction's fence for a room turn (D1.6, C001 r2): the thread gate as a
/// reader, the agent's and the initiator's roster tenures and the actor's own roster row `FOR KEY
/// SHARE`, then the turn under its claim, its actor still the owner or a person member (D1.4), still queued, unpaused at its pause revision, in an open discussion, for this intent,
/// message and thread. A roster deletion that committed first already cancelled the turn; one in
/// flight waits for this transaction.
pub(super) async fn claim_holds_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: TurnClaim,
    intent: Uuid,
    message: Uuid,
    room: Uuid,
    thread: Uuid,
) -> AppResult<bool> {
    let company = claim.company.as_uuid();
    sqlx::query(
        "SELECT thread_id FROM room_threads WHERE company_id = $1 AND thread_id = $2 FOR SHARE",
    )
    .bind(company)
    .bind(thread)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "SELECT member.id FROM room_turns AS turn \
         JOIN room_discussions AS discussion ON discussion.company_id = turn.company_id \
           AND discussion.id = turn.discussion_id \
         JOIN room_members AS member ON member.company_id = turn.company_id \
           AND (member.id IN (turn.member_id, discussion.initiator_member_id) \
             OR (member.channel_id = turn.channel_id AND member.principal_id = discussion.actor_standin_principal_id) \
             OR (member.channel_id = turn.channel_id AND member.principal_id IN (SELECT person.id \
               FROM principals AS person WHERE person.company_id = turn.company_id \
                 AND person.kind = 'person' AND person.user_id = discussion.actor_user_id))) \
         WHERE turn.company_id = $1 AND turn.id = $2 ORDER BY member.id FOR KEY SHARE OF member",
    )
    .bind(company)
    .bind(claim.turn)
    .execute(&mut **tx)
    .await?;
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT turn.id FROM room_turns AS turn \
         JOIN room_threads AS gate ON gate.company_id = turn.company_id AND gate.thread_id = turn.thread_id \
         JOIN room_discussions AS discussion ON discussion.company_id = turn.company_id \
           AND discussion.id = turn.discussion_id \
         WHERE turn.company_id = $1 AND turn.id = $2 AND turn.state = 'queued' AND turn.worker_id = $3 \
           AND turn.claim_generation = $4 AND turn.lease_expires_at > clock_timestamp() \
           AND turn.intent_id = $5 AND turn.message_id = $6 AND turn.channel_id = $7 AND turn.thread_id = $8 \
           AND NOT gate.paused AND gate.pause_revision = turn.pause_revision AND discussion.state = 'open' \
           AND EXISTS (SELECT 1 FROM room_members AS member WHERE member.company_id = turn.company_id \
             AND member.id = turn.member_id) \
           AND (EXISTS (SELECT 1 FROM room_members AS member WHERE member.company_id = turn.company_id \
               AND member.id = discussion.initiator_member_id) \
             OR (discussion.initiator_member_id IS NULL AND EXISTS (SELECT 1 FROM companies AS company \
               JOIN principals AS person ON person.company_id = company.id AND person.user_id = company.user_id \
               WHERE company.id = turn.company_id AND person.id = discussion.initiator_principal_id))) \
           AND ((discussion.actor_user_id IS NOT NULL AND EXISTS (SELECT 1 FROM membership_of(discussion.actor_user_id, turn.company_id) AS actor \
             WHERE actor.role = 'owner' OR EXISTS (SELECT 1 FROM room_members AS member \
               WHERE member.company_id = turn.company_id AND member.channel_id = turn.channel_id \
                 AND member.principal_id = actor.principal_id))) OR \
             (discussion.sandbox_control_id IS NOT NULL AND discussion.initiator_member_id IS NOT NULL \
              AND EXISTS (SELECT 1 FROM room_members AS roster \
                JOIN department_members AS actor ON actor.company_id=roster.company_id AND actor.id=roster.root_membership_id \
                JOIN workflow_binding_revisions AS config ON config.company_id=turn.company_id AND config.binding_id=turn.binding_id AND config.revision=turn.binding_revision \
               WHERE roster.company_id=turn.company_id AND roster.channel_id=turn.channel_id AND roster.member_kind='standin' \
                 AND roster.principal_id=discussion.actor_standin_principal_id AND roster.root_membership_id=discussion.actor_standin_membership_id \
                 AND config.run_as_standin_principal_id=roster.principal_id AND config.run_as_standin_membership_id=actor.id))) \
         FOR UPDATE OF turn",
    )
    .bind(company)
    .bind(claim.turn)
    .bind(claim.worker.0)
    .bind(claim.generation)
    .bind(intent)
    .bind(message)
    .bind(room)
    .bind(thread)
    .fetch_optional(&mut **tx)
    .await?
    .is_some())
}

/// Under a held fence: the turn takes the thread's agent slot with its run and becomes the
/// run's response owner, in the admission transaction (D1.6).
pub(super) async fn activate_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: TurnClaim,
    run: RunId,
) -> AppResult<()> {
    let (binding, revision): (Uuid, i64) = sqlx::query_as(
        "UPDATE room_turns SET state = 'active', run_id = $3, worker_id = NULL, claim_generation = NULL, \
           lease_expires_at = NULL WHERE company_id = $1 AND id = $2 AND state = 'queued' AND worker_id=$4 AND claim_generation=$5 \
         RETURNING binding_id, binding_revision",
    )
    .bind(claim.company.as_uuid())
    .bind(claim.turn)
    .bind(run.as_uuid()).bind(claim.worker.0).bind(claim.generation)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO channel_reply_runs (company_id, owner_kind, room_turn_id, run_id, binding_id, binding_revision) \
         VALUES ($1, 'room_turn', $2, $3, $4, $5)",
    )
    .bind(claim.company.as_uuid())
    .bind(claim.turn)
    .bind(run.as_uuid())
    .bind(binding)
    .bind(revision)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Under a held fence: a workflow refusal settles the turn, in the admission transaction.
pub(super) async fn refuse_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: TurnClaim,
    reason: &str,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE room_turns SET state = 'refused', reason = $3, worker_id = NULL, claim_generation = NULL, \
           lease_expires_at = NULL WHERE company_id = $1 AND id = $2 AND state = 'queued'",
    )
    .bind(claim.company.as_uuid())
    .bind(claim.turn)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The turn's own intent and message: the run's trigger, for the thread-input proof (r5 F13).
pub(super) async fn proves_trigger_on(
    db: &mut PgConnection,
    claim: TurnClaim,
    intent: Uuid,
    message: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM room_turns WHERE company_id = $1 AND id = $2 \
           AND intent_id = $3 AND message_id = $4)",
    )
    .bind(claim.company.as_uuid())
    .bind(claim.turn)
    .bind(intent)
    .bind(message)
    .fetch_one(db)
    .await?)
}

/// D1.7: a room thread's discussions, open ones first and then the newest, at most `limit`, with
/// their turns and shared limits. The token figures use the allowance's own rule (settled
/// input+output, unsettled reservations); the caller has authorized the viewer as a room reader.
pub(crate) async fn room_discussions(
    persistence: &PostgresPersistence,
    company: Uuid,
    room: Uuid,
    thread: Uuid,
    limit: usize,
) -> AppResult<Vec<crate::entities::channel::RoomDiscussion>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        root_message_id: Uuid,
        state: String,
        stop_reason: Option<String>,
        deadline: chrono::DateTime<chrono::Utc>,
        created_at: chrono::DateTime<chrono::Utc>,
        closed_at: Option<chrono::DateTime<chrono::Utc>>,
        turns_reserved: i16,
        settled: i64,
        reserved: i64,
    }
    #[derive(sqlx::FromRow)]
    struct TurnRow {
        discussion_id: Uuid,
        member_principal_id: Uuid,
        sequence: Option<i64>,
        state: String,
        reason: Option<String>,
    }
    let mut db = persistence.pool().acquire().await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT discussion.id, discussion.root_message_id, discussion.state, discussion.stop_reason, \
           discussion.deadline, discussion.created_at, discussion.closed_at, discussion.turns_reserved, \
           COALESCE(sum(usage.input_tokens + usage.output_tokens) FILTER (WHERE usage.settled_at IS NOT NULL), 0)::bigint AS settled, \
           COALESCE(sum(usage.reserved_input + usage.reserved_output) FILTER (WHERE usage.settled_at IS NULL), 0)::bigint AS reserved \
         FROM room_discussions AS discussion \
         LEFT JOIN room_turns AS turn ON turn.company_id = discussion.company_id \
           AND turn.discussion_id = discussion.id AND turn.run_id IS NOT NULL \
         LEFT JOIN model_usage_calls AS usage ON usage.company_id = turn.company_id AND usage.root_run_id = turn.run_id \
         WHERE discussion.company_id = $1 AND discussion.channel_id = $2 AND discussion.thread_id = $3 \
         GROUP BY discussion.company_id, discussion.id \
         ORDER BY discussion.state <> 'open', discussion.created_at DESC, discussion.id LIMIT $4",
    )
    .bind(company)
    .bind(room)
    .bind(thread)
    .bind(i64::try_from(limit).unwrap_or(i64::MAX))
    .fetch_all(&mut *db)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let turns: Vec<TurnRow> = sqlx::query_as(
        "SELECT discussion_id, member_principal_id, sequence, state, reason FROM room_turns \
         WHERE company_id = $1 AND discussion_id = ANY($2) ORDER BY sequence, id",
    )
    .bind(company)
    .bind(&ids)
    .fetch_all(&mut *db)
    .await?;
    let allowance = i64::try_from(DISCUSSION_TOKEN_ALLOWANCE).map_err(|_| invalid())?;
    Ok(rows
        .into_iter()
        .map(|row| crate::entities::channel::RoomDiscussion {
            id: row.id,
            root_message_id: row.root_message_id,
            state: row.state,
            stop_reason: row.stop_reason,
            deadline: row.deadline,
            created_at: row.created_at,
            closed_at: row.closed_at,
            turns_used: row.turns_reserved,
            turns_left: MAX_DISCUSSION_TURNS - row.turns_reserved,
            tokens_settled: row.settled,
            tokens_reserved: row.reserved,
            allowance_left: allowance.saturating_sub(row.settled + row.reserved).max(0),
            turns: turns
                .iter()
                .filter(|turn| turn.discussion_id == row.id)
                .map(|turn| crate::entities::channel::RoomDiscussionTurn {
                    member_principal_id: crate::entities::transport::PrincipalId::new(
                        turn.member_principal_id,
                    ),
                    sequence: turn.sequence,
                    state: turn.state.clone(),
                    reason: turn.reason.clone(),
                })
                .collect(),
        })
        .collect())
}
