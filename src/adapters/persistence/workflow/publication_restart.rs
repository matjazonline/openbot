//! Durable scheduling and restart of an exact protected native publication start.
use super::{
    mcp::review_permits::joint::{Leg, PendingPosition},
    persistence_bound::WriteBound,
    *,
};
use crate::application::workflow::{
    actions::FrozenAction,
    activation::ActivationRequest,
    lease::{LeasePolicy, WorkflowWorkerId},
};
use chrono::{DateTime, Utc};

pub(super) struct Grant<'a> {
    pub action: &'a FrozenAction,
    pub worker: WorkflowWorkerId,
    pub policy: LeasePolicy,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Restart {
    Prepare,
    Held,
    Finished,
}

const CURRENT_JOB: &str = "(s.company_id,s.run_id,s.execution_id,s.job_id)=($1,$2,$3,$4)";
const CURRENT_POSITION: &str = "j.status='pending' AND j.attempt_ordinal=s.ordinal
    AND j.meta_financial_park_attempt IS NOT DISTINCT FROM s.park
    AND r.meta_financial_scope=s.financial_scope AND r.actor_id=s.actor_id
    AND r.state IN ('queued','running') AND e.completed_at IS NULL
    AND j.retry_count<j.max_retries AND r.deadline>clock_timestamp()";
const SCOPE_ROWS: &str = "FROM workflow_mcp_publication_recovery s
    JOIN background_tasks j ON (j.company_id,j.workflow_execution_id,j.id)=(s.company_id,s.execution_id,s.job_id)
    JOIN workflow_executions e ON (e.company_id,e.run_id,e.id)=(s.company_id,s.run_id,s.execution_id)
    JOIN workflow_runs r ON (r.company_id,r.id)=(s.company_id,s.run_id)";
const PHASE: &str =
    "workflow_mcp_publication_restart_phase(s.company_id,s.run_id,s.execution_id,s.job_id,
    s.financial_scope,s.ordinal,s.park,clock_timestamp())";

pub(super) async fn admissible_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<bool> {
    let sql = format!(
        "SELECT COALESCE((SELECT ({CURRENT_POSITION}) AND {PHASE}='fresh'
           {SCOPE_ROWS} WHERE {CURRENT_JOB}),true)"
    );
    Ok(sqlx::query_scalar(&sql)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .fetch_one(db)
        .await?)
}

pub(super) async fn grant_on(
    db: &mut PgConnection,
    audience: Leg<'_>,
    data: Leg<'_>,
    position: PendingPosition,
    order: i64,
    expires: DateTime<Utc>,
    grant: Grant<'_>,
) -> AppResult<()> {
    let scope = audience.turn.scope;
    let changed = sqlx::query(
        "INSERT INTO workflow_mcp_publication_recovery (company_id,run_id,execution_id,job_id,
          financial_scope,actor_id,operation_digest,argument_digest,ordinal,park,worker_id,
          turn_id,joint_order,turn_expires_at,original_due,audience_endpoint,audience_credential,
          audience_connection,audience_revision,audience_credential_revision,data_endpoint,
          data_credential,data_connection,data_revision,data_credential_revision)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,j.meta_financial_retry_at,
          $15,$16,$17,$18,$19,$20,$21,$22,$23,$24
         FROM background_tasks j JOIN workflow_executions e
           ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
         JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
         WHERE (r.company_id,r.id,e.id,j.id,r.meta_financial_scope,r.actor_id,j.attempt_ordinal)
             =($1,$2,$3,$4,$5,$6,$9)
           AND j.meta_financial_park_attempt IS NOT DISTINCT FROM $10
           AND j.status='pending' AND e.completed_at IS NULL AND r.deadline>clock_timestamp()",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .bind(audience.turn.financial)
    .bind(grant.action.request().context.actor)
    .bind(grant.action.operation_digest().as_str())
    .bind(grant.action.argument_digest().as_str())
    .bind(position.ordinal)
    .bind(position.park)
    .bind(grant.worker.0)
    .bind(audience.turn.id)
    .bind(order)
    .bind(expires)
    .bind(audience.identity.endpoint.as_str())
    .bind(audience.identity.credential.as_slice())
    .bind(audience.pin.connection)
    .bind(audience.pin.revision)
    .bind(audience.pin.credential_revision)
    .bind(data.identity.endpoint.as_str())
    .bind(data.identity.credential.as_slice())
    .bind(data.pin.connection)
    .bind(data.pin.revision)
    .bind(data.pin.credential_revision)
    .execute(db)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(unsettled());
    }
    Ok(())
}

