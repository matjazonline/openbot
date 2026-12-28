use chrono::{DateTime, Utc};
use sqlx::{Acquire, PgConnection};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        meetings::{
            ports::{ProviderEventKind, ProviderObservation, ProviderSessionHandle},
            webhook::{ProviderState, WorkflowPolicyVerdict},
        },
        transport::lease::{ExecutionLease, WorkerId},
    },
    domain::workflow::CompanyId,
    entities::meeting::{
        MeetingJobId, MeetingProviderAccountId, MeetingRequestId, MeetingSessionId,
        MeetingSessionStatus, MeetingSource, ScopedMeeting,
    },
};

use super::{super::PostgresPersistence, leases::LeaseColumns};

#[derive(Debug, Clone, Copy)]
pub struct DispatchReservation {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub lease: ExecutionLease<MeetingJobId>,
    pub account: MeetingProviderAccountId,
    pub request: MeetingRequestId,
    pub deadline: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy)]
pub enum MeetingAuditActor {
    User(Uuid),
    Worker(crate::application::transport::lease::WorkerId),
}

pub async fn set_meeting_audit_actor_on(
    tx: &mut PgConnection,
    actor: MeetingAuditActor,
) -> AppResult<()> {
    let (id, kind) = match actor {
        MeetingAuditActor::User(user) => (user, "user"),
        MeetingAuditActor::Worker(worker) => (worker.as_uuid(), "worker"),
    };
    sqlx::query(
        "SELECT set_config('openbot.meeting_audit_actor',$1,true),
        set_config('openbot.meeting_audit_actor_kind',$2,true)",
    )
    .bind(id.to_string())
    .bind(kind)
    .execute(tx)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct ClaimedDispatch {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub lease: ExecutionLease<MeetingJobId>,
}

pub async fn enqueue_meeting_dispatch_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
    delay_seconds: i64,
) -> AppResult<()> {
    enqueue(tx, meeting, generation, "dispatch", delay_seconds).await
}

impl PostgresPersistence {
    /// An expired claim can issue a new execution only before any transmission was armed.
    /// Once the session is Dispatching, its durable poll intent owns reconciliation.
    pub async fn claim_meeting_dispatch(
        &self,
        owner: WorkerId,
    ) -> AppResult<Option<ClaimedDispatch>> {
        #[derive(sqlx::FromRow)]
        struct Row {
            #[sqlx(flatten)]
            lease: LeaseColumns,
            meeting_session_id: Uuid,
            generation: i64,
        }
        let row: Option<Row> = sqlx::query_as(
            "WITH candidate AS (
                SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
                  ON (session.company_id,session.id,session.generation)=
                     (job.company_id,job.meeting_session_id,job.generation)
                WHERE job.action='dispatch' AND session.status='scheduled' AND session.deletion_requested_at IS NULL
                  AND EXISTS (SELECT 1 FROM company_meeting_settings AS settings
                    WHERE settings.company_id=session.company_id AND settings.enabled AND settings.remote_enabled
                      AND session.capture_source_epoch=settings.remote_capture_epoch)
                  AND NOT EXISTS (SELECT 1 FROM meeting_calendar_occurrences AS occurrence
                    JOIN meeting_calendar_rules AS rule ON (rule.company_id,rule.id)=(occurrence.company_id,occurrence.rule_id)
                    WHERE (occurrence.company_id,occurrence.meeting_session_id)=(session.company_id,session.id)
                      AND (NOT occurrence.eligible OR NOT rule.enabled OR occurrence.rule_revision<>rule.rule_revision
                        OR (rule.attempts>=8 AND COALESCE(rule.lease_expires_at,rule.next_sync_at)<=clock_timestamp())))
                  AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                    OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
                ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END,job.id
                LIMIT 1 FOR UPDATE OF job SKIP LOCKED
             )
             UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1,
                 lease_owner=$1,lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
             FROM candidate WHERE job.id=candidate.id
             RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
                 job.meeting_session_id,job.generation",
        ).bind(owner.as_uuid()).fetch_optional(&self.pool).await?;
        Ok(row.map(|row| ClaimedDispatch {
            meeting: ScopedMeeting {
                company: CompanyId::new(row.lease.company_id),
                session: MeetingSessionId::new(row.meeting_session_id),
            },
            generation: row.generation,
            lease: row.lease.lease(MeetingJobId::new),
        }))
    }
}

