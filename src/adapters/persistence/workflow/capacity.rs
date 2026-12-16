use super::*;
use crate::application::workflow::capacity::{
    CompanyLimitWrite, InstalledCapacity, LimitChange, PolicyWrite, WorkflowCapacity,
    WorkflowCapacityPolicy,
};
use chrono::{DateTime, Utc};
use std::time::Duration;

#[derive(sqlx::FromRow)]
struct CapacityRow {
    global_limit: i32,
    company_limit: i32,
    revision: i64,
}

impl CapacityRow {
    fn policy(&self) -> AppResult<WorkflowCapacityPolicy> {
        WorkflowCapacityPolicy::new(limit(self.global_limit)?, limit(self.company_limit)?)
    }
}

fn limit(stored: i32) -> AppResult<u16> {
    u16::try_from(stored).map_err(|_| invalid())
}

#[derive(sqlx::FromRow)]
struct InstalledRow {
    #[sqlx(flatten)]
    capacity: CapacityRow,
    changed_by: Option<String>,
    updated_at: DateTime<Utc>,
}

#[async_trait]
impl WorkflowCapacity for PostgresPersistence {
    async fn capacity(&self) -> AppResult<InstalledCapacity> {
        let row = sqlx::query_as::<_, InstalledRow>(
            "SELECT policy.global_limit,policy.company_limit,policy.revision,policy.updated_at, \
                    account.username::text AS changed_by \
             FROM workflow_capacity_policy AS policy \
             LEFT JOIN users AS account ON account.id=policy.updated_by WHERE policy.singleton",
        )
        .fetch_optional(&self.pool)
        .await?;
        // No claim has run yet: the first one installs exactly this at revision 1.
        let Some(row) = row else {
            return Ok(InstalledCapacity {
                policy: WorkflowCapacityPolicy::default(),
                revision: 1,
                changed: None,
            });
        };
        Ok(InstalledCapacity {
            policy: row.capacity.policy()?,
            revision: row.capacity.revision,
            changed: (row.capacity.revision > 1).then_some(LimitChange {
                by: row.changed_by,
                at: row.updated_at,
            }),
        })
    }

    async fn write_policy(&self, write: PolicyWrite) -> AppResult<()> {
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = begin(self).await?;
            if lock_row(&mut tx).await?.revision != write.expected_revision {
                return Err(AppError::Conflict(
                    "These limits were changed by someone else. Check the current values and try again."
                        .into(),
                ));
            }
            sqlx::query(
                "UPDATE workflow_capacity_policy SET global_limit=$1,company_limit=$2, \
                 revision=revision+1,updated_by=$3,updated_at=clock_timestamp() WHERE singleton",
            )
            .bind(i32::from(write.policy.global()))
            .bind(i32::from(write.policy.company()))
            .bind(write.actor)
            .execute(&mut *tx)
            .await?;
            withdraw_offer(&mut tx).await?;
            tx.commit().await?;
            Ok(())
        })
        .await
        .map_err(|_| lease::timed_out())?
    }

    async fn write_company_limit(&self, write: CompanyLimitWrite) -> AppResult<()> {
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = begin(self).await?;
            // The company before the policy row, the order a claim takes them in.
            let company: Option<Uuid> =
                sqlx::query_scalar("SELECT id FROM companies WHERE id=$1 FOR KEY SHARE")
                    .bind(write.company)
                    .fetch_optional(&mut *tx)
                    .await?;
            if company.is_none() {
                return Err(AppError::NotFound("Company not found".into()));
            }
            let policy = lock(&mut tx).await?;
            match write.limit {
                Some(limit) => {
                    policy.accepts_company_limit(limit)?;
                    sqlx::query(
                        "INSERT INTO workflow_company_capacity (company_id,job_limit,updated_by) \
                         VALUES ($1,$2,$3) ON CONFLICT (company_id) DO UPDATE SET \
                         job_limit=EXCLUDED.job_limit,updated_by=EXCLUDED.updated_by, \
                         updated_at=clock_timestamp()",
                    )
                    .bind(write.company)
                    .bind(i32::from(limit))
                    .bind(write.actor)
                    .execute(&mut *tx)
                    .await?;
                }
                None => {
                    sqlx::query("DELETE FROM workflow_company_capacity WHERE company_id=$1")
                        .bind(write.company)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            withdraw_offer(&mut tx).await?;
            tx.commit().await?;
            Ok(())
        })
        .await
        .map_err(|_| lease::timed_out())?
    }
}

