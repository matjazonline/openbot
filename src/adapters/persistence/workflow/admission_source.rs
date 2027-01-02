use super::google_selection::{GoogleRerun, google_rerun_on, version_google_rerun_on};
use super::*;
use crate::application::workflow::{publication::PublishedBundle, reads::RunRerun};

/// Locked external trigger row metadata carried into the same admission transaction for
/// post-replay active-state and burst-quota checks.
#[derive(Debug, Clone)]
pub(super) struct LockedExternalTrigger {
    pub(super) kind: WorkflowTriggerKind,
    pub(super) trigger_row_id: Uuid,
    pub(super) status: crate::domain::workflow::ExternalTriggerStatus,
    pub(super) max_runs_per_minute: i32,
}

pub(super) async fn authorize(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
) -> AppResult<Option<LockedExternalTrigger>> {
    if command.rerun_of().is_some() && !matches!(command.trigger().source(), TriggerSource::Manual)
    {
        return Err(AppError::BadRequest(
            "Only a manual start can rerun a workflow run".into(),
        ));
    }
    match command.trigger().source() {
        TriggerSource::Manual => {
            rerun(tx, command).await?;
            Ok(None)
        }
        TriggerSource::Message { message_id } => {
            message(tx, command, message_id.as_uuid()).await?;
            Ok(None)
        }
        TriggerSource::Schedule {
            schedule_id,
            occurrence_id,
        } => {
            schedule(tx, command, schedule_id.as_uuid(), occurrence_id.as_uuid()).await?;
            Ok(None)
        }
        TriggerSource::Webhook { trigger_id, .. } => external_trigger(
            tx,
            command,
            WorkflowTriggerKind::Webhook,
            trigger_id.as_uuid(),
        )
        .await
        .map(Some),
        TriggerSource::ChangeWatch { watcher_id, .. } => external_trigger(
            tx,
            command,
            WorkflowTriggerKind::ChangeWatch,
            watcher_id.as_uuid(),
        )
        .await
        .map(Some),
        TriggerSource::MeetingCompleted { .. }
            if matches!(
                command.admission_claim(),
                Some(super::AdmissionClaim::Meeting(_))
            ) =>
        {
            Ok(None)
        }
        TriggerSource::MeetingCompleted { .. } => Err(missing()),
        // The runtime child writer is the only creation path (07-D1 §D1.2a).
        TriggerSource::Child { .. } => Err(AppError::BadRequest(
            "Child workflow runs are created only by their parent's workflow step".into(),
        )),
    }
}

#[derive(sqlx::FromRow)]
struct RerunOriginal {
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    workflow_id: Uuid,
    version_id: Uuid,
    parent_run_id: Option<Uuid>,
    has_google_pin: bool,
}

pub(super) async fn check_rerun_candidate(
    db: &mut PgConnection,
    bundle: &PublishedBundle,
) -> AppResult<()> {
    let version = bundle.compiled().graph().definition().version_id;
    check_google_rerun(
        google_rerun_on(
            db,
            bundle.company_id(),
            version,
            bundle.google_rerun_tools(),
            None,
        )
        .await?,
    )
}

fn check_google_rerun(policy: GoogleRerun) -> AppResult<()> {
    if policy.mode == RunRerun::Blocked {
        return Err(AppError::Conflict(
            RunRerun::blocked_reason(policy.is_write).into(),
        ));
    }
    Ok(())
}

