use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use url::Url;
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    application::{
        meetings::{
            calendar_sync::PrejoinProof,
            dispatch::{
                ArmedDispatch, DispatchClaim, DispatchOutcome, MeetingActor, MeetingDispatchStore,
                MeetingReadiness,
            },
            ports::DispatchBotRequest,
        },
        transport::lease::WorkerId,
    },
    domain::workflow::CompanyId,
    entities::meeting::{
        MeetingProviderAccountId, MeetingRequestId, MeetingSessionId, ScopedMeeting,
    },
};

use super::{
    DispatchReservation,
    admission::{
        authorize_target, authorized_tx, cancel_on, hidden, lock_settings, reserve_slot,
        session_target,
    },
    leases::{database_now, retry_delay},
    transitions::{
        MeetingAuditActor, begin_dispatch_on, load_session, owns_dispatch,
        set_meeting_audit_actor_on,
    },
};

pub(crate) struct PostgresMeetingDispatch {
    pub persistence: PostgresPersistence,
    pub public_origin: Url,
    pub readiness: MeetingReadiness,
}

fn reservation(claim: DispatchClaim, request: &ArmedDispatch) -> DispatchReservation {
    DispatchReservation {
        meeting: claim.meeting,
        generation: claim.generation,
        lease: claim.lease,
        account: request.account.id,
        request: request.request.id,
        deadline: request.capture_deadline,
    }
}

