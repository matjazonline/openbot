use chrono::{DateTime, TimeDelta, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        meetings::{
            ports::{ProviderError, ProviderEventKind, ProviderObservation, ProviderSessionHandle},
            webhook::{
                ClaimedProviderJob, ProviderJobKind, ProviderJobReport, ProviderWork,
                ProviderWorkResult, WorkflowPolicyVerdict,
            },
        },
        transport::lease::WorkerId,
    },
    domain::workflow::CompanyId,
    entities::meeting::{
        MeetingJobId, MeetingProviderAccountId, MeetingRequestId, MeetingSessionId,
        MeetingSessionStatus, ScopedMeeting,
    },
};

use super::{
    super::PostgresPersistence,
    leases::{LeaseColumns, database_now, retry_delay},
    transitions::{
        MeetingAuditActor, SessionRow, apply_observation, bind_handle, dispatch_in_flight, enqueue,
        enqueue_cleanup, expedite_poll, load_session, lock_active_remote_epoch, mark_capture_ended,
        mark_dispatch_outcome_unknown, set_meeting_audit_actor_on, set_status,
        settle_discovered_dispatch,
    },
};

#[derive(sqlx::FromRow)]
struct JobClaimRow {
    #[sqlx(flatten)]
    lease: LeaseColumns,
    meeting_session_id: Uuid,
    generation: i64,
    action: String,
}

pub(super) const PROVIDER_PURGE_ELIGIBILITY: &str = "(job.action<>'purge_provider' OR NOT EXISTS (
                    SELECT 1 FROM meeting_jobs AS leaving
                    WHERE (leaving.company_id,leaving.meeting_session_id)=(job.company_id,job.meeting_session_id)
                      AND leaving.action='leave_provider' AND leaving.state NOT IN ('done','cancelled')
                ))";

pub(super) async fn claim(
    persistence: &PostgresPersistence,
    owner: WorkerId,
) -> AppResult<Option<ClaimedProviderJob>> {
    let row: Option<JobClaimRow> = sqlx::query_as(
        &format!("WITH candidate AS (
            SELECT job.id FROM meeting_jobs AS job
            WHERE job.action IN ('poll_provider','leave_provider','purge_provider')
                AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                  OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
                AND {PROVIDER_PURGE_ELIGIBILITY}
            ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END,job.id
            LIMIT 1 FOR UPDATE OF job SKIP LOCKED
         )
         UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1, lease_owner=$1,
            lease_execution=gen_random_uuid(), lease_expires_at=clock_timestamp()+interval '60 seconds'
         FROM candidate WHERE job.id=candidate.id
         RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
            job.meeting_session_id,job.generation,job.action"),
    ).bind(owner.as_uuid()).fetch_optional(&persistence.pool).await?;
    row.map(|row| {
        Ok(ClaimedProviderJob {
            lease: row.lease.lease(MeetingJobId::new),
            meeting: ScopedMeeting {
                company: CompanyId::new(row.lease.company_id),
                session: MeetingSessionId::new(row.meeting_session_id),
            },
            generation: row.generation,
            kind: ProviderJobKind::from_code(&row.action)
                .ok_or_else(|| AppError::Internal("Invalid meeting lifecycle job".into()))?,
        })
    })
    .transpose()
}

const MAX_CLEANUP_ATTEMPTS: i32 = 16;
pub(super) const PROVIDER_RETRY_PENDING: &str = "provider_retry_pending";
const MAX_POLL_ATTEMPTS: i32 = 512;
const TRANSCRIPT_READINESS: TimeDelta = TimeDelta::minutes(10);
const EXIT_CONFIRMATION: TimeDelta = TimeDelta::minutes(10);

pub(super) async fn live(
    persistence: &PostgresPersistence,
    claim: &ClaimedProviderJob,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM meeting_jobs AS job
         JOIN meeting_sessions AS session ON (session.company_id,session.id)=(job.company_id,job.meeting_session_id)
         WHERE (job.company_id,job.meeting_session_id,job.id,job.generation)=($1,$2,$3,$4)
           AND (job.lease_owner,job.lease_execution)=($5,$6)
           AND job.state='leased' AND job.lease_expires_at>clock_timestamp()
           AND (session.generation=job.generation OR (session.deletion_requested_at IS NOT NULL
              AND session.generation=job.generation+1 AND job.action IN ('leave_provider','purge_provider')))
           AND session.status<>'deleted' 
           AND NOT (job.action='poll_provider' AND session.status IN ('transcribing','completed')))",
    )
    .bind(claim.meeting.company.as_uuid())
    .bind(claim.meeting.session.as_uuid())
    .bind(claim.lease.row.as_uuid())
    .bind(claim.generation)
    .bind(claim.lease.owner.as_uuid())
    .bind(claim.lease.execution.as_uuid())
    .fetch_one(&persistence.pool)
    .await?)
}

