use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::AppResult,
    domain::workflow::CompanyId,
    entities::meeting::{MeetingSessionId, ScopedMeeting},
};

use super::{
    admission::hidden,
    deletion::RETRY_LIMIT,
    jobs::{PROVIDER_PURGE_ELIGIBILITY, PROVIDER_RETRY_PENDING},
    leases::lock_company_custody,
    recording::RECORDING_JOB_ELIGIBILITY,
    transitions::load_session,
};

#[derive(sqlx::FromRow)]
pub(crate) struct MeetingOperationsSnapshot {
    pub pending: i64,
    pub leased: i64,
    pub failed: i64,
    pub outcome_unknown: i64,
    pub provider_retries_waiting: i64,
    pub storage_attention: i64,
    pub memory_attention: i64,
    pub oldest_cleanup_seconds: f64,
}

impl PostgresPersistence {
    /// Schedule the original failed cleanup obligation for a retained meeting.
    pub async fn redrive_meeting_cleanup(
        &self,
        company: CompanyId,
        session: MeetingSessionId,
        job: uuid::Uuid,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        if !lock_company_custody(&mut tx, company).await? {
            return Err(hidden());
        }
        let meeting = ScopedMeeting { company, session };
        let session = load_session(&mut tx, meeting)
            .await?
            .filter(|session| {
                session.deletion_requested_at.is_none() && session.status != "deleted"
            })
            .ok_or_else(hidden)?;
        let changed = sqlx::query(&format!(
            "UPDATE meeting_jobs AS job SET state='pending',attempts=0,failure_code=NULL,
                 available_at=clock_timestamp()
             FROM meeting_sessions AS session
             WHERE (job.company_id,job.meeting_session_id,job.generation,job.id)=($1,$2,$3,$4)
               AND (session.company_id,session.id,session.generation)=
                   (job.company_id,job.meeting_session_id,job.generation)
               AND job.state='failed' AND (
                 (job.action IN ('leave_provider','purge_provider') AND session.source='remote_bot'
                    AND {PROVIDER_PURGE_ELIGIBILITY})
                 OR (job.action IN ('purge_objects','fence_capture_uploads') AND session.source='in_person'
                    AND {RECORDING_JOB_ELIGIBILITY})
                 OR job.action='retire_exports')"
        ))
        .bind(session.company_id)
        .bind(session.id)
        .bind(session.generation)
        .bind(job)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 1 {
            return Err(hidden());
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn meeting_operations(&self) -> AppResult<MeetingOperationsSnapshot> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout = '2s'")
            .execute(&mut *tx)
            .await?;
        let snapshot = sqlx::query_as(
            "WITH jobs AS (
                SELECT count(*) FILTER (WHERE state='pending') AS pending,
                    count(*) FILTER (WHERE state='leased') AS leased,
                    count(*) FILTER (WHERE state='failed') AS failed,
                    count(*) FILTER (WHERE state='outcome_unknown') AS outcome_unknown,
                    count(*) FILTER (WHERE state='pending' AND failure_code=$1
                        AND action IN ('poll_provider','leave_provider','purge_provider'))
                        AS provider_retries_waiting,
                    min(created_at) FILTER (WHERE action IN ('leave_provider','purge_provider',
                        'purge_objects','fence_capture_uploads','retire_exports','erase')) AS oldest_cleanup
                FROM meeting_jobs
                WHERE state IN ('pending','leased','failed','outcome_unknown')
             ), erasures AS (
                SELECT operation.company_id, operation.meeting_session_id, operation.created_at,
                    operation.memory_tenant IS NOT NULL AND operation.memory_erased_at IS NULL
                        AND operation.memory_attempts>=$2
                        AND operation.memory_available_at<=statement_timestamp() AS memory_exhausted
                FROM meeting_erasure_operations operation WHERE operation.finished_at IS NULL
             )
             SELECT jobs.pending,jobs.leased,jobs.failed,jobs.outcome_unknown,jobs.provider_retries_waiting,
                (SELECT count(*) FROM meeting_objects object JOIN erasures
                    USING (company_id,meeting_session_id)
                    WHERE object.state<>'purged' AND object.erasure_attempts>=$2
                      AND object.erasure_available_at<=statement_timestamp()) AS storage_attention,
                (SELECT count(*) FROM erasures WHERE memory_exhausted) AS memory_attention,
                greatest(0,extract(epoch FROM statement_timestamp()-least(
                    jobs.oldest_cleanup,(SELECT min(created_at) FROM erasures))))::float8 AS oldest_cleanup_seconds
             FROM jobs",
        )
        .bind(PROVIDER_RETRY_PENDING)
        .bind(RETRY_LIMIT)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(snapshot)
    }
}