impl PostgresMeetingDispatch {
    async fn drain_one_disabled(&self, worker: WorkerId) -> AppResult<()> {
        let candidate: Option<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT session.company_id,session.id FROM meeting_sessions AS session
            JOIN company_meeting_settings AS settings ON settings.company_id=session.company_id
            WHERE session.deletion_requested_at IS NULL
              AND ((session.status IN ('scheduled','dispatching','waiting_room','in_call')
                    AND (NOT settings.remote_enabled OR session.capture_source_epoch<>settings.remote_capture_epoch))
                OR (session.status='recording'
                    AND (NOT settings.in_person_enabled OR session.capture_source_epoch<>settings.in_person_capture_epoch)))
            ORDER BY session.updated_at,session.id LIMIT 1",
        ).fetch_optional(&self.persistence.pool).await?;
        let Some((company, id)) = candidate else {
            return Ok(());
        };
        let meeting = ScopedMeeting {
            company: CompanyId::new(company),
            session: MeetingSessionId::new(id),
        };
        let mut tx = self.persistence.pool.begin().await?;
        if !super::leases::lock_company_custody(&mut tx, meeting.company).await? {
            return Ok(());
        }
        let settings = lock_settings(&mut tx, company).await?;
        let Some(row) = load_session(&mut tx, meeting).await? else {
            return Ok(());
        };
        let recording = row.status == "recording";
        let live_remote = matches!(
            row.status.as_str(),
            "scheduled" | "dispatching" | "waiting_room" | "in_call"
        );
        if row.deletion_requested_at.is_some()
            || !(recording && !settings.recording_session_enabled(row.capture_source_epoch)
                || live_remote && !settings.remote_session_enabled(row.capture_source_epoch))
        {
            return Ok(());
        }
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(worker)).await?;
        cancel_on(&mut tx, meeting, None, recording).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn prepare_dispatch(
        &self,
        claim: DispatchClaim,
        proof: Option<PrejoinProof>,
    ) -> AppResult<Option<ArmedDispatch>> {
        let target =
            session_target(&mut *self.persistence.pool.acquire().await?, claim.meeting).await?;
        let actor = MeetingActor {
            company: claim.meeting.company,
            user: target.requested_by_user_id.ok_or_else(hidden)?,
        };
        let (mut tx, authority) =
            authorized_tx(&self.persistence, actor, target.channel_id).await?;
        let settings = lock_settings(&mut tx, actor.company.as_uuid()).await?;
        authorize_target(&mut tx, actor, authority, target.target()?).await?;
        let row = load_session(&mut tx, claim.meeting)
            .await?
            .ok_or_else(hidden)?;
        if !settings.remote_session_enabled(row.capture_source_epoch)
            || !self.readiness.remote_consumer
            || !super::admission::cleanup_ready_on(&mut tx, actor.company.as_uuid(), self.readiness)
                .await?
        {
            return Err(hidden());
        }
        let current = session_target(&mut tx, claim.meeting).await?;
        if current.target()? != target.target()?
            || row.status != "scheduled"
            || row.generation != claim.generation
        {
            return Err(hidden());
        }
        let now = database_now(&mut tx).await?;
        let start: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT scheduled_start_at FROM meeting_sessions WHERE (company_id,id)=($1,$2)",
        )
        .bind(row.company_id)
        .bind(row.id)
        .fetch_one(&mut *tx)
        .await?;
        if start.is_some_and(|start| start <= now) {
            return Err(hidden());
        }
        if !super::calendar::verify_prejoin_on(&mut tx, claim.meeting, proof.as_ref()).await? {
            return Ok(None);
        }
        if !has_reservation(&mut tx, claim.meeting).await? {
            reserve_slot(&mut tx, row.company_id, &settings).await?;
            sqlx::query(
                "UPDATE meeting_sessions SET capture_reserved_at=$3 WHERE (company_id,id)=($1,$2)",
            )
            .bind(row.company_id)
            .bind(row.id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        let account_id =
            MeetingProviderAccountId::new(settings.provider_account_id.ok_or_else(hidden)?);
        let join_url = match proof {
            Some(proof) => {
                let latest = proof.event.link.ok_or_else(hidden)?;
                let envelope = self
                    .persistence
                    .seal_meeting_join_url(claim.meeting, &latest)?;
                sqlx::query("UPDATE meeting_sessions SET encrypted_join_url=$3,platform=$4 WHERE (company_id,id)=($1,$2)")
                    .bind(row.company_id).bind(row.id).bind(envelope).bind(latest.platform().as_str()).execute(&mut *tx).await?;
                latest
            }
            None => self
                .persistence
                .open_meeting_join_on(&mut tx, claim.meeting)
                .await?
                .ok_or_else(hidden)?,
        };
        let slug: String = sqlx::query_scalar("SELECT slug FROM companies WHERE id=$1")
            .bind(row.company_id)
            .fetch_one(&mut *tx)
            .await?;
        let callback_url = self
            .public_origin
            .join(&format!("/webhooks/meetings/{slug}"))
            .map_err(|_| AppError::Internal("Meeting callback is unavailable.".into()))?;
        if callback_url.scheme() != "https" {
            return Err(hidden());
        }
        let duration = chrono::Duration::minutes(i64::from(settings.max_meeting_duration_minutes));
        let id = MeetingRequestId::random();
        let account = self
            .persistence
            .meeting_provider_account_on(&mut tx, actor.company, account_id)
            .await?
            .ok_or_else(hidden)?;
        if !self.readiness.provider(account.kind) {
            return Err(hidden());
        }
        let request = DispatchBotRequest {
            id,
            join_url,
            callback_url,
            display_name: settings.default_bot_display_name,
            admission_deadline: start.unwrap_or(now + chrono::Duration::seconds(60)),
            max_duration_seconds: duration.num_seconds() as u32,
            leave_when_alone_seconds: 2,
        };
        let armed = ArmedDispatch {
            account,
            request,
            capture_deadline: now + duration,
            settings_revision: settings.revision,
        };
        if !begin_dispatch_on(&mut tx, reservation(claim, &armed)).await? {
            return Ok(None);
        }
        tx.commit().await?;
        Ok(Some(armed))
    }

    async fn settle_absent(
        &self,
        claim: DispatchClaim,
        armed: &ArmedDispatch,
        reason: &'static str,
    ) -> AppResult<()> {
        let mut tx = self.persistence.pool.begin().await?;
        if !super::leases::lock_company_custody(&mut tx, claim.meeting.company).await? {
            return Ok(());
        }
        lock_settings(&mut tx, claim.meeting.company.as_uuid()).await?;
        let Some(session) = load_session(&mut tx, claim.meeting).await? else {
            return Ok(());
        };
        if session.provider_account_id != Some(armed.account.id.as_uuid())
            || session.provider_request_id != Some(armed.request.id.as_uuid())
            || session.provider_session_id.is_some()
            || session.provider_noncreation_at.is_some()
            || session.dispatch_generation() != claim.generation
            || !owns_dispatch(&mut tx, reservation(claim, armed)).await?
        {
            return Ok(());
        }
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner)).await?;
        sqlx::query(
            "UPDATE meeting_sessions SET capture_reserved_at=NULL,provider_noncreation_at=clock_timestamp(),
              status=CASE WHEN status='dispatching' AND deletion_requested_at IS NULL THEN 'failed' ELSE status END,
              terminal_at=CASE WHEN status='dispatching' AND deletion_requested_at IS NULL THEN clock_timestamp() ELSE terminal_at END,
              failure_reason=$3,updated_at=clock_timestamp() WHERE (company_id,id)=($1,$2)",
        ).bind(session.company_id).bind(session.id).bind(reason).execute(&mut *tx).await?;
        sqlx::query("UPDATE meeting_jobs SET state='cancelled',lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
            WHERE (company_id,meeting_session_id)=($1,$2) AND action IN ('poll_provider','leave_provider','purge_provider')
                AND state IN ('pending','leased','failed','outcome_unknown')")
            .bind(session.company_id).bind(session.id).execute(&mut *tx).await?;
        if settle_dispatch(&mut tx, claim, "done", Some(reason), 0).await? {
            tx.commit().await?;
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl MeetingDispatchStore for PostgresMeetingDispatch {
    async fn claim_dispatch(&self, worker: WorkerId) -> AppResult<Option<DispatchClaim>> {
        super::admission::expire_join_confirmations(&self.persistence).await?;
        self.drain_one_disabled(worker).await?;
        Ok(self
            .persistence
            .claim_meeting_dispatch(worker)
            .await?
            .map(|claim| DispatchClaim {
                meeting: claim.meeting,
                generation: claim.generation,
                lease: claim.lease,
            }))
    }

    async fn claim_live(&self, claim: DispatchClaim) -> AppResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_jobs
            WHERE (company_id,meeting_session_id,id,generation)=($1,$2,$3,$4)
                AND (lease_owner,lease_execution)=($5,$6) AND action='dispatch'
                AND state='leased' AND lease_expires_at>clock_timestamp())",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(claim.lease.row.as_uuid())
        .bind(claim.generation)
        .bind(claim.lease.owner.as_uuid())
        .bind(claim.lease.execution.as_uuid())
        .fetch_one(&self.persistence.pool)
        .await?)
    }

    async fn arm_dispatch(
        &self,
        claim: DispatchClaim,
        calendar: Option<PrejoinProof>,
    ) -> AppResult<Option<ArmedDispatch>> {
        match self.prepare_dispatch(claim, calendar).await {
            Ok(Some(armed)) => Ok(Some(armed)),
            Ok(None) | Err(AppError::Conflict(_)) => {
                self.defer_dispatch(claim, false).await?;
                Ok(None)
            }
            Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {
                self.defer_dispatch(claim, true).await?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    async fn allow_dispatch(&self, claim: DispatchClaim, armed: &ArmedDispatch) -> AppResult<bool> {
        let request = armed.request.id;
        if !self.claim_live(claim).await? {
            return Ok(false);
        }
        let Some(target) =
            super::calendar::dispatch_session(&self.persistence, claim.meeting, request).await?
        else {
            return Ok(false);
        };
        let actor = MeetingActor {
            company: claim.meeting.company,
            user: target.requested_by_user_id.ok_or_else(hidden)?,
        };
        let (mut tx, authority) =
            authorized_tx(&self.persistence, actor, target.channel_id).await?;
        let settings = lock_settings(&mut tx, actor.company.as_uuid()).await?;
        let allowed = settings.enabled
            && settings.remote_enabled
            && settings.revision == armed.settings_revision
            && settings.provider_account_id == Some(armed.account.id.as_uuid())
            && owns_dispatch(&mut tx, reservation(claim, armed)).await?
            && authorize_target(&mut tx, actor, authority, target.target()?)
                .await
                .is_ok()
            && super::calendar::dispatch_still_eligible_on(&mut tx, claim.meeting, request).await?;
        tx.commit().await?;
        Ok(allowed)
    }

    async fn defer_dispatch(&self, claim: DispatchClaim, expired: bool) -> AppResult<()> {
        let mut tx = self.persistence.pool.begin().await?;
        let Some(session) = load_session(&mut tx, claim.meeting).await? else {
            return Ok(());
        };
        if session.status != "scheduled" || session.generation != claim.generation {
            return Ok(());
        }
        let attempt: Option<i32> = sqlx::query_scalar(
            "SELECT attempts FROM meeting_jobs WHERE id=$1 AND state='leased' AND (lease_owner,lease_execution)=($2,$3)
                AND lease_expires_at>clock_timestamp() FOR UPDATE",
        ).bind(claim.lease.row.as_uuid()).bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid())
            .fetch_optional(&mut *tx).await?;
        let Some(attempt) = attempt else {
            return Ok(());
        };
        let calendar: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_calendar_occurrences WHERE (company_id,meeting_session_id)=($1,$2))")
            .bind(session.company_id).bind(session.id).fetch_one(&mut *tx).await?;
        if calendar && (expired || attempt >= 8) {
            super::calendar::park_dispatch_on(&mut tx, claim.meeting).await?;
            tx.commit().await?;
            return Ok(());
        } else if expired || attempt >= 8 {
            set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner))
                .await?;
            sqlx::query("UPDATE meeting_sessions SET status='failed',terminal_at=clock_timestamp(),
                capture_reserved_at=NULL,failure_reason='dispatch_not_permitted' WHERE (company_id,id)=($1,$2)")
                .bind(session.company_id).bind(session.id).execute(&mut *tx).await?;
            if !settle_dispatch(
                &mut tx,
                claim,
                "cancelled",
                Some("dispatch_not_permitted"),
                0,
            )
            .await?
            {
                return Ok(());
            }
            tx.commit().await?;
            return Ok(());
        }
        if settle_dispatch(
            &mut tx,
            claim,
            "pending",
            None,
            retry_delay(attempt, claim.lease.row.as_uuid(), 2),
        )
        .await?
        {
            tx.commit().await?;
        }
        Ok(())
    }

    async fn observe_dispatch(
        &self,
        claim: DispatchClaim,
        armed: &ArmedDispatch,
        outcome: DispatchOutcome,
    ) -> AppResult<()> {
        match outcome {
            DispatchOutcome::Handle(handle) => {
                self.persistence
                    .record_meeting_dispatch_handle(reservation(claim, armed), handle)
                    .await?;
                Ok(())
            }
            DispatchOutcome::Unsent => self.settle_absent(claim, armed, "dispatch_not_sent").await,
            DispatchOutcome::Rejected => {
                self.settle_absent(claim, armed, "dispatch_rejected").await
            }
            DispatchOutcome::Unknown => {
                let mut tx = self.persistence.pool.begin().await?;
                settle_dispatch(&mut tx, claim, "outcome_unknown", None, 0).await?;
                tx.commit().await?;
                Ok(())
            }
        }
    }
}

async fn has_reservation(tx: &mut PgConnection, meeting: ScopedMeeting) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT capture_reserved_at IS NOT NULL FROM meeting_sessions WHERE (company_id,id)=($1,$2)")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(tx).await?)
}

async fn settle_dispatch(
    tx: &mut PgConnection,
    claim: DispatchClaim,
    state: &str,
    reason: Option<&str>,
    delay: i64,
) -> AppResult<bool> {
    Ok(sqlx::query("UPDATE meeting_jobs SET state=$6,failure_code=$7,
        lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL,
        available_at=clock_timestamp()+($8::bigint*interval '1 second')
        WHERE (company_id,meeting_session_id,id)=($1,$2,$3) AND action='dispatch'
            AND (lease_owner,lease_execution)=($4,$5) AND state='leased' AND lease_expires_at>clock_timestamp()")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.lease.row.as_uuid())
        .bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid()).bind(state).bind(reason).bind(delay)
        .execute(tx).await?.rows_affected()==1)
}