pub(super) async fn work(
    persistence: &PostgresPersistence,
    claim: &ClaimedProviderJob,
) -> AppResult<Option<ProviderWork>> {
    let mut tx = persistence.pool.begin().await?;
    let Some(session) = load_session(&mut tx, claim.meeting).await? else {
        return Ok(None);
    };
    let Some(attempt) = owned_attempt(&mut tx, claim).await? else {
        return Ok(None);
    };
    if obsolete(&session, claim) {
        end(&mut tx, claim, Completion::cancelled(), None).await?;
        tx.commit().await?;
        return Ok(None);
    }
    let (Some(account), Some(request), Some(attendance_deadline)) = (
        session.provider_account_id,
        session.provider_request_id,
        session.capture_deadline_at,
    ) else {
        end(&mut tx, claim, Completion::failed("missing_binding"), None).await?;
        tx.commit().await?;
        return Ok(None);
    };
    let now = database_now(&mut tx).await?;
    let following = follow_up_deadline(&session, now);
    let closing = session.closing()?;
    let early = if session.deletion_requested_at.is_some()
        && claim.kind == ProviderJobKind::Leave
        && session.provider_capture_ended_at.is_some()
    {
        Some(Completion::done())
    } else if claim.kind == ProviderJobKind::Poll {
        if closing && session.provider_session_id.is_some() {
            enqueue_cleanup(&mut tx, &session).await?;
            Some(Completion::done())
        } else if attempt > MAX_POLL_ATTEMPTS || following.is_some_and(|deadline| deadline <= now) {
            set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner))
                .await?;
            stop_capture(&mut tx, &session, MeetingSessionStatus::Failed, now).await?;
            Some(Completion::failed("provider_reconcile_exhausted"))
        } else if !closing
            && attendance_deadline <= now
            && session.provider_capture_ended_at.is_none()
        {
            enqueue(
                &mut tx,
                session.scoped(),
                session.generation,
                "leave_provider",
                0,
            )
            .await?;
            Some(Completion::pending(10))
        } else {
            None
        }
    } else {
        (attempt > MAX_CLEANUP_ATTEMPTS).then(|| Completion::failed("cleanup_retry_exhausted"))
    };
    if let Some(early) = early {
        if end(&mut tx, claim, early, following).await? {
            tx.commit().await?;
        }
        return Ok(None);
    }
    if session.provider_session_id.is_none() {
        if dispatch_in_flight(&mut tx, &session).await? {
            // Keep the original sender as the exclusive owner until it settles
            // or expires, so readiness cannot orphan a live dispatch lease.
            if end(&mut tx, claim, Completion::pending(10), following).await? {
                tx.commit().await?;
            }
            return Ok(None);
        }
        mark_dispatch_outcome_unknown(&mut tx, &session).await?;
    }
    let expected = session.provider_state()?;
    tx.commit().await?;

    // Credential loading and provider I/O are outside the claim transaction.
    let account = persistence
        .meeting_provider_account(
            claim.meeting.company,
            MeetingProviderAccountId::new(account),
        )
        .await;
    let Ok(Some(account)) = account else {
        finish(
            persistence,
            claim,
            ProviderJobReport {
                expected: Some(expected),
                result: ProviderWorkResult::Failed(ProviderError::Authentication),
                may_retrieve: WorkflowPolicyVerdict::Unavailable,
            },
        )
        .await?;
        return Ok(None);
    };
    Ok(Some(ProviderWork {
        account,
        request: MeetingRequestId::new(request),
        handle: session.provider_session_id.map(ProviderSessionHandle::new),
        closing,
        expected,
    }))
}