async fn begin(p: &PostgresPersistence) -> AppResult<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = p.pool.begin().await?;
    sqlx::query("SELECT set_config('lock_timeout','1000ms',true),set_config('statement_timeout','1000ms',true)")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Takes back the one outstanding offer of free room, keeping its place in the queue. A lowered
/// limit can fill the company holding it; that company would then never use it, and only one
/// offer may exist, so no other company could be offered the room. The next claim offers again.
async fn withdraw_offer(db: &mut PgConnection) -> AppResult<()> {
    sqlx::query(
        "UPDATE workflow_dispatch_demand SET opportunity_until=NULL WHERE opportunity_until IS NOT NULL",
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn lock_row(db: &mut PgConnection) -> AppResult<CapacityRow> {
    let default = WorkflowCapacityPolicy::default();
    sqlx::query("INSERT INTO workflow_capacity_policy (singleton,global_limit,company_limit) VALUES (true,$1,$2) ON CONFLICT (singleton) DO NOTHING")
        .bind(i32::from(default.global())).bind(i32::from(default.company())).execute(&mut *db).await?;
    Ok(sqlx::query_as::<_, CapacityRow>("SELECT global_limit,company_limit,revision FROM workflow_capacity_policy WHERE singleton FOR UPDATE")
        .fetch_one(db).await?)
}

/// Call only after the caller owns its run, execution and job. Never acquire a
/// different run or a root budget after this lock. There are no ancestor FKs.
pub(super) async fn lock(db: &mut PgConnection) -> AppResult<WorkflowCapacityPolicy> {
    lock_row(db).await?.policy()
}

/// The jobs running now: claimed under a live lease, on a run that can still use them. What the
/// limits count, shared by the claim and the operator's view of it.
macro_rules! live_jobs {
    () => {
        r#"
    FROM background_tasks AS job
    JOIN workflow_executions AS execution
      ON execution.company_id=job.company_id AND execution.id=job.workflow_execution_id
    JOIN workflow_runs AS run
      ON run.company_id=execution.company_id AND run.id=execution.run_id
    LEFT JOIN workflow_company_capacity AS capacity ON capacity.company_id=job.company_id
    WHERE job.status='processing'
      AND job.lock_expires_at > clock_timestamp() AND execution.completed_at IS NULL
      AND run.state IN ('queued','running') AND run.deadline > clock_timestamp()
"#
    };
}
pub(super) const LIVE_JOBS: &str = live_jobs!();

/// One running job's company, with the company's own limit where an operator set one.
#[derive(sqlx::FromRow)]
pub(super) struct LiveJob {
    pub(super) company_id: Uuid,
    job_limit: Option<i32>,
}

impl LiveJob {
    pub(super) fn own_limit(&self) -> AppResult<Option<u16>> {
        self.job_limit.map(limit).transpose()
    }
}

/// Read only after holding the singleton, which also serializes changes to a company's own
/// limit; bounded by the global ceiling.
pub(super) async fn live_jobs(db: &mut PgConnection, limit: u16) -> AppResult<Vec<LiveJob>> {
    Ok(sqlx::query_as(LIVE_COMPANIES_SQL)
        .bind(i64::from(limit))
        .fetch_all(db)
        .await?)
}

pub(super) const LIVE_COMPANIES_SQL: &str = concat!(
    "SELECT job.company_id,capacity.job_limit",
    live_jobs!(),
    "LIMIT $1"
);

#[cfg(test)]
impl PostgresPersistence {
    /// Sets the limits a test needs, whatever is installed and without naming an operator.
    pub(super) async fn configure_capacity(&self, policy: WorkflowCapacityPolicy) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO workflow_capacity_policy (singleton,global_limit,company_limit) \
             VALUES (true,$1,$2) ON CONFLICT (singleton) DO UPDATE SET \
             global_limit=EXCLUDED.global_limit,company_limit=EXCLUDED.company_limit, \
             revision=workflow_capacity_policy.revision+1",
        )
        .bind(i32::from(policy.global()))
        .bind(i32::from(policy.company()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
