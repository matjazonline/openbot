use super::work_limits::{WORK_LIMIT_COLUMNS, WorkLimitRow, stored_limit as limit};
use super::*;
use crate::application::workflow::{
    capacity::{
        CompanyLimitWrite, CompanyLimits, InstalledCapacity, InstalledCompanyLimits, LimitChange,
        PolicyWrite, WorkflowCapacity, WorkflowCapacityPolicy,
    },
    work_limits::{WorkLimit, WorkLimits},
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

#[derive(sqlx::FromRow)]
struct CompanyRow {
    job_limit: Option<i32>,
    #[sqlx(flatten)]
    work: WorkLimitRow,
    revision: i64,
}

#[derive(sqlx::FromRow)]
struct InstalledRow {
    #[sqlx(flatten)]
    capacity: CapacityRow,
    #[sqlx(flatten)]
    work: WorkLimitRow,
    changed_by: Option<String>,
    updated_at: DateTime<Utc>,
}

#[async_trait]
impl WorkflowCapacity for PostgresPersistence {
    async fn capacity(&self) -> AppResult<InstalledCapacity> {
        let row = sqlx::query_as::<_, InstalledRow>(&format!(
            "SELECT policy.global_limit,policy.company_limit,{WORK_LIMIT_COLUMNS},policy.revision,policy.updated_at, \
                    account.username::text AS changed_by \
             FROM workflow_capacity_policy AS policy \
             LEFT JOIN users AS account ON account.id=policy.updated_by WHERE policy.singleton"
        ))
        .fetch_optional(&self.pool)
        .await?;
        // No claim has run yet: the first one installs exactly this at revision 1.
        let Some(row) = row else {
            return Ok(InstalledCapacity {
                policy: WorkflowCapacityPolicy::default(),
                work: WorkLimits::default(),
                revision: 1,
                changed: None,
            });
        };
        Ok(InstalledCapacity {
            policy: row.capacity.policy()?,
            work: row.work.own()?.over(WorkLimits::default()),
            revision: row.capacity.revision,
            changed: (row.capacity.revision > 1).then_some(LimitChange {
                by: row.changed_by,
                at: row.updated_at,
            }),
        })
    }

    async fn company_limits(&self, company: Uuid) -> AppResult<InstalledCompanyLimits> {
        let mut db = self.pool.acquire().await?;
        company_limits_on(&mut db, company).await
    }

    async fn write_policy(&self, write: PolicyWrite) -> AppResult<()> {
        let work = write.work.accepted()?;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = begin(self).await?;
            if lock_row(&mut tx).await?.revision != write.expected_revision {
                return Err(changed_meanwhile());
            }
            let update = sqlx::query(
                "UPDATE workflow_capacity_policy SET global_limit=$1,company_limit=$2, \
                 updated_by=$3,trigger_run_limit=$4,queued_run_limit=$5,inbound_event_limit=$6, \
                 memory_call_limit=$7,background_memory_call_limit=$8, \
                 revision=revision+1,updated_at=clock_timestamp() WHERE singleton",
            )
            .bind(i32::from(write.policy.global()))
            .bind(i32::from(write.policy.company()))
            .bind(write.actor);
            WorkLimit::ALL
                .iter()
                .fold(update, |update, limit| {
                    update.bind(i32::from(*work.get(*limit)))
                })
                .execute(&mut *tx)
                .await?;
            withdraw_offer(&mut tx).await?;
            tx.commit().await?;
            Ok(())
        })
        .await
        .map_err(|_| lease::timed_out())?
    }

    async fn write_company_limits(&self, write: CompanyLimitWrite) -> AppResult<()> {
        let work = write.limits.work.accepted()?;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = begin(self).await?;
            // The company before the policy row, the order a claim takes them in.
            let company: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM companies WHERE id=$1 AND kind='production' FOR KEY SHARE",
            )
            .bind(write.company)
            .fetch_optional(&mut *tx)
            .await?;
            if company.is_none() {
                return Err(AppError::NotFound("Company not found".into()));
            }
            let policy = lock(&mut tx).await?;
            if company_limits_on(&mut tx, write.company).await?.revision != write.expected_revision
            {
                return Err(changed_meanwhile());
            }
            if let Some(jobs) = write.limits.jobs {
                policy.accepts_company_limit(jobs)?;
            }
            // A cleared limit stays as a row of NULLs: its revision must not start over.
            let upsert = sqlx::query(
                "INSERT INTO workflow_company_capacity AS stored \
                   (company_id,job_limit,updated_by,trigger_run_limit,queued_run_limit, \
                    inbound_event_limit,memory_call_limit,background_memory_call_limit) \
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT (company_id) DO UPDATE SET \
                   job_limit=EXCLUDED.job_limit,updated_by=EXCLUDED.updated_by, \
                   trigger_run_limit=EXCLUDED.trigger_run_limit, \
                   queued_run_limit=EXCLUDED.queued_run_limit, \
                   inbound_event_limit=EXCLUDED.inbound_event_limit, \
                   memory_call_limit=EXCLUDED.memory_call_limit, \
                   background_memory_call_limit=EXCLUDED.background_memory_call_limit, \
                   revision=stored.revision+1,updated_at=clock_timestamp()",
            )
            .bind(write.company)
            .bind(write.limits.jobs.map(i32::from))
            .bind(write.actor);
            WorkLimit::ALL
                .iter()
                .fold(upsert, |upsert, limit| {
                    upsert.bind(work.get(*limit).map(i32::from))
                })
                .execute(&mut *tx)
                .await?;
            withdraw_offer(&mut tx).await?;
            tx.commit().await?;
            Ok(())
        })
        .await
        .map_err(|_| lease::timed_out())?
    }
}