pub(super) async fn finish(
    persistence: &PostgresPersistence,
    claim: &ClaimedProviderJob,
    report: ProviderJobReport,
) -> AppResult<()> {
    let mut tx = persistence.pool.begin().await?;
    let active_epoch = if claim.kind == ProviderJobKind::Poll {
        lock_active_remote_epoch(&mut tx, claim.meeting.company).await?
    } else {
        None
    };
    let Some(mut session) = load_session(&mut tx, claim.meeting).await? else {
        return Ok(());
    };
    let Some(attempt) = owned_attempt(&mut tx, claim).await? else {
        return Ok(());
    };
    let now = database_now(&mut tx).await?;
    set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner)).await?;
    let mut outcome =
        if obsolete(&session, claim) || matches!(report.result, ProviderWorkResult::Superseded) {
            Completion::cancelled()
        } else if session.deletion_requested_at.is_some()
            && claim.kind == ProviderJobKind::Leave
            && session.provider_capture_ended_at.is_some()
        {
            Completion::done()
        } else if claim.kind == ProviderJobKind::Poll
            && report.expected != Some(session.provider_state()?)
        {
            // A newer callback won while the request was in flight. Re-evaluate the
            // new state on the next claim without letting this result mutate it.
            Completion::pending(0)
        } else {
            completion(&mut tx, &mut session, claim, report, now, active_epoch).await?
        };
    if outcome.state == "pending"
        && claim.kind != ProviderJobKind::Poll
        && attempt >= MAX_CLEANUP_ATTEMPTS
    {
        outcome = Completion::failed("cleanup_retry_exhausted");
    }
    if outcome.retry {
        outcome.delay = retry_delay(attempt, claim.lease.row.as_uuid(), outcome.delay);
    }
    let deadline = if claim.kind == ProviderJobKind::Poll {
        // If a call crossed the cap, claim again immediately to stage leave.
        if !session.closing()? && session.provider_capture_ended_at.is_none() {
            session.capture_deadline_at
        } else {
            follow_up_deadline(&session, now)
        }
    } else {
        None
    };
    if end(&mut tx, claim, outcome, deadline).await? {
        tx.commit().await?;
    }
    Ok(())
}

fn obsolete(session: &SessionRow, claim: &ClaimedProviderJob) -> bool {
    let continues_cleanup = session.deletion_requested_at.is_some()
        && claim.generation == session.dispatch_generation()
        && matches!(claim.kind, ProviderJobKind::Leave | ProviderJobKind::Purge);
    (session.generation != claim.generation && !continues_cleanup)
        || session.status == "deleted"
        || (claim.kind == ProviderJobKind::Poll
            && matches!(session.status.as_str(), "transcribing" | "completed"))
}

// The attendance cap stops upstream capture. The readiness budget starts only
// after proof of exit, so the provider can finish producing a capped capture.
fn follow_up_deadline(session: &SessionRow, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if let Some(ended) = session.provider_capture_ended_at {
        return Some(ended + TRANSCRIPT_READINESS);
    }
    session.capture_deadline_at.map(|attendance| {
        if now < attendance {
            attendance
        } else {
            attendance + EXIT_CONFIRMATION
        }
    })
}

async fn owned_attempt(
    tx: &mut PgConnection,
    claim: &ClaimedProviderJob,
) -> AppResult<Option<i32>> {
    Ok(sqlx::query_scalar(
        "SELECT attempts FROM meeting_jobs
          WHERE (company_id,meeting_session_id,id,generation)=($1,$2,$3,$4)
              AND (lease_owner,lease_execution)=($5,$6) AND state='leased'
              AND lease_expires_at>clock_timestamp() FOR UPDATE",
    )
    .bind(claim.meeting.company.as_uuid())
    .bind(claim.meeting.session.as_uuid())
    .bind(claim.lease.row.as_uuid())
    .bind(claim.generation)
    .bind(claim.lease.owner.as_uuid())
    .bind(claim.lease.execution.as_uuid())
    .fetch_optional(tx)
    .await?)
}

async fn end(
    tx: &mut PgConnection,
    claim: &ClaimedProviderJob,
    outcome: Completion,
    deadline: Option<DateTime<Utc>>,
) -> AppResult<bool> {
    Ok(sqlx::query(
        "UPDATE meeting_jobs SET state=$7, failure_code=$8,
        lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL,
        available_at=least($10,clock_timestamp()+($9::bigint * interval '1 second'))
        WHERE (company_id,meeting_session_id,id,generation)=($1,$2,$3,$4)
          AND (lease_owner,lease_execution)=($5,$6) AND state='leased' AND lease_expires_at>clock_timestamp()",
    )
    .bind(claim.meeting.company.as_uuid())
    .bind(claim.meeting.session.as_uuid())
    .bind(claim.lease.row.as_uuid())
    .bind(claim.generation)
    .bind(claim.lease.owner.as_uuid())
    .bind(claim.lease.execution.as_uuid())
    .bind(outcome.state)
    .bind(outcome.reason)
    .bind(outcome.delay)
    .bind(deadline)
    .execute(tx)
    .await?
    .rows_affected() == 1)
}

struct Completion {
    state: &'static str,
    reason: Option<&'static str>,
    delay: i64,
    retry: bool,
}

impl Completion {
    fn done() -> Self {
        Self {
            state: "done",
            reason: None,
            delay: 0,
            retry: false,
        }
    }