pub(super) async fn remove_cleared_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<()> {
    sqlx::query(
        "DELETE FROM workflow_mcp_publication_recovery s
        WHERE (s.company_id,s.run_id,s.execution_id,s.job_id)=($1,$2,$3,$4)
          AND s.cleared_at IS NOT NULL AND workflow_mcp_publication_restart_phase(
            s.company_id,s.run_id,s.execution_id,s.job_id,s.financial_scope,s.ordinal,s.park,
            clock_timestamp())='fresh'",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn arm_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    turn: Uuid,
    worker: WorkflowWorkerId,
) -> AppResult<bool> {
    let changed = sqlx::query(
        "UPDATE workflow_mcp_publication_recovery s SET audience_first_debit=a.id,
              audience_second_debit=b.id,data_debit=d.id
         FROM workflow_mcp_review_debits a, workflow_mcp_review_debits b, workflow_mcp_review_debits d
         WHERE (s.company_id,s.run_id,s.execution_id,s.job_id,s.turn_id,s.worker_id)=($1,$2,$3,$4,$5,$6)
           AND (a.endpoint,a.credential,a.origin_turn,a.origin_purpose)=(s.audience_endpoint,s.audience_credential,s.turn_id,0)
           AND (b.endpoint,b.credential,b.origin_turn,b.origin_purpose)=(s.audience_endpoint,s.audience_credential,s.turn_id,1)
           AND (d.endpoint,d.credential,d.origin_turn,d.origin_purpose)=(s.data_endpoint,s.data_credential,s.turn_id,0)
           AND s.turn_expires_at>clock_timestamp() AND s.cleared_at IS NULL
           AND s.data_debit IS NULL AND d.closed_at IS NULL
           AND (a.discovery_company_id,a.discovery_connection_id,a.discovery_revision,a.discovery_credential_revision)
             =(s.company_id,s.audience_connection,s.audience_revision,s.audience_credential_revision)
           AND (b.discovery_company_id,b.discovery_connection_id,b.discovery_revision,b.discovery_credential_revision)
             =(s.company_id,s.audience_connection,s.audience_revision,s.audience_credential_revision)
           AND (d.discovery_company_id,d.discovery_connection_id,d.discovery_revision,d.discovery_credential_revision)
             =(s.company_id,s.data_connection,s.data_revision,s.data_credential_revision)",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
     .bind(scope.job.0).bind(turn).bind(worker.0).execute(db).await?;
    Ok(changed.rows_affected() == 1)
}

pub(super) async fn armed_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    turn: Uuid,
    grant: Grant<'_>,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_mcp_publication_recovery s
         WHERE (s.company_id,s.run_id,s.execution_id,s.job_id,s.turn_id,s.worker_id,
                s.actor_id,s.operation_digest,s.argument_digest)=($1,$2,$3,$4,$5,$6,$7,$8,$9)
           AND s.data_debit IS NOT NULL AND s.cleared_at IS NULL
           AND s.turn_expires_at>clock_timestamp())",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .bind(turn)
    .bind(grant.worker.0)
    .bind(grant.action.request().context.actor)
    .bind(grant.action.operation_digest().as_str())
    .bind(grant.action.argument_digest().as_str())
    .fetch_one(db)
    .await?)
}

fn unsettled() -> AppError {
    AppError::Conflict("Workflow protected publication restart outcome unknown".into())
}

pub(crate) async fn preflight(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    policy: LeasePolicy,
) -> AppResult<Restart> {
    let bound = WriteBound::read_only("action.protected_publication.preflight", policy);
    let sql = format!(
        "SELECT CASE WHEN j.status='failed' THEN 'terminal'
        WHEN {CURRENT_POSITION} THEN {PHASE}
        WHEN j.status='pending' AND j.attempt_ordinal>s.ordinal THEN 'advanced'
        ELSE 'held' END {SCOPE_ROWS} WHERE {CURRENT_JOB}"
    );
    let kind: Option<String> = bound
        .read(Box::pin(async {
            let mut connection = bound.acquire(persistence.pool()).await?;
            Ok(sqlx::query_scalar(&sql)
                .bind(scope.company.as_uuid())
                .bind(scope.run.as_uuid())
                .bind(scope.execution.as_uuid())
                .bind(scope.job.0)
                .fetch_optional(&mut *connection)
                .await?)
        }))
        .await?;
    match kind.as_deref() {
        None | Some("fresh") => Ok(Restart::Prepare),
        Some("held") => Ok(Restart::Held),
        Some("terminal") => terminal(persistence, scope, policy).await,
        Some("advanced") => advanced(persistence, scope, policy).await,
        Some("inspect") => Box::pin(inspect(persistence, scope, policy)).await,
        Some(_) => Err(unsettled()),
    }
}

