use async_trait::async_trait;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::AppResult,
    application::{
        meetings::{
            deletion::{
                DeletionReceipt, DeletionStatus, ErasureClaim, ErasureWriter, MeetingDeletionStore,
                MemoryErasureScope,
            },
            dispatch::MeetingActor,
        },
        transport::lease::WorkerId,
    },
    domain::workflow::CompanyId,
    entities::{
        meeting::{MeetingJobId, MeetingSessionId, ScopedMeeting},
        value_objects::ObjectKey,
    },
};

use super::{
    admission::{authorized_tx, hidden, lock_settings},
    leases::{LeaseColumns, lock_company_custody},
    media::export_context,
    recording::capture_upload_context,
    transitions::{
        MeetingAuditActor, enqueue, fence_meeting_deletion_on, load_session,
        set_meeting_audit_actor_on,
    },
};

pub(super) const RETRY_LIMIT: i32 = 16;

#[derive(sqlx::FromRow)]
struct ClaimRow {
    #[sqlx(flatten)]
    lease: LeaseColumns,
    meeting_session_id: Uuid,
    generation: i64,
}

#[derive(sqlx::FromRow)]
struct DeletionScope {
    requester: Uuid,
    was_shared: bool,
    access_level: i16,
}

async fn requested_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
) -> AppResult<Option<DeletionScope>> {
    Ok(sqlx::query_as(
        "SELECT requester,was_shared,access_level FROM meeting_erasure_operations
         WHERE (company_id,meeting_session_id)=($1,$2)
         UNION ALL
         SELECT requested_by_user_id, visibility='channel_shared',access_level
         FROM meeting_sessions WHERE (company_id,id)=($1,$2) AND deletion_requested_at IS NULL",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_optional(tx)
    .await?)
}

async fn receipt_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    operation: Option<Uuid>,
) -> AppResult<DeletionReceipt> {
    let (id, done, failed): (Uuid, bool, bool) = sqlx::query_as(
        "SELECT operation.id,operation.finished_at IS NOT NULL,
           EXISTS(SELECT 1 FROM meeting_jobs AS job
             WHERE (job.company_id,job.meeting_session_id)=(operation.company_id,operation.meeting_session_id)
               AND job.action IN ('erase','leave_provider','purge_provider')
               AND job.state='failed')
           OR (operation.memory_erased_at IS NULL AND operation.memory_attempts>=$4
                  AND operation.memory_available_at<=clock_timestamp())
           OR EXISTS(SELECT 1 FROM meeting_objects AS object
             WHERE (object.company_id,object.meeting_session_id)=(operation.company_id,operation.meeting_session_id)
                AND object.state<>'purged' AND object.erasure_attempts>=$4
                AND object.erasure_available_at<=clock_timestamp())
         FROM meeting_erasure_operations AS operation
         WHERE (operation.company_id,operation.meeting_session_id)=($1,$2)
           AND ($3::uuid IS NULL OR operation.id=$3)",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .bind(operation)
    .bind(RETRY_LIMIT)
    .fetch_optional(tx)
    .await?
    .ok_or_else(hidden)?;
    let status = match (done, failed) {
        (true, _) => DeletionStatus::Deleted,
        (false, true) => DeletionStatus::AttentionRequired,
        (false, false) => DeletionStatus::Pending,
    };
    Ok(DeletionReceipt { id, status })
}

async fn authorized_deletion_tx(
    p: &PostgresPersistence,
    actor: MeetingActor,
    meeting: ScopedMeeting,
) -> AppResult<Transaction<'_, Postgres>> {
    if actor.company != meeting.company {
        return Err(hidden());
    }
    let (mut tx, authority) = authorized_tx(p, actor, None).await?;
    lock_settings(&mut tx, actor.company.as_uuid()).await?;
    load_session(&mut tx, meeting).await?.ok_or_else(hidden)?;
    let current = requested_on(&mut tx, meeting).await?.ok_or_else(hidden)?;
    let requester = current.requester == actor.user
        && i16::from(authority.access_level) >= current.access_level;
    if !(requester || (current.was_shared && authority.membership.administers_company())) {
        return Err(hidden());
    }
    Ok(tx)
}

