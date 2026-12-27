//! Reads behind the operator's company list and detail page. Nothing here is company-authorized:
//! `OperatorCompanyUseCases` admits only operators.
//!
//! Time windows compare against `now()`: `clock_timestamp()` is volatile, so a window written
//! with it cannot bound an index scan and reads everything that is kept.
use super::capacity::LIVE_JOBS;
use super::external_triggers::ACTIVE_TRIGGER_RUNS_SQL;
use super::work_limits::waiting_to_start_on;
use super::*;
use crate::application::{company_load::*, workflow::work_limits::WorkLimit};
use chrono::{DateTime, Utc};
use std::sync::LazyLock;

/// Due jobs a worker could claim if there were room, the same test a claim's demand passes.
const READY_JOBS: &str = r#"
    FROM background_tasks AS job
    JOIN workflow_executions AS execution
      ON execution.company_id=job.company_id AND execution.id=job.workflow_execution_id
    JOIN workflow_runs AS run
      ON run.company_id=execution.company_id AND run.id=execution.run_id
    WHERE job.status='pending' AND job.run_at<=clock_timestamp()
      AND job.retry_count<job.max_retries AND execution.completed_at IS NULL
      AND run.state IN ('queued','running') AND run.deadline>clock_timestamp()
"#;

/// Which companies a load statement covers. `jobs` narrows both job scans, so one company's
/// figures never read another's queue.
struct Scope {
    jobs: &'static str,
    companies: &'static str,
    page: &'static str,
}

/// The per-company counts run once per row of the page, each stopping past [`COUNT_CAP`], after
/// the page is cut.
fn load_sql(scope: Scope) -> String {
    let Scope {
        jobs,
        companies,
        page,
    } = scope;
    let capped = |filter: &str| {
        format!(
            "(SELECT count(*) FROM (SELECT 1 FROM workflow_runs AS run \
              WHERE run.company_id=page.id AND {filter} LIMIT {}) AS counted)",
            COUNT_CAP + 1
        )
    };
    format!(
        r#"
        WITH running AS (SELECT job.company_id,count(*) AS jobs {LIVE_JOBS} {jobs} GROUP BY job.company_id),
        ready AS (SELECT job.company_id,count(*) AS jobs {READY_JOBS} {jobs} GROUP BY job.company_id),
        page AS (
            SELECT company.id,company.name,company.slug::text AS slug,capacity.job_limit,
                   COALESCE(running.jobs,0) AS running_jobs,COALESCE(ready.jobs,0) AS ready_jobs
              FROM companies AS company
              LEFT JOIN running ON running.company_id=company.id
              LEFT JOIN ready ON ready.company_id=company.id
              LEFT JOIN workflow_company_capacity AS capacity ON capacity.company_id=company.id
             WHERE company.kind = 'production' AND ({companies})
             ORDER BY running_jobs DESC,ready_jobs DESC,lower(company.name),company.id
             {page}
        )
        SELECT page.*,{active} AS active_runs,{waiting} AS waiting_runs,{failed} AS failed_runs
          FROM page ORDER BY running_jobs DESC,ready_jobs DESC,lower(name),id"#,
        active = capped("run.state IN ('queued','running')"),
        waiting = capped("run.state='waiting'"),
        failed = capped(
            "run.state='failed' AND run.parent_run_id IS NULL \
             AND run.finished_at>now()-interval '24 hours'"
        ),
    )
}

static COMPANIES_SQL: LazyLock<String> = LazyLock::new(|| {
    load_sql(Scope {
        jobs: "AND company_is_production(job.company_id)",
        companies: "$1::text IS NULL OR strpos(lower(company.name),lower($1))>0 \
                    OR strpos(lower(company.slug::text),lower($1))>0",
        page: "LIMIT $2 OFFSET $3",
    })
});

static COMPANY_SQL: LazyLock<String> = LazyLock::new(|| {
    load_sql(Scope {
        jobs: "AND job.company_id=$1",
        companies: "company.id=$1",
        page: "",
    })
});