fn changed_meanwhile() -> AppError {
    AppError::Conflict(
        "These limits were changed by someone else. Check the current values and try again.".into(),
    )
}

async fn company_limits_on(
    db: &mut PgConnection,
    company: Uuid,
) -> AppResult<InstalledCompanyLimits> {
    let row = sqlx::query_as::<_, CompanyRow>(&format!(
        "SELECT job_limit,{WORK_LIMIT_COLUMNS},revision FROM workflow_company_capacity \
         WHERE company_id=$1"
    ))
    .bind(company)
    .fetch_optional(db)
    .await?;
    let Some(row) = row else {
        return Ok(InstalledCompanyLimits {
            limits: CompanyLimits::NONE,
            revision: 0,
        });
    };
    Ok(InstalledCompanyLimits {
        limits: CompanyLimits {
            jobs: row.job_limit.map(limit).transpose()?,
            work: row.work.own()?,
        },
        revision: row.revision,
    })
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
    install_default(db).await?;
    Ok(sqlx::query_as::<_, CapacityRow>("SELECT global_limit,company_limit,revision FROM workflow_capacity_policy WHERE singleton FOR UPDATE")
        .fetch_one(db).await?)
}

/// Stores the defaults where no limits are installed yet.
async fn install_default(db: &mut PgConnection) -> AppResult<()> {
    let default = WorkflowCapacityPolicy::default();
    let insert = sqlx::query(
        "INSERT INTO workflow_capacity_policy (singleton,global_limit,company_limit, \
           trigger_run_limit,queued_run_limit,inbound_event_limit,memory_call_limit, \
           background_memory_call_limit) \
         VALUES (true,$1,$2,$3,$4,$5,$6,$7) ON CONFLICT (singleton) DO NOTHING",
    )
    .bind(i32::from(default.global()))
    .bind(i32::from(default.company()));
    WorkLimit::ALL
        .iter()
        .fold(insert, |insert, limit| {
            insert.bind(i32::from(limit.default_value()))
        })
        .execute(db)
        .await?;
    Ok(())
}

/// Call only after the caller owns its run, execution and job. Never acquire a
/// different run or a root budget after this lock. There are no ancestor FKs.
pub(super) async fn lock(db: &mut PgConnection) -> AppResult<WorkflowCapacityPolicy> {
    lock_row(db).await?.policy()
}

pub(super) async fn read_policy_on(db: &mut PgConnection) -> AppResult<WorkflowCapacityPolicy> {
    let row = sqlx::query_as::<_, CapacityRow>(
        "SELECT global_limit,company_limit,revision FROM workflow_capacity_policy WHERE singleton",
    )
    .fetch_optional(db)
    .await?;
    row.map_or_else(|| Ok(WorkflowCapacityPolicy::default()), |row| row.policy())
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
    JOIN companies AS tenant ON tenant.id=job.company_id
    LEFT JOIN workflow_company_capacity AS capacity
      ON capacity.company_id=COALESCE(tenant.source_company_id,job.company_id)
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
    pub(super) source_company_id: Option<Uuid>,
    job_limit: Option<i32>,
}

impl LiveJob {
    pub(super) fn own_limit(&self) -> AppResult<Option<u16>> {
        self.job_limit.map(limit).transpose()
    }
}

/// Bounded by the global ceiling. Allocation holds the singleton while reading these rows.
/// Polling may use a concurrent snapshot as a hint and always rechecks at allocation.
pub(super) async fn live_jobs(db: &mut PgConnection, limit: u16) -> AppResult<Vec<LiveJob>> {
    Ok(sqlx::query_as(LIVE_COMPANIES_SQL)
        .bind(i64::from(limit))
        .fetch_all(db)
        .await?)
}

pub(super) const LIVE_COMPANIES_SQL: &str = concat!(
    "SELECT job.company_id,tenant.source_company_id,capacity.job_limit",
    live_jobs!(),
    "LIMIT $1"
);

#[cfg(test)]
impl PostgresPersistence {
    /// Sets the limits a test needs, whatever is installed and without naming an operator.
    pub(super) async fn configure_capacity(&self, policy: WorkflowCapacityPolicy) -> AppResult<()> {
        let mut db = self.pool.acquire().await?;
        install_default(&mut db).await?;
        sqlx::query(
            "UPDATE workflow_capacity_policy SET global_limit=$1,company_limit=$2, \
             revision=revision+1 WHERE singleton",
        )
        .bind(i32::from(policy.global()))
        .bind(i32::from(policy.company()))
        .execute(&mut *db)
        .await?;
        Ok(())
    }
}