pub(in crate::adapters::persistence) async fn request_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    actor: MeetingAuditActor,
) -> AppResult<()> {
    let session = load_session(tx, meeting).await?.ok_or_else(hidden)?;
    if session.deletion_requested_at.is_some() {
        return Ok(());
    }
    let scope = requested_on(tx, meeting).await?.ok_or_else(hidden)?;
    let generation = fence_meeting_deletion_on(tx, meeting, actor).await?;
    let company = meeting.company.as_uuid();
    let id = meeting.session.as_uuid();
    sqlx::query(
        "INSERT INTO meeting_erasure_operations(company_id,meeting_session_id,requester,was_shared,
             access_level,generation,memory_tenant,memory_provisioner)
         SELECT $1,$2,$3,$4,$5,$6,tenant.company_id,tenant.provisioner_credential_id
         FROM (SELECT 1) AS request LEFT JOIN LATERAL (
             SELECT company_id,provisioner_credential_id FROM memory_tenants WHERE company_id=$1 FOR SHARE
         ) AS tenant ON true",
    )
    .bind(company)
    .bind(id)
    .bind(scope.requester)
    .bind(scope.was_shared)
    .bind(scope.access_level)
    .bind(generation)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE threads AS thread SET subject='[Meeting transcript deleted]'
         FROM workflow_runs AS run JOIN workflow_run_meetings AS witness
             ON witness.company_id=run.company_id AND witness.run_id IN (run.id,run.lineage_root_run_id)
         WHERE (thread.company_id,thread.workflow_producer_run_id)=(run.company_id,run.id)
            AND (witness.company_id,witness.meeting_session_id)=($1,$2)",
    )
    .bind(company)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    super::calendar::erase_occurrence_on(tx, meeting).await?;
    sqlx::query(
        "UPDATE meeting_jobs SET state='cancelled',lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
         WHERE (company_id,meeting_session_id)=($1,$2)
           AND action IN ('poll_provider','inspect_audio','purge_objects','fence_capture_uploads','retire_exports')
           AND state NOT IN ('done','cancelled')",
    )
    .bind(company)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if session.provider_request_id.is_none() || session.provider_noncreation_at.is_some() {
        sqlx::query(
            "UPDATE meeting_sessions SET capture_reserved_at=NULL WHERE (company_id,id)=($1,$2)",
        )
        .bind(company)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE meeting_jobs SET state='cancelled',lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
             WHERE (company_id,meeting_session_id)=($1,$2) AND action IN ('dispatch','leave_provider','purge_provider')
               AND state NOT IN ('done','cancelled')",
        )
        .bind(company)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    } else {
        let fenced = load_session(tx, meeting).await?.ok_or_else(hidden)?;
        super::transitions::enqueue_cleanup(tx, &fenced).await?;
    }
    enqueue(tx, meeting, generation, "erase", 0).await
}

async fn owned_on(tx: &mut PgConnection, claim: ErasureClaim) -> AppResult<bool> {
    let owned: Option<Uuid> = sqlx::query_scalar(
        "SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
           ON (session.company_id,session.id,session.generation)=
              (job.company_id,job.meeting_session_id,job.generation)
         WHERE (job.company_id,job.meeting_session_id,job.generation,job.id,job.lease_owner,job.lease_execution)
            =($1,$2,$3,$4,$5,$6)
           AND job.action='erase' AND job.state='leased' AND job.lease_expires_at>clock_timestamp()
           AND session.deletion_requested_at IS NOT NULL AND session.status<>'deleted'
         FOR UPDATE OF job,session",
    )
    .bind(claim.meeting.company.as_uuid())
    .bind(claim.meeting.session.as_uuid())
    .bind(claim.generation)
    .bind(claim.lease.row.as_uuid())
    .bind(claim.lease.owner.as_uuid())
    .bind(claim.lease.execution.as_uuid())
    .fetch_optional(tx)
    .await?;
    Ok(owned.is_some())
}

