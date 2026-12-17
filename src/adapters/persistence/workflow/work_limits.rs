//! The per-company limits besides jobs, stored beside the job limits (`capacity.rs` writes both).
use super::*;
use crate::application::workflow::{
    trigger_admission::{ADMISSION_DEFERRAL_MAX_BACKOFF, ADMISSION_DEFERRAL_MIN_BACKOFF},
    work_limits::{OwnWorkLimits, WorkLimitReader, WorkLimits},
};
use std::collections::HashMap;

/// In the order of `WorkLimit::ALL`, the order writes bind them in. Both the policy and a
/// company's own limits have these columns.
pub(super) const WORK_LIMIT_COLUMNS: &str = "trigger_run_limit,queued_run_limit,inbound_event_limit,memory_call_limit,background_memory_call_limit";

/// The limits that apply to each company in `$1`; NULL where no policy is installed yet.
const APPLIED_SQL: &str = r#"
    SELECT asked.company_id,
           COALESCE(own.trigger_run_limit,policy.trigger_run_limit) AS trigger_run_limit,
           COALESCE(own.queued_run_limit,policy.queued_run_limit) AS queued_run_limit,
           COALESCE(own.inbound_event_limit,policy.inbound_event_limit) AS inbound_event_limit,
           COALESCE(own.memory_call_limit,policy.memory_call_limit) AS memory_call_limit,
           COALESCE(own.background_memory_call_limit,policy.background_memory_call_limit)
             AS background_memory_call_limit
      FROM unnest($1::uuid[]) AS asked(company_id)
      LEFT JOIN workflow_company_capacity AS own ON own.company_id=asked.company_id
      LEFT JOIN workflow_capacity_policy AS policy ON policy.singleton"#;

/// How long deferred work waits before it asks for a run again, given the column it was accepted at.
pub(super) fn deferral_wait(accepted_at: &str) -> String {
    format!(
        "LEAST(GREATEST((clock_timestamp()-{accepted_at})/4,make_interval(secs=>{})),make_interval(secs=>{}))",
        ADMISSION_DEFERRAL_MIN_BACKOFF.as_secs(),
        ADMISSION_DEFERRAL_MAX_BACKOFF.as_secs()
    )
}

pub(super) fn stored_limit(stored: i32) -> AppResult<u16> {
    u16::try_from(stored).map_err(|_| invalid())
}

#[derive(sqlx::FromRow)]
pub(super) struct WorkLimitRow {
    trigger_run_limit: Option<i32>,
    queued_run_limit: Option<i32>,
    inbound_event_limit: Option<i32>,
    memory_call_limit: Option<i32>,
    background_memory_call_limit: Option<i32>,
}

impl WorkLimitRow {
    pub(super) fn own(&self) -> AppResult<OwnWorkLimits> {
        let limit = |stored: Option<i32>| stored.map(stored_limit).transpose();
        Ok(OwnWorkLimits {
            trigger_runs: limit(self.trigger_run_limit)?,
            queued_runs: limit(self.queued_run_limit)?,
            inbound_events: limit(self.inbound_event_limit)?,
            memory_calls: limit(self.memory_call_limit)?,
            background_memory_calls: limit(self.background_memory_call_limit)?,
        })
    }
}

#[derive(sqlx::FromRow)]
struct AppliedRow {
    company_id: Uuid,
    #[sqlx(flatten)]
    limits: WorkLimitRow,
}

async fn applied_on(
    db: &mut PgConnection,
    companies: &[Uuid],
) -> AppResult<HashMap<Uuid, WorkLimits>> {
    sqlx::query_as::<_, AppliedRow>(APPLIED_SQL)
        .bind(companies)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|row| {
            Ok((
                row.company_id,
                row.limits.own()?.over(WorkLimits::default()),
            ))
        })
        .collect()
}

/// The limits that apply to `company`, read in the caller's transaction.
pub(super) async fn company_on(db: &mut PgConnection, company: CompanyId) -> AppResult<WorkLimits> {
    applied_on(db, &[company.as_uuid()])
        .await?
        .remove(&company.as_uuid())
        .ok_or_else(invalid)
}

#[async_trait]
impl WorkLimitReader for PostgresPersistence {
    async fn work_limits(&self, companies: &[Uuid]) -> AppResult<HashMap<Uuid, WorkLimits>> {
        applied_on(&mut *self.pool.acquire().await?, companies).await
    }
}

/// `$1` the company and `$2` the most to count.
const WAITING_TO_START_SQL: &str = "SELECT count(*) FROM (SELECT 1 FROM workflow_runs AS run \
     WHERE run.company_id=$1 AND run.state='queued' AND run.parent_run_id IS NULL \
       AND run.native_mcp_call_id IS NULL AND run.deadline>now() LIMIT $2) AS waiting";

/// A company's top-level runs that no worker has started, counted up to `most`. Child runs and the
/// runs an agent starts with a tool call belong to work that already started, so they are not
/// counted and never held back.
pub(super) async fn waiting_to_start_on(
    db: &mut PgConnection,
    company: Uuid,
    most: u16,
) -> AppResult<i64> {
    Ok(sqlx::query_scalar(WAITING_TO_START_SQL)
        .bind(company)
        .bind(i64::from(most))
        .fetch_one(db)
        .await?)
}

/// Refuses one more run once `limit` are waiting to start. Admissions of one company are not
/// serialized for this: ones in flight together can each pass, so the count can end a few above
/// the limit. It bounds a backlog, it is not a capacity guarantee.
pub(super) async fn check_queue_on(
    db: &mut PgConnection,
    company: CompanyId,
    limit: u16,
) -> AppResult<()> {
    if waiting_to_start_on(db, company.as_uuid(), limit).await? >= i64::from(limit) {
        return Err(AppError::RunQueueFull);
    }
    Ok(())
}

#[cfg(test)]
impl PostgresPersistence {
    /// Gives one company its own limits through the operator's write, keeping its job limit.
    pub(crate) async fn set_own_work_limits(
        &self,
        actor: Uuid,
        company: Uuid,
        work: OwnWorkLimits,
    ) {
        use crate::application::workflow::capacity::{
            CompanyLimitWrite, CompanyLimits, WorkflowCapacity,
        };
        let stored = self.company_limits(company).await.unwrap();
        self.write_company_limits(CompanyLimitWrite {
            actor,
            company,
            limits: CompanyLimits {
                jobs: stored.limits.jobs,
                work,
            },
            expected_revision: stored.revision,
        })
        .await
        .unwrap();
    }
}