pub(super) async fn owns_dispatch(
    tx: &mut PgConnection,
    dispatch: DispatchReservation,
) -> AppResult<bool> {
    let owned: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM meeting_jobs
          WHERE (company_id,meeting_session_id,id,generation)=($1,$2,$3,$4)
              AND (lease_owner,lease_execution)=($5,$6) AND action='dispatch'
              AND state='leased' AND lease_expires_at>clock_timestamp() FOR UPDATE",
    )
    .bind(dispatch.meeting.company.as_uuid())
    .bind(dispatch.meeting.session.as_uuid())
    .bind(dispatch.lease.row.as_uuid())
    .bind(dispatch.generation)
    .bind(dispatch.lease.owner.as_uuid())
    .bind(dispatch.lease.execution.as_uuid())
    .fetch_optional(tx)
    .await?;
    Ok(owned.is_some())
}

/// Implemented on the admitting transaction so the quota reservation, operation identity and
/// external-effect fence can commit together. Network work starts after the caller commits.
pub async fn begin_dispatch_on(
    tx: &mut PgConnection,
    dispatch: DispatchReservation,
) -> AppResult<bool> {
    let Some(session) = load_session(tx, dispatch.meeting).await? else {
        return Ok(false);
    };
    if session.generation != dispatch.generation
        || session.status != "scheduled"
        || !owns_dispatch(tx, dispatch).await?
    {
        return Ok(false);
    }
    set_meeting_audit_actor_on(tx, MeetingAuditActor::Worker(dispatch.lease.owner)).await?;
    let count = sqlx::query(
        "UPDATE meeting_sessions AS session SET status='dispatching',
            provider_account_id=$3, provider_request_id=$4, capture_deadline_at=$5,
            provider_dispatched_at=clock_timestamp(), updated_at=clock_timestamp()
         WHERE (session.company_id,session.id)=($1,$2) AND session.generation=$6
           AND session.source='remote_bot' AND session.status='scheduled' AND session.deletion_requested_at IS NULL
           AND session.capture_reserved_at IS NOT NULL AND session.consent_confirmed_at <= clock_timestamp()
           AND (session.scheduled_start_at IS NULL OR session.scheduled_start_at <= clock_timestamp() + interval '60 seconds')
           AND EXISTS (SELECT 1 FROM company_meeting_settings AS settings WHERE settings.company_id=$1
               AND settings.provider_account_id=$3 AND settings.enabled AND settings.remote_enabled
               AND session.capture_source_epoch=settings.remote_capture_epoch)",
    ).bind(dispatch.meeting.company.as_uuid()).bind(dispatch.meeting.session.as_uuid())
        .bind(dispatch.account.as_uuid()).bind(dispatch.request.as_uuid()).bind(dispatch.deadline)
        .bind(dispatch.generation).execute(&mut *tx).await?.rows_affected();
    if count == 0 {
        return Ok(false);
    }
    enqueue(
        tx,
        dispatch.meeting,
        dispatch.generation,
        "poll_provider",
        10,
    )
    .await?;
    Ok(true)
}