#[async_trait]
impl MeetingDeletionStore for PostgresPersistence {
    async fn request(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<DeletionReceipt> {
        let mut tx = authorized_deletion_tx(self, actor, meeting).await?;
        request_on(&mut tx, meeting, MeetingAuditActor::User(actor.user)).await?;
        let receipt = receipt_on(&mut tx, meeting, None).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    async fn status(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        operation: Uuid,
    ) -> AppResult<DeletionReceipt> {
        let mut tx = authorized_deletion_tx(self, actor, meeting).await?;
        receipt_on(&mut tx, meeting, Some(operation)).await
    }

    async fn reap(&self, owner: WorkerId) -> AppResult<bool> {
        let mut tx = self.pool.begin().await?;
        // Parent teardown holds the company before locking settings. Skip its
        // company, settings and session together before installing any receipts.
        let due: Option<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT session.company_id,session.id
             FROM companies AS parent JOIN company_meeting_settings AS settings ON settings.company_id=parent.id
             JOIN meeting_sessions AS session ON session.company_id=settings.company_id
             WHERE session.deletion_requested_at IS NULL
               AND (session.erasure_reap_after IS NULL OR session.erasure_reap_after<=clock_timestamp())
               AND (EXISTS(SELECT 1 FROM meeting_company_teardowns AS teardown
                       WHERE teardown.company_id=session.company_id)
                  OR EXISTS(SELECT 1 FROM meeting_account_teardowns AS teardown WHERE teardown.user_id
                       IN (session.requested_by_user_id, session.consent_confirmed_by_user_id))
                  OR COALESCE(session.terminal_at+make_interval(days=>settings.transcript_retention_days),
                       COALESCE(session.capture_deadline_at,session.scheduled_start_at,session.created_at)
                           +interval '1 hour')<=clock_timestamp())
             ORDER BY COALESCE(session.terminal_at+make_interval(days=>settings.transcript_retention_days),
                    COALESCE(session.capture_deadline_at,session.scheduled_start_at,session.created_at)
                        +interval '1 hour'),session.id
             LIMIT 1 FOR KEY SHARE OF parent SKIP LOCKED FOR UPDATE OF settings,session SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some((company, session)) = due else {
            return Ok(false);
        };
        let meeting = ScopedMeeting {
            company: CompanyId::new(company),
            session: MeetingSessionId::new(session),
        };
        let still_due: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_sessions AS session
              JOIN company_meeting_settings AS settings ON settings.company_id=session.company_id
              WHERE (session.company_id,session.id)=($1,$2) AND session.deletion_requested_at IS NULL
                AND (EXISTS(SELECT 1 FROM meeting_company_teardowns AS teardown
                        WHERE teardown.company_id=session.company_id)
                   OR EXISTS(SELECT 1 FROM meeting_account_teardowns AS teardown WHERE teardown.user_id
                        IN (session.requested_by_user_id, session.consent_confirmed_by_user_id))
                   OR COALESCE(session.terminal_at+make_interval(days=>settings.transcript_retention_days),
                        COALESCE(session.capture_deadline_at,session.scheduled_start_at,session.created_at)
                          +interval '1 hour')<=clock_timestamp()))",
        )
        .bind(company)
        .bind(session)
        .fetch_one(&mut *tx)
        .await?;
        if still_due
            && let Err(error) = request_on(&mut tx, meeting, MeetingAuditActor::Worker(owner)).await
        {
            tx.rollback().await?;
            sqlx::query("UPDATE meeting_sessions SET erasure_reap_after=clock_timestamp()+interval '30 seconds'
                WHERE (company_id,id)=($1,$2) AND deletion_requested_at IS NULL")
                .bind(company)
                .bind(session)
                .execute(&self.pool)
                .await?;
            return Err(error);
        }
        tx.commit().await?;
        Ok(still_due)
    }

    async fn claim_erasure(&self, owner: WorkerId) -> AppResult<Option<ErasureClaim>> {
        let row: Option<ClaimRow> = sqlx::query_as(
            "WITH retired AS (
                SELECT id FROM meeting_jobs WHERE action='erase' AND state='leased'
                  AND lease_expires_at<=clock_timestamp() AND attempts>=$2
                ORDER BY lease_expires_at,id LIMIT 1 FOR UPDATE SKIP LOCKED
             ), exhausted AS (
                UPDATE meeting_jobs AS job SET state='failed',failure_code='erasure_retry_exhausted',
                   lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
                FROM retired WHERE job.id=retired.id
             ), candidate AS (
                SELECT id FROM meeting_jobs WHERE action='erase' AND attempts<$2
                  AND ((state='pending' AND available_at<=clock_timestamp())
                     OR (state='leased' AND lease_expires_at<=clock_timestamp()))
                ORDER BY CASE WHEN state='leased' THEN lease_expires_at ELSE available_at END,id
                LIMIT 1 FOR UPDATE SKIP LOCKED
             )
             UPDATE meeting_jobs AS job SET state='leased',attempts=job.attempts+1,lease_owner=$1,
                   lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
             FROM candidate WHERE job.id=candidate.id
             RETURNING job.id,job.company_id,job.meeting_session_id,job.generation,
                       job.lease_owner,job.lease_execution,job.lease_expires_at",
        )
        .bind(owner.as_uuid())
        .bind(RETRY_LIMIT)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| ErasureClaim {
            meeting: ScopedMeeting {
                company: CompanyId::new(row.lease.company_id),
                session: MeetingSessionId::new(row.meeting_session_id),
            },
            generation: row.generation,
            lease: row.lease.lease(MeetingJobId::new),
        }))
    }

    async fn erasure_live(&self, claim: ErasureClaim) -> AppResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_jobs AS job JOIN meeting_sessions AS session
                 ON (session.company_id,session.id,session.generation)=
                    (job.company_id,job.meeting_session_id,job.generation)
             WHERE (job.company_id,job.meeting_session_id,job.generation,job.id,job.lease_owner,job.lease_execution)
               =($1,$2,$3,$4,$5,$6) AND job.action='erase' AND job.state='leased'
               AND job.lease_expires_at>clock_timestamp() AND session.deletion_requested_at IS NOT NULL
               AND session.status<>'deleted')",
        ).bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid())
         .bind(claim.generation).bind(claim.lease.row.as_uuid()).bind(claim.lease.owner.as_uuid())
         .bind(claim.lease.execution.as_uuid()).fetch_one(&self.pool).await?)
    }

    async fn erasure_writers(&self, claim: ErasureClaim) -> AppResult<Vec<ErasureWriter>> {
        let mut tx = self.pool.begin().await?;
        if !owned_on(&mut tx, claim).await? {
            return Ok(Vec::new());
        }
        sqlx::query(
            "UPDATE meeting_objects SET write_settled_at=clock_timestamp()
             WHERE (company_id,meeting_session_id)=($1,$2) AND write_settled_at IS NULL
               AND encrypted_upload_session IS NULL AND write_deadline_at<=clock_timestamp()",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .execute(&mut *tx)
        .await?;
        let rows: Vec<(Uuid, Uuid, String, String, String)> = sqlx::query_as(
            "WITH ready AS (
                SELECT id FROM meeting_objects
                WHERE (company_id,meeting_session_id)=($1,$2) AND encrypted_upload_session IS NOT NULL
                  AND erasure_attempts<$3 AND erasure_available_at<=clock_timestamp()
                ORDER BY erasure_available_at,id LIMIT 4
             )
             UPDATE meeting_objects AS object SET erasure_attempts=object.erasure_attempts+1,
                 erasure_available_at=clock_timestamp()+least(2^least(object.erasure_attempts,7),180)*interval '1 second'
             FROM ready WHERE object.id=ready.id
             RETURNING object.id,object.write_attempt,object.kind,object.object_key,object.encrypted_upload_session",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(RETRY_LIMIT)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let cipher = self.credential_cipher()?;
        Ok(rows.into_iter().filter_map(|(id, execution, kind, key, envelope)| {
            let context = if kind == "audio_chunk" {
                capture_upload_context(claim.meeting, id)
            } else {
                export_context(claim.meeting, id)
            };
            let capability = match cipher.open_envelope(&context, &envelope) {
                Ok(capability) => capability,
                Err(_) => {
                    tracing::warn!(writer = %id, "Meeting writer capability could not be opened");
                    return None;
                }
            };
            Some(ErasureWriter { id, execution, key: ObjectKey::new(key), capability })
        }).collect())
    }

    async fn record_writer_fenced(
        &self,
        claim: ErasureClaim,
        writer: ErasureWriter,
    ) -> AppResult<bool> {
        let mut tx = self.pool.begin().await?;
        if !owned_on(&mut tx, claim).await? {
            return Ok(false);
        }
        let changed = sqlx::query(
            "UPDATE meeting_objects SET write_settled_at=clock_timestamp(),encrypted_upload_session=NULL,
                erasure_attempts=0,erasure_available_at=clock_timestamp()
             WHERE (company_id,meeting_session_id,id,write_attempt,object_key)=($1,$2,$3,$4,$5)
               AND encrypted_upload_session IS NOT NULL",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(writer.id)
        .bind(writer.execution)
        .bind(writer.key.as_str())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(changed != 0)
    }

    async fn erasure_keys(&self, claim: ErasureClaim) -> AppResult<Vec<ObjectKey>> {
        let mut tx = self.pool.begin().await?;
        if !owned_on(&mut tx, claim).await? {
            return Ok(Vec::new());
        }
        let keys: Vec<String> = sqlx::query_scalar(
            "WITH ready AS (
                SELECT min(id::text)::uuid AS id FROM meeting_objects
                WHERE (company_id,meeting_session_id)=($1,$2)
                GROUP BY object_key
                HAVING bool_and(write_settled_at IS NOT NULL AND encrypted_upload_session IS NULL)
                   AND bool_or(state<>'purged')
             ), page AS (
                SELECT object.id FROM ready JOIN meeting_objects AS object ON ready.id=object.id
                WHERE object.erasure_attempts<$3 AND object.erasure_available_at<=clock_timestamp()
                ORDER BY object.erasure_available_at,object.id LIMIT 8
             )
             UPDATE meeting_objects AS object SET erasure_attempts=object.erasure_attempts+1,
                erasure_available_at=clock_timestamp()+least(2^least(object.erasure_attempts,7),180)*interval '1 second'
             FROM page WHERE object.id=page.id RETURNING object.object_key",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(RETRY_LIMIT)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(keys.into_iter().map(ObjectKey::new).collect())
    }

    async fn record_key_erased(&self, claim: ErasureClaim, key: &ObjectKey) -> AppResult<bool> {
        let mut tx = self.pool.begin().await?;
        if !owned_on(&mut tx, claim).await? {
            return Ok(false);
        }
        let changed = sqlx::query(
            "UPDATE meeting_objects AS object SET state='purged'
             WHERE (object.company_id,object.meeting_session_id,object.object_key)=($1,$2,$3)
               AND state<>'purged'
               AND NOT EXISTS(SELECT 1 FROM meeting_objects AS writer
                 WHERE (writer.company_id,writer.meeting_session_id,writer.object_key)=($1,$2,$3)
                   AND (writer.write_settled_at IS NULL OR writer.encrypted_upload_session IS NOT NULL))",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(key.as_str())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(changed != 0)
    }

    async fn erasure_memory(&self, claim: ErasureClaim) -> AppResult<Option<MemoryErasureScope>> {
        let mut tx = self.pool.begin().await?;
        if !owned_on(&mut tx, claim).await? {
            return Ok(None);
        }
        let tenant: Option<(Uuid, Uuid)> = sqlx::query_as(
            "UPDATE meeting_erasure_operations SET memory_attempts=memory_attempts+1,
                 memory_available_at=clock_timestamp()+least(2^least(memory_attempts,7),180)*interval '1 second'
             WHERE (company_id,meeting_session_id,generation)=($1,$2,$3)
                AND memory_tenant IS NOT NULL AND memory_erased_at IS NULL
                AND memory_attempts<$4 AND memory_available_at<=clock_timestamp()
             RETURNING memory_tenant,memory_provisioner",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(claim.generation)
        .bind(RETRY_LIMIT)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(tenant.map(|(tenant, provisioner)| MemoryErasureScope {
            company: claim.meeting.company,
            tenant,
            provisioner,
            meeting: claim.meeting.session.as_uuid(),
        }))
    }

    async fn record_memory_erased(
        &self,
        claim: ErasureClaim,
        scope: MemoryErasureScope,
    ) -> AppResult<bool> {
        if scope.company != claim.meeting.company
            || scope.meeting != claim.meeting.session.as_uuid()
        {
            return Ok(false);
        }
        let mut tx = self.pool.begin().await?;
        if !owned_on(&mut tx, claim).await? {
            return Ok(false);
        }
        let count = sqlx::query(
            "UPDATE meeting_erasure_operations SET memory_erased_at=clock_timestamp()
             WHERE (company_id,meeting_session_id,generation,memory_tenant,memory_provisioner)=($1,$2,$3,$4,$5)
               AND memory_erased_at IS NULL",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.meeting)
        .bind(claim.generation)
        .bind(scope.tenant)
        .bind(scope.provisioner)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(count != 0)
    }

    async fn defer_memory_erasure(&self, claim: ErasureClaim) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        if !owned_on(&mut tx, claim).await? {
            return Ok(());
        }
        sqlx::query(
            "UPDATE meeting_erasure_operations SET memory_attempts=0,
                 memory_available_at=clock_timestamp()+interval '2 seconds'
             WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND memory_erased_at IS NULL",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(claim.generation)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn finish_erasure(&self, claim: ErasureClaim, progressed: bool) -> AppResult<bool> {
        let mut tx = self.pool.begin().await?;
        if !lock_company_custody(&mut tx, claim.meeting.company).await?
            || !owned_on(&mut tx, claim).await?
        {
            return Ok(false);
        }
        let derivative_progress = retire_derivatives(&mut tx, claim).await?;
        let done = finish_if_ready(&mut tx, claim).await?;
        let settled = sqlx::query(
            "UPDATE meeting_jobs SET state=CASE WHEN $5 THEN 'done' ELSE 'pending' END,
                 failure_code=NULL,
                 available_at=clock_timestamp()+CASE WHEN $6 THEN interval '0 seconds' ELSE interval '2 seconds' END,
                 attempts=0,
                 lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
             WHERE (company_id,id,lease_owner,lease_execution)=($1,$2,$3,$4)
               AND state='leased' AND lease_expires_at>clock_timestamp()",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.lease.row.as_uuid())
        .bind(claim.lease.owner.as_uuid())
        .bind(claim.lease.execution.as_uuid())
        .bind(done)
        .bind(progressed || derivative_progress)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if settled != 1 {
            return Ok(false);
        }
        tx.commit().await?;
        Ok(done)
    }
}

async fn retire_derivatives(tx: &mut PgConnection, claim: ErasureClaim) -> AppResult<bool> {
    let company = claim.meeting.company.as_uuid();
    let meeting = claim.meeting.session.as_uuid();
    let after: Option<Option<Uuid>> = sqlx::query_scalar(
        "SELECT derivative_after FROM meeting_erasure_operations
         WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND derivatives_erased_at IS NULL
         FOR UPDATE",
    )
    .bind(company).bind(meeting).bind(claim.generation)
    .fetch_optional(&mut *tx).await?;
    let Some(after) = after else {
        return Ok(false);
    };
    let next =
        crate::adapters::persistence::workflow::erase_meeting_derivatives_on(tx, claim, after)
            .await?;
    sqlx::query(
        "UPDATE meeting_erasure_operations SET derivative_after=$4,
             derivatives_erased_at=CASE WHEN $4::uuid IS NULL THEN clock_timestamp() ELSE NULL END
         WHERE (company_id,meeting_session_id,generation)=($1,$2,$3)",
    )
    .bind(company)
    .bind(meeting)
    .bind(claim.generation)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

async fn finish_if_ready(tx: &mut PgConnection, claim: ErasureClaim) -> AppResult<bool> {
    let company = claim.meeting.company.as_uuid();
    let session = claim.meeting.session.as_uuid();
    let ready: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM meeting_objects
           WHERE (company_id,meeting_session_id)=($1,$2)
             AND (state<>'purged' OR encrypted_upload_session IS NOT NULL OR write_settled_at IS NULL))
         AND NOT EXISTS (SELECT 1 FROM meeting_erasure_operations
           WHERE (company_id,meeting_session_id)=($1,$2)
             AND (derivatives_erased_at IS NULL OR (memory_tenant IS NOT NULL AND memory_erased_at IS NULL)))
         AND NOT EXISTS (SELECT 1 FROM meeting_jobs WHERE (company_id,meeting_session_id)=($1,$2)
           AND action IN ('dispatch','leave_provider','purge_provider') AND state NOT IN ('done','cancelled'))
         AND EXISTS (SELECT 1 FROM meeting_sessions AS session WHERE (session.company_id,session.id)=($1,$2)
          AND (session.provider_request_id IS NULL OR session.provider_noncreation_at IS NOT NULL
           OR (session.provider_capture_ended_at IS NOT NULL AND EXISTS (SELECT 1 FROM meeting_jobs AS purge
               WHERE (purge.company_id,purge.meeting_session_id)=($1,$2)
                 AND (purge.action,purge.state)=('purge_provider','done')))))",
    )
    .bind(company)
    .bind(session)
    .fetch_one(&mut *tx)
    .await?;
    if !ready {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE meeting_erasure_operations SET finished_at=clock_timestamp()
                 WHERE (company_id,meeting_session_id,generation)=($1,$2,$3)",
    )
    .bind(company)
    .bind(session)
    .bind(claim.generation)
    .execute(&mut *tx)
    .await?;
    set_meeting_audit_actor_on(tx, MeetingAuditActor::Worker(claim.lease.owner)).await?;
    sqlx::query("UPDATE meeting_sessions SET status='deleted',terminal_at=clock_timestamp(),
        updated_at=clock_timestamp(),requested_by_user_id=NULL,consent_confirmed_by_user_id=NULL,
        meeting_title=NULL,visibility='private_requester',channel_id=NULL,thread_id=NULL,
        capture_reserved_at=NULL,capture_deadline_at=NULL,duration_seconds=NULL,failure_reason=NULL,
        scheduled_start_at=NULL,encrypted_join_url=NULL,manifest_id=NULL,
        provider_account_id=NULL,provider_session_id=NULL,provider_request_id=NULL,
        provider_noncreation_at=NULL,provider_capture_ended_at=NULL,provider_dispatched_at=NULL,provider_event_at=NULL
        WHERE (company_id,id,generation)=($1,$2,$3)")
        .bind(company).bind(session).bind(claim.generation).execute(&mut *tx).await?;
    for statement in [
        "DELETE FROM meeting_capture_retirement WHERE (company_id,meeting_session_id)=($1,$2)",
        "DELETE FROM meeting_stt_attempts WHERE (company_id,meeting_session_id)=($1,$2)",
        "DELETE FROM meeting_transcription_pins WHERE (company_id,meeting_session_id)=($1,$2)",
        "DELETE FROM meeting_audio_chunks WHERE (company_id,meeting_session_id)=($1,$2)",
        "DELETE FROM meeting_recordings WHERE (company_id,meeting_session_id)=($1,$2)",
        "DELETE FROM meeting_manifest_entries WHERE (company_id,meeting_session_id)=($1,$2)",
        "DELETE FROM meeting_objects WHERE (company_id,meeting_session_id)=($1,$2)",
        "DELETE FROM meeting_manifests WHERE (company_id,meeting_session_id)=($1,$2)",
    ] {
        sqlx::query(statement)
            .bind(company)
            .bind(session)
            .execute(&mut *tx)
            .await?;
    }
    Ok(true)
}

pub(in crate::adapters::persistence) async fn stage_company_teardown_on(
    tx: &mut PgConnection,
    company: CompanyId,
    owner: Uuid,
) -> AppResult<bool> {
    sqlx::query(
        "INSERT INTO meeting_company_teardowns(company_id) VALUES($1) ON CONFLICT DO NOTHING",
    )
    .bind(company.as_uuid())
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE company_meeting_settings SET enabled=false,remote_enabled=false,in_person_enabled=false,revision=revision+1
        WHERE company_id=$1 AND enabled")
        .bind(company.as_uuid()).execute(&mut *tx).await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM meeting_sessions WHERE company_id=$1 AND status<>'deleted'
         AND deletion_requested_at IS NULL ORDER BY id LIMIT 32",
    )
    .bind(company.as_uuid())
    .fetch_all(&mut *tx)
    .await?;
    for id in ids {
        request_on(
            tx,
            ScopedMeeting {
                company,
                session: MeetingSessionId::new(id),
            },
            MeetingAuditActor::User(owner),
        )
        .await?;
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM meeting_sessions WHERE company_id=$1 AND status<>'deleted')",
    )
    .bind(company.as_uuid())
    .fetch_one(tx)
    .await?)
}

pub(in crate::adapters::persistence) async fn stage_account_teardown_on(
    tx: &mut PgConnection,
    user: Uuid,
) -> AppResult<bool> {
    let owned: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM companies WHERE user_id=$1 ORDER BY id")
            .bind(user)
            .fetch_all(&mut *tx)
            .await?;
    let mut pending = false;
    for company in owned {
        pending |= stage_company_teardown_on(tx, CompanyId::new(company), user).await?;
    }
    let affected: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT company_id,id FROM meeting_sessions WHERE status<>'deleted'
          AND deletion_requested_at IS NULL AND (requested_by_user_id=$1 OR consent_confirmed_by_user_id=$1)
          ORDER BY company_id,id LIMIT 32",
    ).bind(user).fetch_all(&mut *tx).await?;
    for (company, id) in affected {
        let meeting = ScopedMeeting {
            company: CompanyId::new(company),
            session: MeetingSessionId::new(id),
        };
        lock_settings(tx, company).await?;
        request_on(tx, meeting, MeetingAuditActor::User(user)).await?;
    }
    pending |= sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM meeting_sessions WHERE status<>'deleted'
            AND (requested_by_user_id=$1 OR consent_confirmed_by_user_id=$1))",
    )
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    if pending {
        sqlx::query(
            "INSERT INTO meeting_account_teardowns(user_id) VALUES($1) ON CONFLICT DO NOTHING",
        )
        .bind(user)
        .execute(tx)
        .await?;
    }
    Ok(pending)
}

