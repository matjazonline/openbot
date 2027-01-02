use super::*;
use admission_binding::SourceKey;
use serde_json::Value;

#[derive(sqlx::FromRow)]
struct SavedCommand {
    run_id: Uuid,
    binding_id: Uuid,
    source_key: String,
    trigger_id: Uuid,
}
#[derive(sqlx::FromRow)]
struct SavedInput {
    google_selection: Option<Value>,
    actor_id: Uuid,
    input: Value,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    rerun_of_run_id: Option<Uuid>,
    delivery_policy: String,
}

/// Command identity is stricter than canonical source identity. A source alias
/// saves its own trigger UUID, so repeating that alias cannot change the command.
pub(super) async fn resolve(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    source: &SourceKey,
) -> AppResult<Option<AdmissionResult>> {
    let saved = sqlx::query_as::<_, SavedCommand>(
        "SELECT command.run_id, admission.binding_id, admission.source_key, command.trigger_id \
         FROM workflow_admission_commands AS command JOIN workflow_admissions AS admission \
           ON admission.company_id = command.company_id AND admission.run_id = command.run_id \
         WHERE command.company_id = $1 AND command.command_key = $2",
    )
    .bind(command.company_id().as_uuid())
    .bind(command.idempotency_key().as_str())
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(saved) = saved {
        if saved.binding_id != command.binding().id().as_uuid()
            || saved.source_key != source.as_str()
            || saved.trigger_id != command.trigger().trigger_id().as_uuid()
        {
            return Ok(Some(AdmissionResult::Conflict));
        }
        return replay(tx, command, saved.run_id).await.map(Some);
    }
    let run: Option<Uuid> = sqlx::query_scalar(
        "SELECT run_id FROM workflow_admissions \
         WHERE company_id = $1 AND binding_id = $2 AND source_key = $3",
    )
    .bind(command.company_id().as_uuid())
    .bind(command.binding().id().as_uuid())
    .bind(source.as_str())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(run) = run else { return Ok(None) };
    let result = replay(tx, command, run).await?;
    if matches!(result, AdmissionResult::Replayed(_)) {
        insert_command(tx, command, run).await?;
    }
    Ok(Some(result))
}

async fn replay(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    run: Uuid,
) -> AppResult<AdmissionResult> {
    let selected =
        admission_binding::saved_selection(tx, command.company_id(), command.binding().id(), run)
            .await?;
    admission_binding::require_selection(tx, command, &selected).await?;
    let saved = sqlx::query_as::<_, SavedInput>(
        "SELECT input, channel_id, principal_id, thread_id, rerun_of_run_id, delivery_policy, google_selection, actor_id FROM workflow_runs \
         WHERE company_id = $1 AND id = $2 FOR SHARE",
    )
    .bind(command.company_id().as_uuid())
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    let association = association::association_columns(command.association());
    if saved.google_selection != super::google_selection::command_pin(command)?
        || (saved.google_selection.is_some()
            && (saved.actor_id != command.actor().user_id() || command.history_session().is_some()))
        || saved.input != *command.input()
        || (saved.channel_id != association.channel_id
            || saved.principal_id != association.principal_id
            || saved.thread_id != association.thread_id)
        || saved.rerun_of_run_id != command.rerun_of().map(|original| original.as_uuid())
        || saved.delivery_policy != command.delivery_policy().as_str()
    {
        return Ok(AdmissionResult::Conflict);
    }
    if !agent_history_sessions::replay_matches(tx, command, run).await? {
        return Ok(AdmissionResult::Conflict);
    }
    // Always restore the committed configuration: the caller may have prepared
    // before a competitor committed, against a newer or older head revision.
    let configuration = admission_binding::read_saved_binding(
        tx,
        command.company_id(),
        command.binding().id(),
        run,
    )
    .await?;
    let saved_version = configuration
        .bundle()
        .compiled()
        .graph()
        .definition()
        .version_id;
    if command.rerun_of().is_some()
        && (saved_version != command.version_id()
            || configuration.revision() != command.binding().revision())
    {
        super::admission_source::check_rerun_candidate(tx, configuration.bundle()).await?;
    }
    authority::supported_publication(tx, configuration.bundle(), workflow_tools::ToolCheck::Run)
        .await?;
    let reach =
        resources::association_reach_on(tx, command.company_id(), command.association()).await?;
    resources::check_readiness(
        tx,
        resources::ReadinessSelection::of(
            configuration.as_ref(),
            reach,
            crate::app_error::UnitCheckStage::Admission,
        ),
    )
    .await?;
    Ok(AdmissionResult::Replayed(RunId::new(run)))
}

pub(super) async fn insert_command(
    db: &mut PgConnection,
    command: &PreparedAdmission,
    run: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO workflow_admission_commands (company_id, command_key, run_id, trigger_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(command.company_id().as_uuid())
    .bind(command.idempotency_key().as_str())
    .bind(run)
    .bind(command.trigger().trigger_id().as_uuid())
    .execute(db)
    .await?;
    Ok(())
}
