use super::*;
use admission_binding::SourceKey;

/// An admission captures a finite deadline once; replay never renews it. Runtime
/// cancellation/deadline transitions belong to the later execution owner.
pub(super) const ADMISSION_DEADLINE_SECONDS: i32 = 24 * 60 * 60;
/// Learning analysis passes carry a 7-day human review window (`plan/.archive/feedback-learning/03`), so
/// their admitted run window stays open for 8 days and never clamps the review deadline.
pub(super) const LEARNING_PASS_DEADLINE_SECONDS: i32 = 8 * 24 * 60 * 60;

#[async_trait]
impl WorkflowAdmission for PostgresPersistence {
    #[tracing::instrument(skip_all, fields(company=%command.company_id().as_uuid(), run=%command.proposed_run_id().as_uuid(), correlation=%command.causality().correlation_id().as_uuid()))]
    async fn admit(&self, command: &PreparedAdmission) -> AppResult<AdmissionResult> {
        agent_history_sessions::check_manual(command)?;
        let private: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM native_mcp_brokers WHERE company_id=$1 AND version_id=$2)",
        )
        .bind(command.company_id().as_uuid())
        .bind(command.version_id().as_uuid())
        .fetch_one(&self.pool)
        .await?;
        if private {
            return Err(missing());
        }
        super::meta_financial::admit(self, command).await?;
        #[cfg(test)]
        Box::pin(protected_writer_fixture::pause(command)).await;

        let mut tx = self.pool.begin().await?;
        if command.admission_claim().is_some() {
            sqlx::query("SET LOCAL lock_timeout = '5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout = '20s'")
                .execute(&mut *tx)
                .await?;
        }
        refuse_archived_desk_on(&mut tx, command.company_id(), command.association()).await?;
        management::authorize_association_on(
            &mut tx,
            command.company_id(),
            command.actor(),
            command.association(),
        )
        .await?;
        if !matches!(command.admission_claim(), Some(AdmissionClaim::Message(_))) {
            association::authorize_association(
                &mut tx,
                command.company_id(),
                command.actor(),
                command.association(),
            )
            .await?;
        }
        admission_binding::verify_writer_target(&mut tx, command).await?;
        let external_trigger = admission_source::authorize(&mut tx, command).await?;
        if !claim_holds(&mut tx, command).await? {
            tx.rollback().await?;
            return Ok(AdmissionResult::Stale);
        }
        let source = SourceKey::from_trigger(command.trigger());
        if let Some(replay) = admission_refusal::resolve_on(&mut tx, command, &source).await? {
            return finish_refusal_replay(tx, command, replay).await;
        }
        if let Some(result) = admission_replay::resolve(&mut tx, command, &source).await? {
            if let AdmissionResult::Replayed(run) = result
                && !settle_claim(&mut tx, command, run).await?
            {
                tx.rollback().await?;
                return Ok(AdmissionResult::Stale);
            }
            tx.commit().await?;
            return Ok(result);
        }
        if command.mode() == AdmissionMode::ReplayOnly {
            tx.rollback().await?;
            return Ok(AdmissionResult::Stale);
        }
        if let Some(ext) = &external_trigger
            && ext.status != crate::domain::workflow::ExternalTriggerStatus::Active
        {
            tx.rollback().await?;
            return Err(missing());
        }
        let predecessor = super::google_selection::predecessor_on(&mut tx, command).await?;
        if !verify_current(&mut tx, command).await? {
            tx.rollback().await?;
            if command.protection().is_some() {
                return Err(admission_binding::selection_changed());
            }
            return Ok(AdmissionResult::Stale);
        }
        if command.rerun_of().is_some() {
            admission_source::check_rerun_candidate(&mut tx, command.binding().bundle()).await?;
        }
        super::google_selection::verify_on(&mut tx, command, predecessor).await?;
        authorize_token_reviewers(&mut tx, command).await?;
        let reach =
            resources::association_reach_on(&mut tx, command.company_id(), command.association())
                .await?;
        resources::check_readiness(
            &mut tx,
            resources::ReadinessSelection::of(
                command.binding().as_ref(),
                reach,
                crate::app_error::UnitCheckStage::Admission,
            ),
        )
        .await?;
        let limits = work_limits::company_on(&mut tx, command.company_id()).await?;
        if let Some(ext) = &external_trigger {
            external_triggers::check_quotas_on(&mut tx, command, ext, limits.trigger_runs).await?;
        }
        work_limits::check_queue_on(&mut tx, command.company_id(), limits.queued_runs).await?;
        if let Err(error) = admission_write::create(&mut tx, command, &source).await {
            if let AppError::WorkflowRole(refusal) = &error {
                if !admission_refusal::record_on(&mut tx, command, &source, refusal).await? {
                    tx.rollback().await?;
                    return Ok(AdmissionResult::Stale);
                }
                tx.commit().await?;
            }
            return Err(error);
        }
        if let Some(ext) = &external_trigger {
            external_triggers::record_firing_on(
                &mut tx,
                command.company_id(),
                ext,
                command.proposed_run_id(),
            )
            .await?;
        }
        if !settle_claim(&mut tx, command, command.proposed_run_id()).await? {
            tx.rollback().await?;
            return Ok(AdmissionResult::Stale);
        }
        tx.commit().await?;
        tracing::info!("Workflow admission committed");
        Ok(AdmissionResult::Created(command.proposed_run_id()))
    }
}