    fn cancelled() -> Self {
        Self {
            state: "cancelled",
            ..Self::done()
        }
    }

    fn pending(delay: i64) -> Self {
        Self {
            state: "pending",
            delay,
            ..Self::done()
        }
    }

    fn retry(delay: i64) -> Self {
        Self {
            reason: Some(PROVIDER_RETRY_PENDING),
            retry: true,
            ..Self::pending(delay)
        }
    }

    fn failed(reason: &'static str) -> Self {
        Self {
            state: "failed",
            reason: Some(reason),
            ..Self::done()
        }
    }
}

async fn completion(
    tx: &mut PgConnection,
    session: &mut SessionRow,
    claim: &ClaimedProviderJob,
    report: ProviderJobReport,
    now: DateTime<Utc>,
    active_epoch: Option<i64>,
) -> AppResult<Completion> {
    match report.result {
        ProviderWorkResult::Settled => {
            if claim.kind == ProviderJobKind::Leave {
                mark_capture_ended(tx, session).await?;
                expedite_poll(tx, session).await?;
            }
            Ok(Completion::done())
        }
        ProviderWorkResult::Observation(observation) => {
            observed(
                tx,
                session,
                claim.kind,
                observation,
                report.may_retrieve,
                active_epoch,
            )
            .await
        }
        ProviderWorkResult::PolicyRefused => {
            stop_capture(tx, session, MeetingSessionStatus::Cancelled, now).await?;
            Ok(Completion::done())
        }
        ProviderWorkResult::PolicyUnavailable | ProviderWorkResult::MissingHandle => {
            Ok(Completion::retry(15))
        }
        ProviderWorkResult::Failed(ProviderError::NotFound)
            if claim.kind == ProviderJobKind::Poll && session.provider_session_id.is_some() =>
        {
            mark_capture_ended(tx, session).await?;
            stop_capture(tx, session, MeetingSessionStatus::Failed, now).await?;
            Ok(Completion::done())
        }
        ProviderWorkResult::Failed(ProviderError::Retryable { after_seconds }) => {
            Ok(Completion::retry(after_seconds.unwrap_or(2).min(180) as i64))
        }
        ProviderWorkResult::Failed(_) if claim.kind == ProviderJobKind::Poll => {
            stop_capture(tx, session, MeetingSessionStatus::Failed, now).await?;
            Ok(Completion::failed("provider_reconcile_unresolved"))
        }
        ProviderWorkResult::Failed(_) => Ok(Completion::failed("provider_cleanup_unresolved")),
        ProviderWorkResult::Superseded => Ok(Completion::cancelled()),
    }
}

async fn observed(
    tx: &mut PgConnection,
    session: &mut SessionRow,
    job: ProviderJobKind,
    observation: ProviderObservation,
    policy: WorkflowPolicyVerdict,
    active_epoch: Option<i64>,
) -> AppResult<Completion> {
    let discovering = session.provider_session_id.is_none();
    let tied = session.provider_request_id == observation.request.map(MeetingRequestId::as_uuid);
    if (observation.request.is_some() && !tied)
        || (discovering && !tied)
        || !bind_handle(tx, session, observation.handle).await?
    {
        return Ok(Completion::failed("provider_binding_mismatch"));
    }
    if discovering || tied {
        settle_discovered_dispatch(tx, session).await?;
    }
    if job != ProviderJobKind::Poll {
        // A cleanup lookup has settled identity only. The next claim addresses
        // the bound resource using the same cleanup job identity.
        return Ok(Completion::pending(0));
    }
    if session.closing()? {
        apply_observation(
            tx,
            session,
            observation,
            WorkflowPolicyVerdict::Deny,
            active_epoch,
        )
        .await?;
        enqueue_cleanup(tx, session).await?;
        return Ok(Completion::done());
    }
    let ready = observation.kind == ProviderEventKind::Ready;
    let advanced = apply_observation(tx, session, observation, policy, active_epoch).await?;
    if advanced
        .is_some_and(|status| status.terminal() || status == MeetingSessionStatus::Transcribing)
    {
        return Ok(Completion::done());
    }
    if ready && policy == WorkflowPolicyVerdict::Unavailable {
        return Ok(Completion::retry(10));
    }
    Ok(Completion::pending(
        if session.provider_capture_ended_at.is_some() {
            10
        } else {
            90
        },
    ))
}

async fn stop_capture(
    tx: &mut PgConnection,
    session: &SessionRow,
    status: MeetingSessionStatus,
    now: DateTime<Utc>,
) -> AppResult<()> {
    if !session.closing()? {
        set_status(tx, session, session.state()?, status, now).await?;
    }
    enqueue_cleanup(tx, session).await
}