/// The only place the rerun original is checked (07-D1 §D1.7), also on replay. An original the
/// actor cannot see is indistinguishable from a missing one. Its association lock follows the
/// new run's own association authorization, as the parent lock of a child admission did.
async fn rerun(tx: &mut Transaction<'_, Postgres>, command: &PreparedAdmission) -> AppResult<()> {
    let Some(original) = command.rerun_of() else {
        return Ok(());
    };
    let original = sqlx::query_as::<_, RerunOriginal>(
        "SELECT channel_id, principal_id, thread_id, workflow_id, version_id, parent_run_id, \
                google_selection IS NOT NULL AS has_google_pin FROM workflow_runs \
         WHERE company_id = $1 AND id = $2 FOR SHARE",
    )
    .bind(command.company_id().as_uuid())
    .bind(original.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    let association = association::association_from_columns(association::AssociationColumns {
        channel_id: original.channel_id,
        principal_id: original.principal_id,
        thread_id: original.thread_id,
    })?;
    association::authorize_association(tx, command.company_id(), command.actor(), association)
        .await?;
    if original.parent_run_id.is_some() {
        return Err(AppError::BadRequest(
            "A rerun original must be a top-level workflow run".into(),
        ));
    }
    if original.workflow_id != command.workflow_id().as_uuid() {
        return Err(AppError::BadRequest(
            "A rerun must run the original's workflow".into(),
        ));
    }
    if let Some(AdmissionClaim::MetaReviewRerun(assembly)) = command.admission_claim() {
        super::meta_review_rerun::verify_on(tx, command, *assembly).await?;
    }
    check_google_rerun(
        version_google_rerun_on(
            tx,
            command.company_id(),
            VersionId::new(original.version_id),
            Some(original.has_google_pin),
        )
        .await?,
    )?;
    check_rerun_candidate(tx, command.binding().bundle()).await
}

async fn message(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    message: Uuid,
) -> AppResult<()> {
    let RelatedAssociation::Thread { target, thread_id } = command.association() else {
        return Err(missing());
    };
    let author = sqlx::query_scalar::<_, Uuid>(
        "SELECT message.author_principal_id FROM messages AS message JOIN thread_messages AS membership \
           ON membership.company_id = message.company_id AND membership.message_id = message.id \
         WHERE message.company_id = $1 AND message.id = $2 \
           AND membership.channel_id IS NOT DISTINCT FROM $3::uuid AND membership.thread_id = $4 \
           AND membership.principal_id IS NOT DISTINCT FROM $5::uuid \
         FOR SHARE OF message, membership",
    )
    .bind(command.company_id().as_uuid())
    .bind(message)
    .bind(target.desk_id())
    .bind(thread_id.as_uuid())
    .bind(target.principal_id().map(|id| id.as_uuid()))
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    if let AddressTarget::Principal(principal) = target {
        // Association authorization holds the target SHARE gate and company serialization.
        // The original source stays on its exact target after address/policy edits.
        // A relayed message carries its sending run's asking unit (plan 11 03B.1); a message
        // that was not relayed has none, so only the open and own-address arms admit it.
        let ordinary: bool = sqlx::query_scalar(
            "SELECT principal_direct_can_participate($1,$2,$3,(SELECT relay.asking_unit_id \
               FROM message_internal_relays AS relay WHERE relay.company_id = $1 AND relay.message_id = $4))",
        )
        .bind(command.company_id().as_uuid())
        .bind(principal.as_uuid())
        .bind(author)
        .bind(message)
        .fetch_one(&mut **tx)
        .await?;
        if !ordinary && !notice_participation(tx, command, principal).await? {
            return Err(missing());
        }
    }
    Ok(())
}

async fn notice_participation(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    principal: crate::entities::transport::PrincipalId,
) -> AppResult<bool> {
    let Some(AdmissionClaim::Message(claim)) = command.admission_claim() else {
        return Ok(false);
    };
    if claim.company != command.company_id()
        || claim.intent != command.trigger().trigger_id().as_uuid()
    {
        return Ok(false);
    }
    Ok(
        sqlx::query_scalar("SELECT workflow_escalation_notice_admission($1,$2,$3,$4,$5,$6,$7)")
            .bind(command.company_id().as_uuid())
            .bind(claim.intent)
            .bind(principal.as_uuid())
            .bind(command.binding().id().as_uuid())
            .bind(i64::try_from(command.binding().revision().get()).map_err(|_| missing())?)
            .bind(claim.worker.0)
            .bind(claim.generation)
            .fetch_one(&mut **tx)
            .await?,
    )
}

async fn schedule(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    schedule: Uuid,
    occurrence: Uuid,
) -> AppResult<()> {
    // A scheduled run is associated with its schedule's channel (p08 D1.9).
    let RelatedAssociation::Channel(channel) = command.association() else {
        return Err(missing());
    };
    // A schedule's channel is immutable. Lock schedule before occurrence, matching
    // the capture/materialization owner; the occurrence supplies its captured binding,
    // so retargeting the schedule later never changes what an occurrence admits.
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM channel_schedules WHERE company_id = $1 AND id = $2 AND channel_id = $3 FOR SHARE",
    ).bind(command.company_id().as_uuid()).bind(schedule).bind(channel.as_uuid())
        .fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
    let scheduled_for = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>(
        "SELECT scheduled_for FROM schedule_runs WHERE company_id = $1 AND schedule_id = $2 AND id = $3 \
         AND channel_id = $4 AND binding_id = $5 FOR SHARE",
    )
    .bind(command.company_id().as_uuid())
    .bind(schedule)
    .bind(occurrence)
    .bind(channel.as_uuid())
    .bind(command.binding().id().as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    use crate::application::workflow::triggers::ScheduleTriggerInput;
    let schema = command
        .binding()
        .bundle()
        .compiled()
        .graph()
        .definition()
        .input_schema
        .as_ref();
    let exact = ScheduleTriggerInput { scheduled_for }.exact_value();
    if ScheduleTriggerInput::requires_exact(schema)
        && (!matches!(command.admission_claim(), Some(AdmissionClaim::Schedule(_)))
            || command.input() != &exact)
    {
        return Err(AppError::BadRequest(
            "Workflow schedule input does not match the stored occurrence".into(),
        ));
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct ExternalTriggerRow {
    status: String,
    max_runs_per_minute: i32,
}

/// Lock the webhook trigger or change-watcher row `FOR UPDATE` inside the admission transaction,
/// enforcing strict `Channel` or `Company` association parity (rejecting `Thread` and `Principal`)
/// and `(company_id, workflow_binding_id)` match. Status (`active`) is verified after replay
/// resolution so idempotent replays survive post-admission pauses.
async fn external_trigger(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    kind: WorkflowTriggerKind,
    trigger_row_id: Uuid,
) -> AppResult<LockedExternalTrigger> {
    let expected_channel = match command.association() {
        RelatedAssociation::Channel(channel) => Some(channel.as_uuid()),
        RelatedAssociation::Company => None,
        RelatedAssociation::Thread { .. } | RelatedAssociation::Principal(_) => {
            return Err(missing());
        }
    };
    let query = match kind {
        WorkflowTriggerKind::Webhook => {
            "SELECT status, max_runs_per_minute FROM workflow_webhook_triggers \
             WHERE company_id = $1 AND id = $2 AND workflow_binding_id = $3 \
               AND channel_id IS NOT DISTINCT FROM $4::uuid \
             FOR UPDATE"
        }
        WorkflowTriggerKind::ChangeWatch => {
            "SELECT status, max_runs_per_minute FROM workflow_change_watchers \
             WHERE company_id = $1 AND id = $2 AND workflow_binding_id = $3 \
               AND channel_id IS NOT DISTINCT FROM $4::uuid \
             FOR UPDATE"
        }
        WorkflowTriggerKind::Message
        | WorkflowTriggerKind::Schedule
        | WorkflowTriggerKind::MeetingCompleted => return Err(missing()),
    };
    let row = sqlx::query_as::<_, ExternalTriggerRow>(query)
        .bind(command.company_id().as_uuid())
        .bind(trigger_row_id)
        .bind(command.binding().id().as_uuid())
        .bind(expected_channel)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(missing)?;
    Ok(LockedExternalTrigger {
        kind,
        trigger_row_id,
        status: row
            .status
            .parse()
            .map_err(|_| AppError::Database("Invalid external trigger status".into()))?,
        max_runs_per_minute: row.max_runs_per_minute,
    })
}