impl PostgresPersistence {
    pub async fn record_meeting_dispatch_handle(
        &self,
        dispatch: DispatchReservation,
        handle: ProviderSessionHandle,
    ) -> AppResult<bool> {
        let mut tx = self.pool.begin().await?;
        let Some(mut session) = load_session(&mut tx, dispatch.meeting).await? else {
            return Ok(false);
        };
        if session.provider_account_id != Some(dispatch.account.as_uuid())
            || session.provider_request_id != Some(dispatch.request.as_uuid())
        {
            return Ok(false);
        }
        if session.provider_session_id == Some(handle.as_uuid()) {
            return Ok(true);
        }
        let closing = session.closing()?;
        if !closing
            && (session.generation != dispatch.generation
                || !owns_dispatch(&mut tx, dispatch).await?)
        {
            return Ok(false);
        }
        if !bind_handle(&mut tx, &mut session, handle).await? {
            return Ok(false);
        }
        // A late authenticated answer may resolve its original obligation and schedule
        // compensation. It cannot settle another execution or generation.
        sqlx::query("UPDATE meeting_jobs SET state='done', lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
             WHERE (company_id,meeting_session_id,id,generation)=($1,$2,$3,$4) AND action='dispatch'
               AND (state='outcome_unknown' OR
                    (state='leased' AND (lease_owner,lease_execution)=($5,$6)))")
            .bind(session.company_id).bind(session.id).bind(dispatch.lease.row.as_uuid())
            .bind(dispatch.generation).bind(dispatch.lease.owner.as_uuid())
            .bind(dispatch.lease.execution.as_uuid()).execute(&mut *tx).await?;
        if closing {
            enqueue_cleanup(&mut tx, &session).await?;
        }
        tx.commit().await?;
        Ok(true)
    }
}

#[derive(sqlx::FromRow)]
pub(super) struct SessionRow {
    pub company_id: Uuid,
    pub id: Uuid,
    pub status: String,
    pub generation: i64,
    pub deletion_requested_at: Option<DateTime<Utc>>,
    pub provider_account_id: Option<Uuid>,
    pub provider_session_id: Option<Uuid>,
    pub provider_request_id: Option<Uuid>,
    pub provider_event_at: Option<DateTime<Utc>>,
    pub provider_capture_ended_at: Option<DateTime<Utc>>,
    pub provider_noncreation_at: Option<DateTime<Utc>>,
    pub capture_deadline_at: Option<DateTime<Utc>>,
    pub capture_source_epoch: i64,
}

impl SessionRow {
    pub fn scoped(&self) -> ScopedMeeting {
        ScopedMeeting {
            company: CompanyId::new(self.company_id),
            session: crate::entities::meeting::MeetingSessionId::new(self.id),
        }
    }
    pub fn state(&self) -> AppResult<MeetingSessionStatus> {
        MeetingSessionStatus::from_code(&self.status)
            .ok_or_else(|| AppError::Internal("Invalid stored meeting status".into()))
    }
    pub(super) fn dispatch_generation(&self) -> i64 {
        // Only the deletion fence increments generation on a session with a request.
        self.generation - i64::from(self.deletion_requested_at.is_some())
    }

    pub fn provider_state(&self) -> AppResult<ProviderState> {
        Ok(ProviderState {
            status: self.state()?,
            event_at: self.provider_event_at,
            capture_ended_at: self.provider_capture_ended_at,
            fenced: self.deletion_requested_at.is_some(),
        })
    }

    pub fn disabled_capture(&self, active_epoch: Option<i64>) -> bool {
        matches!(
            self.status.as_str(),
            "dispatching" | "waiting_room" | "in_call"
        ) && active_epoch != Some(self.capture_source_epoch)
    }

    pub fn closing(&self) -> AppResult<bool> {
        Ok(self.deletion_requested_at.is_some() || self.state()?.terminal())
    }
}

pub(super) const SESSION_PROJECTION: &str =
    "company_id,id,status,generation,deletion_requested_at,provider_account_id,provider_session_id,
        provider_request_id,provider_event_at,provider_capture_ended_at,provider_noncreation_at,capture_deadline_at,capture_source_epoch";

pub(super) async fn load_session(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
) -> AppResult<Option<SessionRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {SESSION_PROJECTION} FROM meeting_sessions
        WHERE (company_id,id)=($1,$2) FOR UPDATE"
    ))
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_optional(tx)
    .await?)
}