pub(super) async fn claim_holds(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
) -> AppResult<bool> {
    let Some(claim) = command.admission_claim() else {
        return Ok(true);
    };
    match claim {
        AdmissionClaim::MetaReviewRerun(_) => Ok(true),
        AdmissionClaim::Message(claim) => {
            if claim.company != command.company_id()
                || claim.intent != command.trigger().trigger_id().as_uuid()
            {
                return Ok(false);
            }
            let TriggerSource::Message { message_id } = command.trigger().source() else {
                return Ok(false);
            };
            let RelatedAssociation::Thread { target, thread_id } = command.association() else {
                return Ok(false);
            };
            Ok(sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM workflow_message_intents WHERE company_id=$1 AND id=$2 \
                 AND state='claimed' AND worker_id=$3 AND claim_generation=$4 \
                 AND message_id=$5 AND channel_id IS NOT DISTINCT FROM $6::uuid AND thread_id=$7 \
                 AND principal_id IS NOT DISTINCT FROM $8::uuid \
                 AND lease_expires_at > clock_timestamp() FOR UPDATE",
            )
            .bind(claim.company.as_uuid())
            .bind(claim.intent)
            .bind(claim.worker.0)
            .bind(claim.generation)
            .bind(message_id.as_uuid())
            .bind(target.desk_id())
            .bind(thread_id.as_uuid())
            .bind(target.principal_id().map(|id| id.as_uuid()))
            .fetch_optional(&mut **tx)
            .await?
            .is_some())
        }
        AdmissionClaim::RoomTurn(claim) => {
            if claim.company != command.company_id() {
                return Ok(false);
            }
            let TriggerSource::Message { message_id } = command.trigger().source() else {
                return Ok(false);
            };
            let RelatedAssociation::Thread { target, thread_id } = command.association() else {
                return Ok(false);
            };
            let Some(room) = target.desk_id() else {
                return Ok(false);
            };
            room_turns::claim_holds_on(
                tx,
                *claim,
                command.trigger().trigger_id().as_uuid(),
                message_id.as_uuid(),
                room,
                thread_id.as_uuid(),
            )
            .await
        }
        AdmissionClaim::Schedule(claim) => {
            if claim.company != command.company_id()
                || claim.occurrence != command.trigger().trigger_id().as_uuid()
            {
                return Ok(false);
            }
            Ok(sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM schedule_runs WHERE company_id=$1 AND id=$2 \
                 AND materialization_status='materializing' AND materialization_worker_id=$3 \
                 AND materialization_generation=$4 AND materialization_lock_expires_at > clock_timestamp() FOR UPDATE",
            ).bind(claim.company.as_uuid()).bind(claim.occurrence).bind(claim.worker.0)
                .bind(claim.generation).fetch_optional(&mut **tx).await?.is_some())
        }
        AdmissionClaim::Meeting(selection) => meeting_claim_holds(tx, command, selection).await,
        AdmissionClaim::ExternalTrigger(claim) => {
            if claim.company != command.company_id() {
                return Ok(false);
            }
            let matches_source = match (claim.trigger_kind, command.trigger().source()) {
                (
                    WorkflowTriggerKind::Webhook,
                    TriggerSource::Webhook {
                        trigger_id,
                        delivery_id,
                    },
                ) => {
                    trigger_id.as_uuid() == claim.trigger_row_id
                        && claim.watcher_lease.is_none()
                        && claim
                            .delivery_lease
                            .is_none_or(|fence| fence.delivery_id == delivery_id.as_uuid())
                }
                (
                    WorkflowTriggerKind::ChangeWatch,
                    TriggerSource::ChangeWatch { watcher_id, .. },
                ) => {
                    watcher_id.as_uuid() == claim.trigger_row_id
                        && claim.delivery_lease.is_none()
                        && claim
                            .watcher_lease
                            .as_deref()
                            .is_none_or(|fence| fence.watcher_id == watcher_id.as_uuid())
                }
                _ => false,
            };
            if !matches_source {
                return Ok(false);
            }
            if let Some(fence) = claim.delivery_lease {
                if command.trigger().trigger_id().as_uuid() != fence.delivery_id {
                    return Ok(false);
                }
                return Ok(sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM workflow_webhook_deliveries \
                     WHERE company_id = $1 AND id = $2 AND trigger_id = $3 \
                       AND status = 'processing' \
                       AND execution_id = $4 AND owner_worker_id = $5 \
                       AND lock_expires_at > clock_timestamp() \
                     FOR UPDATE",
                )
                .bind(claim.company.as_uuid())
                .bind(fence.delivery_id)
                .bind(claim.trigger_row_id)
                .bind(fence.execution_id)
                .bind(fence.owner_worker_id)
                .fetch_optional(&mut **tx)
                .await?
                .is_some());
            }
            if let Some(fence) = claim.watcher_lease.as_deref() {
                return Ok(sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM workflow_change_watchers \
                     WHERE company_id = $1 AND id = $2 \
                       AND status = 'active' \
                       AND lease_owner_worker_id = $3 \
                       AND lease_generation = $4 \
                       AND lease_expires_at > clock_timestamp() \
                     FOR UPDATE",
                )
                .bind(claim.company.as_uuid())
                .bind(fence.watcher_id)
                .bind(fence.owner_worker_id)
                .bind(fence.lease_generation)
                .fetch_optional(&mut **tx)
                .await?
                .is_some());
            }
            Ok(true)
        }
    }
}