const OPEN_RUNS_SQL: &str = r#"
    SELECT run.id,version.title AS workflow,channel.name AS desk,
           run.principal_id IS NOT NULL AS direct,run.state,run.waiting_reason,
           run.created_at,run.deadline,step.step_id,
           COALESCE(job.status='processing' AND job.lock_expires_at>clock_timestamp(),false) AS executing
      FROM workflow_runs AS run
      JOIN workflow_versions AS version
        ON version.company_id=run.company_id AND version.workflow_id=run.workflow_id
       AND version.id=run.version_id
      LEFT JOIN channels AS channel
        ON channel.company_id=run.company_id AND channel.id=run.channel_id
      LEFT JOIN LATERAL (
            SELECT execution.id,execution.step_id FROM workflow_executions AS execution
             WHERE execution.company_id=run.company_id AND execution.run_id=run.id
               AND execution.completed_at IS NULL
             ORDER BY execution.activation DESC LIMIT 1) AS step ON true
      LEFT JOIN background_tasks AS job
        ON job.company_id=run.company_id AND job.workflow_execution_id=step.id
     WHERE run.company_id=$1 AND company_is_production($1) AND run.state IN ('queued','running','waiting')
     ORDER BY (run.state='waiting'),run.created_at,run.id
     LIMIT $2"#;

/// `model_usage_history` holds the calls whose run has been pruned.
const USAGE_SQL: &str = r#"
    SELECT count(*) AS model_calls,COALESCE(sum(input_tokens),0)::bigint AS input_tokens,
           COALESCE(sum(output_tokens),0)::bigint AS output_tokens
      FROM (SELECT input_tokens,output_tokens FROM model_usage_calls
             WHERE company_id=$1 AND requested_at>now()-interval '24 hours'
            UNION ALL
            SELECT input_tokens,output_tokens FROM model_usage_history
             WHERE company_id=$1 AND requested_at>now()-interval '24 hours') AS usage"#;

const FINISHED_SQL: &str = r#"
    SELECT count(*) FILTER (WHERE state='succeeded') AS succeeded_runs,
           count(*) FILTER (WHERE state='failed') AS failed_runs,
           count(*) FILTER (WHERE state='cancelled') AS cancelled_runs
      FROM workflow_runs
     WHERE company_id=$1 AND state IN ('succeeded','failed','cancelled')
       AND parent_run_id IS NULL AND finished_at>now()-interval '24 hours'"#;

/// Each machine samples every ten seconds; its newest sample names its slots. The machines are
/// found by stepping through the (machine_id, sampled_at) key: filtering on the time alone scans
/// the whole week that is kept.
const WORKER_SLOTS_SQL: &str = r#"
    WITH RECURSIVE machine (machine_id) AS (
        SELECT min(machine_id) FROM runtime_metric_samples
        UNION ALL
        SELECT (SELECT min(later.machine_id) FROM runtime_metric_samples AS later
                 WHERE later.machine_id>machine.machine_id)
          FROM machine WHERE machine.machine_id IS NOT NULL
    )
    SELECT count(*) AS machines,COALESCE(sum(newest.slots),0)::bigint AS slots
      FROM machine
      JOIN LATERAL (
            SELECT sample.workflow_worker_slots AS slots FROM runtime_metric_samples AS sample
             WHERE sample.machine_id=machine.machine_id
               AND sample.sampled_at>now()-interval '1 minute'
             ORDER BY sample.sampled_at DESC LIMIT 1) AS newest ON true"#;

#[derive(sqlx::FromRow)]
struct LoadRow {
    id: Uuid,
    name: String,
    slug: String,
    job_limit: Option<i32>,
    running_jobs: i64,
    ready_jobs: i64,
    active_runs: i64,
    waiting_runs: i64,
    failed_runs: i64,
}

impl TryFrom<LoadRow> for CompanyLoad {
    type Error = AppError;
    fn try_from(row: LoadRow) -> AppResult<Self> {
        Ok(Self {
            id: row.id,
            name: row.name,
            slug: row.slug,
            own_limit: row
                .job_limit
                .map(u16::try_from)
                .transpose()
                .map_err(|_| invalid())?,
            running_jobs: row.running_jobs,
            ready_jobs: row.ready_jobs,
            active_runs: CappedCount(row.active_runs),
            waiting_runs: CappedCount(row.waiting_runs),
            failed_runs: CappedCount(row.failed_runs),
        })
    }
}

#[derive(sqlx::FromRow)]
struct OpenRunRow {
    id: Uuid,
    workflow: String,
    desk: Option<String>,
    direct: bool,
    state: String,
    waiting_reason: Option<String>,
    created_at: DateTime<Utc>,
    deadline: DateTime<Utc>,
    step_id: Option<String>,
    executing: bool,
}

