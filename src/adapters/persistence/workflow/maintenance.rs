//! Run-deadline maintenance shares existing execution, job, attempt and wait owners.
use super::*;
use crate::application::workflow::activation::ActivationRequest;

pub(super) async fn expire_on(db: &mut PgConnection, scope: ActivationRequest) -> AppResult<bool> {
    sqlx::query("SELECT set_config('lock_timeout','1000ms',true),set_config('statement_timeout','1000ms',true)")
        .execute(&mut *db).await?;
    // Expiry cannot create a final response and needs no historical approval recipients.
    // This is also the first transition owner entered by wait resume. Keep company before
    // run even when the deadline is still in the future; a later expiry in that transaction
    // then reuses the same lock instead of acquiring it after the wait/run locks.
    let company: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
            .bind(scope.company.as_uuid())
            .fetch_optional(&mut *db)
            .await?;
    if company.is_none() {
        return Ok(false);
    }
    // Lock first, then consult the clock: waiting for another transition can cross expiry.
    let run: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE")
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .fetch_optional(&mut *db)
            .await?;
    if run.is_none() {
        return Ok(false);
    }
    let eligible: bool = sqlx::query_scalar("SELECT state IN ('queued','running','waiting') AND deadline<=clock_timestamp() FROM workflow_runs WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut *db).await?;
    if !eligible {
        return Ok(false);
    }
    if !owns_unfinished_execution(db, scope).await? {
        return Ok(false);
    }
    // Runs have a frozen activation bound. These statements do not load the history into memory.
    sqlx::query("SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 ORDER BY id FOR UPDATE")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    sqlx::query("SELECT job.id FROM background_tasks AS job JOIN workflow_executions AS execution ON execution.company_id=job.company_id AND execution.id=job.workflow_execution_id WHERE execution.company_id=$1 AND execution.run_id=$2  ORDER BY job.id FOR UPDATE OF job")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    retire_jobs(db, scope.company, scope.run, RetirementCause::Deadline).await?;
    sqlx::query("UPDATE workflow_waits SET state='expired',settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    message::receipts::cancel_message_deliveries_on(
        db,
        scope.company,
        scope.run,
        None,
        crate::entities::transport::DeliveryCancellationReason::WorkflowExpired,
    )
    .await?;
    sqlx::query("UPDATE workflow_runs SET state='failed',waiting_reason=NULL,terminal_execution_id=$3 WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    waits::audit(db, scope, "run_deadline_expired").await?;
    let code = crate::domain::workflow::FailureCode::parse("workflow.run_deadline")
        .map_err(|_| invalid())?;
    action_uncertainty::record(db, scope.company, scope.run, None, &code).await?;
    Box::pin(escalations::run_failed_on(db, scope, &code)).await?;
    Ok(true)
}

pub(super) async fn revoke_meeting_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<bool> {
    let company = scope.company.as_uuid();
    let run = scope.run.as_uuid();
    let locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
            .bind(company)
            .fetch_optional(&mut *db)
            .await?;
    if locked.is_none() {
        return Ok(false);
    }
    let active: Option<bool> = sqlx::query_scalar(
        "SELECT state IN ('queued','running','waiting') FROM workflow_runs
         WHERE (company_id,id)=($1,$2) FOR UPDATE",
    )
    .bind(company)
    .bind(run)
    .fetch_optional(&mut *db)
    .await?;
    if active != Some(true)
        || meeting_live_on(db, scope.company, scope.run).await?
        || !owns_unfinished_execution(db, scope).await?
    {
        return Ok(false);
    }
    controls::cancel_run_on(db, scope.company, scope.run).await?;
    waits::audit(db, scope, "meeting_publication_revoked").await?;
    Ok(true)
}

async fn owns_unfinished_execution(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM workflow_executions AS execution JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id WHERE execution.company_id=$1 AND execution.run_id=$2 AND execution.id=$3 AND job.id=$4  AND execution.completed_at IS NULL)")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(scope.job.0).fetch_one(db).await?)
}

pub(super) async fn meeting_live_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT meeting_run_publications_live($1,$2)")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(db)
            .await?,
    )
}

pub(super) enum RetirementCause {
    Deadline,
    Cancel,
    /// A confirmed workflow guard violation (`guard_failure`); never retry-safe.
    Guard,
}

pub(super) async fn retire_jobs(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    cause: RetirementCause,
) -> AppResult<()> {
    let (code, retirement, stop) = match cause {
        RetirementCause::Deadline => ("workflow.run_deadline", "deadline", Some("timed_out")),
        RetirementCause::Cancel => ("workflow.cancelled", "cancel", None),
        RetirementCause::Guard => (guard_failure::GUARD_FAILURE_CODE, "guard", None),
    };
    // Unknown is conservative: maintenance must not infer effect safety from a lost worker.
    let attempts = sqlx::query("UPDATE task_attempts AS attempt SET status='failed',finished_at=clock_timestamp(),workflow_failure_class='terminal',workflow_failure_code=$3,workflow_retry_safety='unknown',workflow_retirement=$4,stop_reason=$5 FROM background_tasks AS job JOIN workflow_executions AS execution ON execution.company_id=job.company_id AND execution.id=job.workflow_execution_id WHERE execution.company_id=$1 AND execution.run_id=$2  AND job.status='processing' AND attempt.task_id=job.id AND attempt.attempt_number=job.attempt_ordinal AND attempt.execution_generation=job.execution_generation AND attempt.worker_id=job.worker_id AND attempt.status='processing'")
        .bind(company.as_uuid()).bind(run.as_uuid()).bind(code).bind(retirement).bind(stop).execute(&mut *db).await?;
    let jobs = sqlx::query("UPDATE background_tasks AS job SET status='failed',retry_count=retry_count+1,worker_id=NULL,execution_generation=NULL,locked_at=NULL,lock_expires_at=NULL,updated_at=clock_timestamp() FROM workflow_executions AS execution WHERE execution.company_id=$1 AND execution.run_id=$2 AND job.company_id=execution.company_id AND job.workflow_execution_id=execution.id  AND job.status='processing'")
        .bind(company.as_uuid()).bind(run.as_uuid()).execute(&mut *db).await?;
    if attempts.rows_affected() != jobs.rows_affected() {
        return Err(invalid());
    }
    sqlx::query("UPDATE background_tasks AS job SET status='failed',updated_at=clock_timestamp() FROM workflow_executions AS execution WHERE execution.company_id=$1 AND execution.run_id=$2 AND job.company_id=execution.company_id AND job.workflow_execution_id=execution.id  AND job.status='pending'")
        .bind(company.as_uuid()).bind(run.as_uuid()).execute(db).await?;
    Ok(())
}