async fn finish_refusal_replay(
    mut tx: Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    replay: admission_refusal::RefusalReplay,
) -> AppResult<AdmissionResult> {
    match replay {
        admission_refusal::RefusalReplay::Conflict => Ok(AdmissionResult::Conflict),
        admission_refusal::RefusalReplay::Refused { refusal, revision } => {
            if !admission_refusal::settle_replay_on(&mut tx, command, &refusal, revision).await? {
                tx.rollback().await?;
                return Ok(AdmissionResult::Stale);
            }
            tx.commit().await?;
            Err(AppError::WorkflowRole(refusal))
        }
    }
}

async fn settle_claim(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    run: RunId,
) -> AppResult<bool> {
    if !claim_holds(tx, command).await? {
        return Ok(false);
    }
    match command.admission_claim() {
        None => Ok(true),
        Some(AdmissionClaim::MetaReviewRerun(_)) => Ok(true),
        Some(AdmissionClaim::Message(claim)) => {
            sqlx::query(
                "INSERT INTO workflow_message_intent_bindings \
                 (company_id,intent_id,binding_id,binding_revision,outcome,run_id) \
                 VALUES ($1,$2,$3,$4,'admitted',$5) \
                 ON CONFLICT (company_id,intent_id,binding_id) DO NOTHING",
            )
            .bind(claim.company.as_uuid())
            .bind(claim.intent)
            .bind(command.binding().id().as_uuid())
            .bind(i64::try_from(command.binding().revision().get()).map_err(|_| invalid())?)
            .bind(run.as_uuid())
            .execute(&mut **tx)
            .await?;
            channel_reply::link_run(tx, command, run).await?;
            Ok(true)
        }
        Some(AdmissionClaim::RoomTurn(claim)) => {
            room_turns::activate_on(tx, *claim, run).await?;
            Ok(true)
        }
        Some(AdmissionClaim::Schedule(claim)) => {
            sqlx::query(
                "UPDATE schedule_runs SET run_id=$3, last_error=NULL, \
                 materialization_status='materialized', materialization_worker_id=NULL, \
                 materialization_generation=NULL, materialization_locked_at=NULL, \
                 materialization_lock_expires_at=NULL, updated_at=clock_timestamp() \
                 WHERE company_id=$1 AND id=$2",
            )
            .bind(claim.company.as_uuid())
            .bind(claim.occurrence)
            .bind(run.as_uuid())
            .execute(&mut **tx)
            .await?;
            sqlx::query(
                "UPDATE channel_schedules SET last_error=NULL WHERE company_id=$1 \
                 AND id=(SELECT schedule_id FROM schedule_runs WHERE company_id=$1 AND id=$2) \
                 AND last_error IS NOT NULL",
            )
            .bind(claim.company.as_uuid())
            .bind(claim.occurrence)
            .execute(&mut **tx)
            .await?;
            Ok(true)
        }
        Some(AdmissionClaim::Meeting(selection)) => {
            let company = command.company_id().as_uuid();
            let meeting = selection.claim.meeting.session.as_uuid();
            let changed=sqlx::query("UPDATE meeting_publication_bindings SET state='admitted',reason=NULL,run_id=$4
                WHERE (company_id,meeting_session_id,binding_id)=($1,$2,$3) AND (state='pending' OR (state='admitted' AND run_id=$4))")
                .bind(company).bind(meeting).bind(selection.binding.as_uuid()).bind(run.as_uuid()).execute(&mut **tx).await?.rows_affected();
            if changed != 1 {
                return Ok(false);
            }
            sqlx::query(
                "INSERT INTO workflow_run_meetings
               (company_id,run_id,meeting_session_id,publication_generation,publication_run_id)
               VALUES($1,$2,$3,$4,$2) ON CONFLICT DO NOTHING",
            )
            .bind(company)
            .bind(run.as_uuid())
            .bind(meeting)
            .bind(selection.claim.generation)
            .execute(&mut **tx)
            .await?;
            Ok(true)
        }
        Some(AdmissionClaim::ExternalTrigger(claim)) => {
            if let Some(fence) = claim.delivery_lease {
                let updated = sqlx::query(
                    "UPDATE workflow_webhook_deliveries \
                     SET status = 'completed', admitted_run_id = $6, \
                         processed_at = clock_timestamp(), ignore_reason = NULL, \
                         last_error_class = NULL, last_error_detail = NULL, \
                         execution_id = NULL, owner_worker_id = NULL, \
                         locked_at = NULL, lock_expires_at = NULL, \
                         updated_at = clock_timestamp() \
                     WHERE company_id = $1 AND id = $2 AND trigger_id = $3 \
                       AND status = 'processing' \
                       AND execution_id = $4 AND owner_worker_id = $5 \
                       AND lock_expires_at > clock_timestamp()",
                )
                .bind(claim.company.as_uuid())
                .bind(fence.delivery_id)
                .bind(claim.trigger_row_id)
                .bind(fence.execution_id)
                .bind(fence.owner_worker_id)
                .bind(run.as_uuid())
                .execute(&mut **tx)
                .await?
                .rows_affected();
                return Ok(updated == 1);
            }
            if let Some(fence) = claim.watcher_lease.as_deref() {
                return change_watchers::settle_admitted_on(tx, claim.company, fence, run).await;
            }
            Ok(true)
        }
    }
}

async fn authorize_token_reviewers(
    db: &mut PgConnection,
    command: &PreparedAdmission,
) -> AppResult<()> {
    super::meta_financial::validate_token_configuration(command.binding())?;
    for principal in token_reviewers(command) {
        let user: Uuid = sqlx::query_scalar(
            "SELECT user_id FROM principals WHERE company_id=$1 AND id=$2 AND kind='person'",
        )
        .bind(command.company_id().as_uuid())
        .bind(principal)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(missing)?;
        let actor = WorkflowActor::authenticated(user).map_err(|_| invalid())?;
        let reviewer = authority::authorize_reviewer_on(db, command.company_id(), actor).await?;
        if !reviewer.privileged {
            return Err(missing());
        }
    }
    Ok(())
}

/// Admission creates only root runs; children inherit the root policy through their budget link.
fn token_reviewers(command: &PreparedAdmission) -> Vec<Uuid> {
    command
        .binding()
        .bundle()
        .compiled()
        .graph()
        .definition()
        .limits
        .root_budget
        .tokens()
        .map(|policy| policy.reviewers().to_vec())
        .unwrap_or_default()
}

/// `false` when the binding's current configuration is not the one this admission prepared
/// against or the caller evaluated: a concurrent reconfiguration, deactivation or re-selection
/// (p08 D1.4.5 `Stale`). A binding narrower than the run's association is a caller error.
async fn verify_current(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
) -> AppResult<bool> {
    if !super::escalation_handling::binding_matches_on(tx, command).await? {
        return Ok(false);
    }
    // The company lock serializes lifecycle edits; the row lock additionally
    // closes direct head deletion/update races until this admission commits.
    let exists = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM workflow_bindings WHERE company_id = $1 AND id = $2 FOR SHARE",
    )
    .bind(command.company_id().as_uuid())
    .bind(command.binding().id().as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    if exists.is_none() {
        return Ok(false);
    }
    let frozen = channel_reply::frozen_revision(
        tx,
        command.company_id(),
        command.binding().id(),
        command.trigger(),
    )
    .await?;
    if !admission_binding::require_current_selection(tx, command, frozen).await? {
        return Ok(false);
    }
    let Some(current) =
        binding_rows::read_binding_at(tx, command.company_id(), command.binding().id(), frozen)
            .await?
    else {
        return Ok(false);
    };
    let selected = command.binding();
    if (command.selection().is_some() && current.association != command.association())
        || !within_association(current.association, command.association())
    {
        return Err(conflict());
    }
    if !current.active
        || command
            .expected_binding_revision()
            .is_some_and(|expected| expected != current.configuration.revision())
        || current.configuration.revision() != selected.revision()
        || current.configuration.params() != selected.params()
        || current.configuration.resources() != selected.resources()
        || current.configuration.run_as() != selected.run_as()
        || current.configuration.message_trigger() != selected.message_trigger()
        || current.configuration.escalation() != selected.escalation()
        || store_bundle(current.configuration.bundle())? != store_bundle(selected.bundle())?
    {
        return Ok(false);
    }
    bindings::verify_selection(tx, selected, command.actor()).await?;
    Ok(true)
}

fn within_association(binding: RelatedAssociation, run: RelatedAssociation) -> bool {
    binding == RelatedAssociation::Company
        || binding == run
        || (binding.thread_id().is_none() && binding.target() == run.target())
}

/// Plan08 02B.2: a desk of an archived unit admits no run. Taken under the company row lock that
/// archiving takes, and before the management check: once the unit is archived its own lead no
/// longer manages it, and a run-as who lost management must still read `unit.archived`.
pub(super) async fn refuse_archived_desk_on(
    db: &mut PgConnection,
    company: CompanyId,
    association: RelatedAssociation,
) -> AppResult<()> {
    let Some(AddressTarget::Desk(desk)) = association.target() else {
        return Ok(());
    };
    // Same lock and order as `authorize_person_with_locks`; re-taking it later is a no-op.
    sqlx::query("SELECT 1 FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(missing)?;
    crate::adapters::persistence::department::require_active_desk_on(db, company, desk).await
}

async fn meeting_claim_holds(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    selection: &crate::application::meetings::publication::BindingSelection,
) -> AppResult<bool> {
    let claim = selection.claim;
    if claim.meeting.company != command.company_id()
        || selection.binding != command.binding().id()
        || selection.revision != command.binding().revision()
        || selection.run_as != command.actor().user_id()
        || selection.run_as != command.binding().run_as().user_id()
        || !matches!(command.trigger().source(),TriggerSource::MeetingCompleted{meeting_id,generation,message_id}
            if (*meeting_id,*generation,message_id.as_uuid())==(claim.meeting.session,claim.generation,selection.message))
        || !matches!(command.association(),RelatedAssociation::Thread{target,thread_id}
            if (target.desk_id(),thread_id.as_uuid())==(Some(selection.channel),selection.thread))
    {
        return Ok(false);
    }
    let owned:Option<i32>=sqlx::query_scalar("SELECT 1 FROM meeting_publication_bindings AS selected
        JOIN meeting_publications AS publication USING(company_id,meeting_session_id,generation)
        JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=(publication.company_id,publication.meeting_session_id,publication.generation)
        JOIN workflow_bindings AS binding ON (binding.company_id,binding.id)=(selected.company_id,selected.binding_id)
        JOIN workflow_meeting_triggers AS trigger ON (trigger.company_id,trigger.binding_id)=(binding.company_id,binding.id)
        JOIN meeting_jobs AS job ON (job.company_id,job.meeting_session_id,job.generation)=(publication.company_id,publication.meeting_session_id,publication.generation)
        WHERE (selected.company_id,selected.meeting_session_id,selected.generation,selected.binding_id)=($1,$2,$3,$4)
          AND (publication.channel_id,publication.thread_id,publication.manifest_id,publication.message_id)=($5,$6,$7,$8)
          AND (job.id,job.lease_owner,job.lease_execution)=($9,$10,$11) AND job.action='publish'
          AND job.state='leased' AND job.lease_expires_at>clock_timestamp() AND session.status='completed' AND session.deletion_requested_at IS NULL
          AND (binding.active AND binding.configuration_revision=selected.binding_revision AND binding.state_revision=selected.binding_state_revision)
          AND selected.state IN ('pending','admitted') AND trigger.enabled AND trigger.revision=selected.trigger_revision
        FOR SHARE OF session,publication,binding,trigger FOR UPDATE OF selected,job")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation).bind(selection.binding.as_uuid())
        .bind(selection.channel).bind(selection.thread).bind(selection.manifest).bind(selection.message)
        .bind(claim.lease.row.as_uuid()).bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid()).fetch_optional(&mut **tx).await?;
    Ok(owned.is_some())
}

#[cfg(test)]
pub(super) mod protected_writer_fixture {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::{LazyLock, Mutex},
    };
    use tokio::sync::Notify;

    #[derive(Clone, Default)]
    pub(crate) struct Hold {
        pub prepared: Arc<Notify>,
        pub resume: Arc<Notify>,
    }

    type Command = (Uuid, Uuid, String);
    static HOLDS: LazyLock<Mutex<BTreeMap<Command, Hold>>> = LazyLock::new(Mutex::default);

    pub(crate) fn hold(
        company: CompanyId,
        binding: WorkflowBindingId,
        key: &IdempotencyKey,
    ) -> Hold {
        let hold = Hold::default();
        let old = HOLDS.lock().unwrap().insert(
            (
                company.as_uuid(),
                binding.as_uuid(),
                key.as_str().to_owned(),
            ),
            hold.clone(),
        );
        assert!(old.is_none());
        hold
    }

    pub(super) async fn pause(command: &PreparedAdmission) {
        if command.protection().is_none() {
            return;
        }
        let owner = (
            command.company_id().as_uuid(),
            command.binding().id().as_uuid(),
            command.idempotency_key().as_str().to_owned(),
        );
        let hold = HOLDS.lock().unwrap().remove(&owner);
        if let Some(hold) = hold {
            hold.prepared.notify_one();
            tokio::time::timeout(std::time::Duration::from_secs(30), hold.resume.notified())
                .await
                .expect("test releases its exact protected writer before turn expiry");
        }
    }
}