async fn terminal(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    policy: LeasePolicy,
) -> AppResult<Restart> {
    let bound = WriteBound::read_only("action.protected_publication.terminal", policy);
    let proven = bound.read(Box::pin(async {
        let mut connection = bound.acquire(persistence.pool()).await?;
        let mut tx = bound.begin(&mut connection).await?;
        super::lease::lock_scope(&mut tx, scope, bound.server_timeout()).await?;
        let sql = format!("SELECT EXISTS(SELECT {SCOPE_ROWS}
          JOIN task_attempts a ON (a.task_id,a.attempt_number,a.execution_generation,a.worker_id)
              =(s.job_id,s.ordinal,s.turn_id,s.worker_id)
          JOIN workflow_action_intents i ON (i.company_id,i.run_id,i.execution_id,i.operation_digest,i.argument_digest)
              =(s.company_id,s.run_id,s.execution_id,s.operation_digest,s.argument_digest)
          WHERE {CURRENT_JOB} AND s.data_debit IS NOT NULL AND s.cleared_at IS NULL
            AND r.meta_financial_scope=s.financial_scope AND r.actor_id=s.actor_id
            AND j.status='failed' AND j.attempt_ordinal-1=s.ordinal
            AND a.status='failed' AND a.finished_at IS NOT NULL AND a.workflow_retirement='live'
            AND a.workflow_failure_class='terminal' AND a.workflow_failure_code=$5
            AND a.workflow_retry_safety='safe' AND i.operation_key=$6
            AND NOT EXISTS(SELECT FROM task_attempts later WHERE later.task_id=s.job_id AND later.attempt_number>s.ordinal)
            AND NOT EXISTS(SELECT FROM workflow_action_dispatches d
                WHERE (d.company_id,d.run_id,d.execution_id)=(s.company_id,s.run_id,s.execution_id)
                  AND (d.invocation_id=i.id OR (d.job_id,d.attempt_number,d.execution_generation,d.worker_id)
                     =(s.job_id,s.ordinal,s.turn_id,s.worker_id)))
            AND NOT EXISTS(SELECT FROM workflow_action_remote_entries e
                WHERE (e.company_id,e.run_id,e.execution_id,e.job_id,e.attempt_number,e.execution_generation)
                     =(s.company_id,s.run_id,s.execution_id,s.job_id,s.ordinal,s.turn_id))
            AND NOT EXISTS(SELECT FROM workflow_action_receipts receipt
                WHERE (receipt.company_id,receipt.run_id,receipt.execution_id,receipt.invocation_id)
                     =(s.company_id,s.run_id,s.execution_id,i.id)))");
        let found = sqlx::query_scalar(&sql)
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(scope.job.0).bind(super::action_dispatch::publication_unavailable_failure().failure.code().as_str())
            .bind(crate::application::workflow::meta_publication::FILE)
            .fetch_one(&mut *tx).await?;
        bound.roll_back(tx, Ok(found)).await
    })).await?;
    if proven {
        Ok(Restart::Finished)
    } else {
        Err(unsettled())
    }
}