/// Advance the local erasure fence on the caller's authorized transaction. The caller owns
/// current deletion authority and enqueues the full erasure inventory before committing.
pub async fn fence_meeting_deletion_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    actor: MeetingAuditActor,
) -> AppResult<i64> {
    let session = load_session(tx, meeting)
        .await?
        .ok_or_else(super::admission::hidden)?;
    if session.deletion_requested_at.is_some() {
        return Ok(session.generation);
    }
    set_meeting_audit_actor_on(tx, actor).await?;
    let generation = sqlx::query_scalar(
        "UPDATE meeting_sessions SET deletion_requested_at=clock_timestamp(),
        generation=generation+1,updated_at=clock_timestamp()
        WHERE (company_id,id,generation)=($1,$2,$3) RETURNING generation",
    )
    .bind(session.company_id)
    .bind(session.id)
    .bind(session.generation)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE meeting_jobs SET state='cancelled',lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        WHERE (company_id,meeting_session_id,generation)=($1,$2,$3)
          AND action IN ('retrieve_transcript','transcribe_audio','publish') AND state IN ('pending','leased')")
        .bind(session.company_id).bind(session.id).bind(session.generation).execute(tx).await?;
    Ok(generation)
}

pub(super) async fn bind_handle(
    tx: &mut PgConnection,
    session: &mut SessionRow,
    handle: ProviderSessionHandle,
) -> AppResult<bool> {
    if session.provider_session_id.is_some() {
        return Ok(session.provider_session_id == Some(handle.as_uuid()));
    }
    if session.status == "deleted"
        || session.provider_request_id.is_none()
        || session.provider_noncreation_at.is_some()
    {
        return Ok(false);
    }
    let mut binding = tx.begin().await?;
    let result = sqlx::query(
        "UPDATE meeting_sessions SET provider_session_id=$3, updated_at=clock_timestamp()
         WHERE (company_id,id)=($1,$2) AND provider_session_id IS NULL",
    )
    .bind(session.company_id)
    .bind(session.id)
    .bind(handle.as_uuid())
    .execute(&mut *binding)
    .await;
    match result {
        Ok(result) => {
            binding.commit().await?;
            if result.rows_affected() != 1 {
                return Ok(false);
            }
            session.provider_session_id = Some(handle.as_uuid());
            Ok(true)
        }
        Err(error)
            if error
                .as_database_error()
                .and_then(|error| error.constraint())
                == Some("meeting_sessions_provider_handle_uidx") =>
        {
            binding.rollback().await?;
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

pub(super) async fn dispatch_in_flight(
    tx: &mut PgConnection,
    session: &SessionRow,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM meeting_jobs
            WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND action='dispatch'
               AND state='leased' AND lease_expires_at>clock_timestamp())",
    )
    .bind(session.company_id)
    .bind(session.id)
    .bind(session.dispatch_generation())
    .fetch_one(tx)
    .await?)
}

pub(super) async fn settle_discovered_dispatch(
    tx: &mut PgConnection,
    session: &SessionRow,
) -> AppResult<()> {
    dispatch_reconciliation(tx, session, "done").await
}

pub(super) async fn mark_dispatch_outcome_unknown(
    tx: &mut PgConnection,
    session: &SessionRow,
) -> AppResult<()> {
    dispatch_reconciliation(tx, session, "outcome_unknown").await
}

async fn dispatch_reconciliation(
    tx: &mut PgConnection,
    session: &SessionRow,
    state: &str,
) -> AppResult<()> {
    // Deletion can advance the session while the original dispatch obligation survives.
    // The session has one immutable request for its lifetime.
    sqlx::query("UPDATE meeting_jobs SET state=$4, lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND action='dispatch'
          AND (state='outcome_unknown' OR (state='leased' AND lease_expires_at<=clock_timestamp()))")
        .bind(session.company_id).bind(session.id).bind(session.dispatch_generation())
        .bind(state).execute(tx).await?;
    Ok(())
}

pub(super) async fn enqueue(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
    action: &str,
    delay_seconds: i64,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO meeting_jobs (company_id,meeting_session_id,generation,action,available_at)
         VALUES ($1,$2,$3,$4,clock_timestamp() + ($5::bigint * interval '1 second'))
         ON CONFLICT (company_id,meeting_session_id,action,generation) DO NOTHING",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .bind(generation)
    .bind(action)
    .bind(delay_seconds)
    .execute(tx)
    .await?;
    Ok(())
}

pub(super) async fn enqueue_cleanup(tx: &mut PgConnection, session: &SessionRow) -> AppResult<()> {
    if session.deletion_requested_at.is_some() {
        if session.provider_request_id.is_none() || session.provider_noncreation_at.is_some() {
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action)
             SELECT $1,$2,$3,requested.action FROM unnest($4::text[]) AS requested(action)
             WHERE NOT EXISTS (SELECT 1 FROM meeting_jobs AS previous
                WHERE (previous.company_id,previous.meeting_session_id,previous.action)=($1,$2,requested.action)
                  AND previous.state<>'cancelled')
             ON CONFLICT (company_id,meeting_session_id,action,generation) DO NOTHING",
        )
        .bind(session.company_id)
        .bind(session.id)
        .bind(session.generation)
        .bind(if session.provider_capture_ended_at.is_none() {
            &["leave_provider", "purge_provider"][..]
        } else {
            &["purge_provider"][..]
        })
        .execute(&mut *tx)
        .await?;
        return Ok(());
    }
    if session.provider_capture_ended_at.is_none() {
        enqueue(
            tx,
            session.scoped(),
            session.generation,
            "leave_provider",
            0,
        )
        .await?;
    }
    enqueue(
        tx,
        session.scoped(),
        session.generation,
        "purge_provider",
        0,
    )
    .await
}