impl From<OpenRunRow> for OpenRun {
    fn from(row: OpenRunRow) -> Self {
        Self {
            id: row.id,
            workflow: row.workflow,
            place: match (row.desk, row.direct) {
                (Some(desk), _) => RunPlace::Desk(desk),
                (None, true) => RunPlace::Direct,
                (None, false) => RunPlace::CompanyWide,
            },
            step: row.step_id,
            status: if row.state == "waiting" {
                OpenRunStatus::Waiting(row.waiting_reason)
            } else if row.executing {
                OpenRunStatus::Running
            } else {
                OpenRunStatus::Queued
            },
            created_at: row.created_at,
            deadline: row.deadline,
        }
    }
}

#[derive(sqlx::FromRow)]
struct FinishedRow {
    succeeded_runs: i64,
    failed_runs: i64,
    cancelled_runs: i64,
}

#[derive(sqlx::FromRow)]
struct UsageRow {
    model_calls: i64,
    input_tokens: i64,
    output_tokens: i64,
}

#[derive(sqlx::FromRow)]
struct WorkerSlotsRow {
    machines: i64,
    slots: i64,
}

#[async_trait]
impl CompanyLoadReader for PostgresPersistence {
    async fn deployment_load(&self) -> AppResult<DeploymentLoad> {
        let running_jobs = sqlx::query_scalar(&format!(
            "SELECT count(*) {LIVE_JOBS} AND company_is_production(job.company_id)"
        ))
        .fetch_one(self.pool())
        .await?;
        let workers: WorkerSlotsRow = sqlx::query_as(WORKER_SLOTS_SQL)
            .fetch_one(self.pool())
            .await?;
        Ok(DeploymentLoad {
            running_jobs,
            workers: (workers.machines > 0).then_some(WorkerSlots {
                machines: workers.machines,
                slots: workers.slots,
            }),
        })
    }

    async fn company_loads(&self, query: CompanyLoadQuery) -> AppResult<Vec<CompanyLoad>> {
        sqlx::query_as::<_, LoadRow>(&COMPANIES_SQL)
            .bind(query.search)
            .bind(query.limit)
            .bind(query.offset)
            .fetch_all(self.pool())
            .await?
            .into_iter()
            .map(CompanyLoad::try_from)
            .collect()
    }

    async fn company_load(&self, company: Uuid) -> AppResult<Option<CompanyLoad>> {
        sqlx::query_as::<_, LoadRow>(&COMPANY_SQL)
            .bind(company)
            .fetch_optional(self.pool())
            .await?
            .map(CompanyLoad::try_from)
            .transpose()
    }

    async fn company_activity(&self, company: Uuid) -> AppResult<CompanyActivity> {
        let production: bool = sqlx::query_scalar("SELECT company_is_production($1)")
            .bind(company)
            .fetch_one(self.pool())
            .await?;
        if !production {
            return Err(crate::use_cases::company::company_not_found());
        }
        let finished: FinishedRow = sqlx::query_as(FINISHED_SQL)
            .bind(company)
            .fetch_one(self.pool())
            .await?;
        let usage: UsageRow = sqlx::query_as(USAGE_SQL)
            .bind(company)
            .fetch_one(self.pool())
            .await?;
        let trigger_runs = sqlx::query_scalar(ACTIVE_TRIGGER_RUNS_SQL)
            .bind(company)
            .fetch_one(self.pool())
            .await?;
        let waiting_to_start = waiting_to_start_on(
            &mut *self.pool().acquire().await?,
            company,
            WorkLimit::QueuedRuns.max(),
        )
        .await?;
        Ok(CompanyActivity {
            succeeded_runs: finished.succeeded_runs,
            failed_runs: finished.failed_runs,
            cancelled_runs: finished.cancelled_runs,
            model_calls: usage.model_calls,
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            trigger_runs,
            waiting_to_start,
        })
    }

    async fn open_runs(&self, company: Uuid) -> AppResult<Vec<OpenRun>> {
        Ok(sqlx::query_as::<_, OpenRunRow>(OPEN_RUNS_SQL)
            .bind(company)
            .bind(MAX_OPEN_RUNS)
            .fetch_all(self.pool())
            .await?
            .into_iter()
            .map(OpenRun::from)
            .collect())
    }
}