impl PostgresPersistence {
    pub async fn redrive_meeting_erasure(
        &self,
        company: CompanyId,
        operation: Uuid,
        job: Uuid,
    ) -> AppResult<u64> {
        let mut tx = self.pool.begin().await?;
        let meeting: Uuid = sqlx::query_scalar(
            "SELECT meeting_session_id FROM meeting_erasure_operations
             WHERE (company_id,id)=($1,$2) AND finished_at IS NULL FOR UPDATE",
        )
        .bind(company.as_uuid())
        .bind(operation)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(hidden)?;
        let changed = sqlx::query(
            "UPDATE meeting_jobs SET state='pending',attempts=0,failure_code=NULL,available_at=clock_timestamp()
             WHERE (company_id,meeting_session_id,id)=($1,$2,$3) AND state='failed'
               AND action IN ('erase','leave_provider','purge_provider')",
        )
        .bind(company.as_uuid())
        .bind(meeting)
        .bind(job)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let changed = if changed == 0 {
            let objects = sqlx::query(
                "UPDATE meeting_objects SET erasure_attempts=0,erasure_available_at=clock_timestamp()
                 WHERE (company_id,meeting_session_id,id)=($1,$2,$3) AND state<>'purged'
                    AND erasure_attempts>=$4 AND erasure_available_at<=clock_timestamp()",
            )
            .bind(company.as_uuid()).bind(meeting).bind(job).bind(RETRY_LIMIT)
            .execute(&mut *tx).await?.rows_affected();
            let memory = sqlx::query(
                "UPDATE meeting_erasure_operations SET memory_attempts=0,memory_available_at=clock_timestamp()
                 WHERE (company_id,meeting_session_id,memory_job_id)=($1,$2,$3)
                    AND memory_attempts>=$4 AND memory_available_at<=clock_timestamp() AND memory_erased_at IS NULL",
            )
            .bind(company.as_uuid()).bind(meeting).bind(job).bind(RETRY_LIMIT)
            .execute(&mut *tx).await?.rows_affected();
            if objects + memory == 1 {
                sqlx::query("UPDATE meeting_jobs SET available_at=clock_timestamp()
                    WHERE (company_id,meeting_session_id)=($1,$2) AND action='erase' AND state='pending'")
                    .bind(company.as_uuid()).bind(meeting).execute(&mut *tx).await?;
            }
            objects + memory
        } else {
            changed
        };
        if changed != 1 {
            return Err(hidden());
        }
        tx.commit().await?;
        Ok(changed)
    }
}