/// Acquire before locking the session so an observation and a committed source disable serialize.
pub(super) async fn lock_active_remote_epoch(
    tx: &mut PgConnection,
    company: CompanyId,
) -> AppResult<Option<i64>> {
    let locked: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT CASE WHEN enabled AND remote_enabled THEN remote_capture_epoch END
         FROM company_meeting_settings WHERE company_id=$1 FOR SHARE",
    )
    .bind(company.as_uuid())
    .fetch_optional(tx)
    .await?;
    Ok(locked.flatten())
}

pub(super) async fn apply_observation(
    tx: &mut PgConnection,
    session: &mut SessionRow,
    observation: ProviderObservation,
    policy: WorkflowPolicyVerdict,
    active_epoch: Option<i64>,
) -> AppResult<Option<MeetingSessionStatus>> {
    use MeetingSessionStatus as Status;
    use ProviderEventKind as Event;

    let state = session.state()?;
    let stale = session
        .provider_event_at
        .is_some_and(|last| observation.event_at < last);
    let disabled_capture = session.disabled_capture(active_epoch);
    let ignore = state == Status::Deleted
        || (state == Status::Transcribing && !session.closing()?)
        || (stale && observation.kind != Event::Ready)
        || (observation.kind == Event::Ready && !observation.capture_ended)
        || (session.provider_capture_ended_at.is_some()
            && matches!(observation.kind, Event::Waiting | Event::Joined));
    if ignore && !disabled_capture {
        return Ok(None);
    }
    if !ignore && observation.capture_ended {
        mark_capture_ended(tx, session).await?;
    }
    if disabled_capture && !session.closing()? {
        set_status(tx, session, state, Status::Cancelled, observation.event_at).await?;
        session.status = Status::Cancelled.as_str().into();
        enqueue_cleanup(tx, session).await?;
        return Ok(Some(Status::Cancelled));
    }
    if session.closing()? {
        if state != Status::Completed {
            enqueue_cleanup(tx, session).await?;
        }
        return Ok(None);
    }

    let next = match observation.kind {
        Event::Waiting => Status::WaitingRoom,
        Event::Joined => Status::InCall,
        Event::Ready if policy == WorkflowPolicyVerdict::Allow => Status::Transcribing,
        Event::Ready if policy == WorkflowPolicyVerdict::Deny => Status::Cancelled,
        Event::Denied => Status::DeniedPermission,
        Event::Failed => Status::Failed,
        _ => state,
    };
    update_poll_schedule(tx, session, &observation).await?;
    if !state.allows(next, MeetingSource::RemoteBot) {
        if state == next
            && matches!(
                observation.kind,
                Event::Waiting | Event::Joined | Event::Left | Event::CompletionHint
            )
        {
            sqlx::query(
                "UPDATE meeting_sessions SET provider_event_at=greatest(provider_event_at,$4)
                WHERE (company_id,id,generation)=($1,$2,$3)",
            )
            .bind(session.company_id)
            .bind(session.id)
            .bind(session.generation)
            .bind(observation.event_at)
            .execute(tx)
            .await?;
        }
        return Ok(None);
    }
    set_status(tx, session, state, next, observation.event_at).await?;
    match next {
        Status::Transcribing => {
            enqueue(
                tx,
                session.scoped(),
                session.generation,
                "retrieve_transcript",
                0,
            )
            .await?
        }
        Status::Cancelled | Status::DeniedPermission | Status::Failed => {
            enqueue_cleanup(tx, session).await?
        }
        _ => {}
    }
    Ok(Some(next))
}