async fn inspect(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    policy: LeasePolicy,
) -> AppResult<Restart> {
    use super::persistence_bound::{Attempt, End};
    let deadline = tokio::time::Instant::now() + policy.supervision_guard();
    let claim = Uuid::new_v4();
    let selected = WriteBound::within(
        "action.protected_publication.inspect_claim",
        policy,
        deadline,
    );
    let sql = format!("UPDATE workflow_mcp_publication_recovery s SET inspection_id=$5,
      inspect_after=least(make_interval(secs=>$6::double precision)+clock_timestamp(),r.deadline)
      FROM background_tasks j
      JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
      JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
      WHERE {CURRENT_JOB} AND (s.company_id,s.run_id,s.execution_id,s.job_id)=(r.company_id,r.id,e.id,j.id)
        AND {CURRENT_POSITION} AND s.cleared_at IS NULL
        AND (s.inspect_after IS NULL OR s.inspect_after<=clock_timestamp()) AND {PHASE}='inspect'");
    let took = selected
        .attempt(Box::pin(async {
            let mut conn = selected.acquire(persistence.pool()).await?;
            let mut tx = selected.begin(&mut conn).await?;
            let changed = sqlx::query(&sql)
                .bind(scope.company.as_uuid())
                .bind(scope.run.as_uuid())
                .bind(scope.execution.as_uuid())
                .bind(scope.job.0)
                .bind(claim)
                .bind(policy.supervision_guard().as_secs_f64())
                .execute(&mut *tx)
                .await?;
            selected
                .end(tx, Ok(End::Commit(changed.rows_affected() == 1)))
                .await
        }))
        .await;
    match took {
        Attempt::Done(true) => {}
        Attempt::Done(false) => return Ok(Restart::Held),
        Attempt::Failed(error) => return Err(error),
        Attempt::Ambiguous => return Err(unsettled()),
    }
    let bound = WriteBound::within("action.protected_publication.inspect", policy, deadline);
    let sql = format!("UPDATE workflow_mcp_publication_recovery s SET cleared_at=clock_timestamp(),
        inspection_id=NULL,inspect_after=NULL
      FROM background_tasks j
      JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
      JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
      WHERE {CURRENT_JOB} AND (s.company_id,s.run_id,s.execution_id,s.job_id)=(r.company_id,r.id,e.id,j.id)
        AND {CURRENT_POSITION} AND s.inspection_id=$5 AND s.inspect_after>clock_timestamp()
        AND workflow_mcp_publication_restart_floor(s)<=clock_timestamp() AND s.cleared_at IS NULL
        AND NOT EXISTS(SELECT FROM task_attempts a WHERE a.task_id=s.job_id AND a.attempt_number>=s.ordinal)
        AND NOT EXISTS(SELECT FROM workflow_action_dispatches d
             WHERE (d.company_id,d.run_id,d.execution_id,d.job_id,d.attempt_number)
                  =(s.company_id,s.run_id,s.execution_id,s.job_id,s.ordinal))
        AND workflow_action_retry_safe(s.company_id,s.execution_id) IS DISTINCT FROM false");
    match bound
        .attempt(Box::pin(async {
            let mut conn = bound.acquire(persistence.pool()).await?;
            let mut tx = bound.begin(&mut conn).await?;
            if super::lease::lock_scope(&mut tx, scope, bound.server_timeout())
                .await?
                .is_none()
            {
                return bound.roll_back(tx, Ok(false)).await;
            }
            let changed = sqlx::query(&sql)
                .bind(scope.company.as_uuid())
                .bind(scope.run.as_uuid())
                .bind(scope.execution.as_uuid())
                .bind(scope.job.0)
                .bind(claim)
                .execute(&mut *tx)
                .await?;
            bound
                .end(tx, Ok(End::Commit(changed.rows_affected() == 1)))
                .await
        }))
        .await
    {
        Attempt::Done(true) => Ok(Restart::Prepare),
        Attempt::Done(false) => Ok(Restart::Held),
        Attempt::Failed(error) => Err(error),
        Attempt::Ambiguous => Err(unsettled()),
    }
}

async fn advanced(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    policy: LeasePolicy,
) -> AppResult<Restart> {
    use super::persistence_bound::{Attempt, End};
    let bound = WriteBound::start("action.protected_publication.advanced", policy);
    match bound.attempt(Box::pin(async {
        let mut conn = bound.acquire(persistence.pool()).await?;
        let mut tx = bound.begin(&mut conn).await?;
        if super::lease::lock_scope(&mut tx, scope, bound.server_timeout()).await?.is_none() {
            return bound.roll_back(tx, Ok(false)).await;
        }
        let removed = sqlx::query("DELETE FROM workflow_mcp_publication_recovery s
          USING background_tasks j, workflow_runs r, task_attempts a
          WHERE (s.company_id,s.run_id,s.execution_id,s.job_id)=($1,$2,$3,$4)
            AND (j.company_id,j.workflow_execution_id,j.id)=(s.company_id,s.execution_id,s.job_id)
            AND (r.company_id,r.id)=(s.company_id,s.run_id)
            AND (a.task_id,a.attempt_number,a.execution_generation,a.worker_id)=(s.job_id,s.ordinal,s.turn_id,s.worker_id)
            AND r.meta_financial_scope=s.financial_scope AND r.actor_id=s.actor_id
            AND j.status='pending' AND j.attempt_ordinal>s.ordinal AND a.finished_at IS NOT NULL
            AND workflow_action_retry_safe(s.company_id,s.execution_id) IS DISTINCT FROM false")
          .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
          .bind(scope.job.0).execute(&mut *tx).await?;
        bound.end(tx, Ok(End::Commit(removed.rows_affected()==1))).await
    })).await {
        Attempt::Done(true) => Ok(Restart::Prepare),
        Attempt::Done(false) => Ok(Restart::Held),
        Attempt::Failed(error) => Err(error),
        Attempt::Ambiguous => Err(unsettled()),
    }
}