async fn update_poll_schedule(
    tx: &mut PgConnection,
    session: &SessionRow,
    observation: &ProviderObservation,
) -> AppResult<()> {
    use ProviderEventKind as Event;
    match observation.kind {
        Event::CompletionHint | Event::Left => expedite_poll(tx, session).await?,
        Event::Waiting | Event::Joined => {
            sqlx::query(
                "UPDATE meeting_jobs SET available_at=least($4,
                    greatest(available_at,clock_timestamp()+interval '90 seconds'))
                 WHERE (company_id,meeting_session_id,generation)=($1,$2,$3)
                    AND action='poll_provider' AND state='pending'",
            )
            .bind(session.company_id)
            .bind(session.id)
            .bind(session.generation)
            .bind(session.capture_deadline_at)
            .execute(tx)
            .await?;
        }
        _ => {}
    }
    Ok(())
}

pub(super) async fn expedite_poll(tx: &mut PgConnection, session: &SessionRow) -> AppResult<()> {
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=least(available_at,clock_timestamp())
         WHERE (company_id,meeting_session_id,generation)=($1,$2,$3)
           AND action='poll_provider' AND state='pending'",
    )
    .bind(session.company_id)
    .bind(session.id)
    .bind(session.generation)
    .execute(tx)
    .await?;
    Ok(())
}

pub(super) async fn set_status(
    tx: &mut PgConnection,
    session: &SessionRow,
    current: MeetingSessionStatus,
    next: MeetingSessionStatus,
    event_at: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE meeting_sessions SET status=$4, provider_event_at=greatest(provider_event_at,$5),
            terminal_at=CASE WHEN $6 THEN clock_timestamp() ELSE terminal_at END,
            failure_reason=CASE $4 WHEN 'failed' THEN 'provider_capture_failed'
                WHEN 'denied_permission' THEN 'provider_permission_denied' ELSE failure_reason END,
            updated_at=clock_timestamp()
         WHERE (company_id,id,generation)=($1,$2,$3) AND status=$7 AND deletion_requested_at IS NULL",
    ).bind(session.company_id).bind(session.id).bind(session.generation)
        .bind(next.as_str()).bind(event_at).bind(next.terminal()).bind(current.as_str())
        .execute(tx).await?;
    Ok(())
}

pub(super) async fn mark_capture_ended(
    tx: &mut PgConnection,
    session: &mut SessionRow,
) -> AppResult<()> {
    if session.provider_capture_ended_at.is_some() {
        return Ok(());
    }
    session.provider_capture_ended_at = sqlx::query_scalar(
        "UPDATE meeting_sessions SET provider_capture_ended_at=coalesce(provider_capture_ended_at,clock_timestamp()),
           capture_reserved_at=NULL, updated_at=clock_timestamp()
         WHERE (company_id,id,generation)=($1,$2,$3) AND status <> 'deleted'
         RETURNING provider_capture_ended_at",
    ).bind(session.company_id).bind(session.id).bind(session.generation)
        .fetch_optional(&mut *tx).await?;
    if session.deletion_requested_at.is_some() && session.provider_capture_ended_at.is_some() {
        // Bound provider evidence discharges a queued or failed leave. A live lease
        // keeps its owner and will finish or recheck departure on reclamation.
        sqlx::query(
            "UPDATE meeting_jobs SET state='done',failure_code=NULL
             WHERE (company_id,meeting_session_id)=($1,$2)
               AND action='leave_provider' AND state IN ('pending','failed')",
        )
        .bind(session.company_id)
        .bind(session.id)
        .execute(tx)
        .await?;
    }
    Ok(())
}
