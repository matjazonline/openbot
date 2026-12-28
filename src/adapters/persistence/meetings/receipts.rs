use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        meetings::{
            ports::{
                ProviderEventKind, ProviderObservation, ProviderSessionHandle, WebhookAccount,
            },
            webhook::{
                ClaimedProviderJob, ClaimedReceipt, MeetingWebhookStore, ProviderJobReport,
                ProviderWork, Receipt, ReceiptAcceptance, WorkflowPolicyVerdict,
            },
        },
        transport::lease::WorkerId,
    },
    domain::workflow::CompanyId,
    entities::{
        meeting::{MeetingProviderAccountId, MeetingReceiptId, MeetingRequestId},
        value_objects::CompanySlug,
    },
};

use super::{
    super::PostgresPersistence,
    leases::{LeaseColumns, retry_delay},
    transitions::{SESSION_PROJECTION, SessionRow, apply_observation, lock_active_remote_epoch},
};

#[derive(sqlx::FromRow)]
struct ReceiptClaimRow {
    #[sqlx(flatten)]
    lease: LeaseColumns,
    provider_account_id: Uuid,
    provider_session_id: Uuid,
    provider_request_id: Option<Uuid>,
    event_at: DateTime<Utc>,
    capture_ended: bool,
    kind: String,
}

#[derive(sqlx::FromRow)]
struct LockedReceipt {
    expired: bool,
    attempts: i32,
}

const MAX_RECEIPT_ATTEMPTS: i32 = 16;

#[async_trait::async_trait]
impl MeetingWebhookStore for PostgresPersistence {
    async fn webhook_account(&self, slug: &CompanySlug) -> AppResult<Option<WebhookAccount>> {
        self.meeting_webhook_account(slug).await
    }

    async fn record_receipt(&self, receipt: Receipt) -> AppResult<ReceiptAcceptance> {
        insert_receipt(self, receipt).await
    }

    async fn claim_receipt(&self, owner: WorkerId) -> AppResult<Option<ClaimedReceipt>> {
        claim_receipt(self, owner).await
    }

    async fn apply_receipt(
        &self,
        receipt: &ClaimedReceipt,
        may_retrieve: WorkflowPolicyVerdict,
    ) -> AppResult<()> {
        apply_receipt(self, receipt, may_retrieve).await
    }

    async fn defer_failed_receipt(&self, claim: &ClaimedReceipt) -> AppResult<()> {
        sqlx::query(
            "UPDATE meeting_webhook_receipts
             SET state=CASE WHEN attempts >= $5 OR expires_at<=clock_timestamp() THEN 'failed' ELSE 'pending' END,
                 lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL,
                 available_at=least(expires_at,clock_timestamp()+interval '15 seconds')
             WHERE (company_id,id,lease_owner,lease_execution)=($1,$2,$3,$4)
                 AND state='leased' AND lease_expires_at>clock_timestamp()",
        )
        .bind(claim.company.as_uuid())
        .bind(claim.lease.row.as_uuid())
        .bind(claim.lease.owner.as_uuid())
        .bind(claim.lease.execution.as_uuid())
        .bind(MAX_RECEIPT_ATTEMPTS)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn claim_provider_job(&self, owner: WorkerId) -> AppResult<Option<ClaimedProviderJob>> {
        super::jobs::claim(self, owner).await
    }

    async fn provider_work(&self, claim: &ClaimedProviderJob) -> AppResult<Option<ProviderWork>> {
        super::jobs::work(self, claim).await
    }

    async fn provider_job_live(&self, claim: &ClaimedProviderJob) -> AppResult<bool> {
        super::jobs::live(self, claim).await
    }

    async fn finish_provider_job(
        &self,
        claim: &ClaimedProviderJob,
        report: ProviderJobReport,
    ) -> AppResult<()> {
        super::jobs::finish(self, claim, report).await
    }
}

async fn insert_receipt(
    persistence: &PostgresPersistence,
    receipt: Receipt,
) -> AppResult<ReceiptAcceptance> {
    let mut tx = persistence.pool.begin().await?;
    if !super::leases::lock_company_custody(&mut tx, receipt.company).await? {
        return Ok(ReceiptAcceptance::UnknownAccount);
    }
    let observation = receipt.observation;
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO meeting_webhook_receipts
             (company_id,provider_account_id,event_id,payload_sha256,provider_session_id,
              provider_request_id,event_at,capture_ended,kind,expires_at)
         SELECT settings.company_id,settings.provider_account_id,$3,$4,$5,$6,$7,$8,$9,
            clock_timestamp() + interval '20 minutes'
         FROM company_meeting_settings AS settings WHERE (settings.company_id,settings.provider_account_id)=($1,$2)
         FOR KEY SHARE OF settings
         ON CONFLICT (company_id,provider_account_id,event_id) DO NOTHING RETURNING id",
    ).bind(receipt.company.as_uuid()).bind(receipt.account.as_uuid()).bind(&receipt.event_id)
        .bind(receipt.payload_sha256.as_slice()).bind(observation.handle.as_uuid())
        .bind(observation.request.map(MeetingRequestId::as_uuid)).bind(observation.event_at)
        .bind(observation.capture_ended).bind(observation.kind.as_str()).fetch_optional(&mut *tx).await?;
    let outcome = if inserted.is_some() {
        ReceiptAcceptance::Inserted
    } else {
        resolve_conflict(&mut tx, &receipt).await?
    };
    tx.commit().await?;
    Ok(outcome)
}

async fn resolve_conflict(
    tx: &mut PgConnection,
    receipt: &Receipt,
) -> AppResult<ReceiptAcceptance> {
    #[derive(sqlx::FromRow)]
    struct Identity {
        id: Uuid,
        payload_sha256: Vec<u8>,
    }
    let existing: Option<Identity> = sqlx::query_as(
        "SELECT id,payload_sha256 FROM meeting_webhook_receipts
         WHERE (company_id,provider_account_id,event_id)=($1,$2,$3)",
    )
    .bind(receipt.company.as_uuid())
    .bind(receipt.account.as_uuid())
    .bind(&receipt.event_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(existing) = existing else {
        return Ok(ReceiptAcceptance::UnknownAccount);
    };
    if existing.payload_sha256 == receipt.payload_sha256 {
        return Ok(ReceiptAcceptance::Replay);
    }
    sqlx::query("INSERT INTO meeting_webhook_conflicts(receipt_id,conflicting_sha256) VALUES ($1,$2) ON CONFLICT DO NOTHING")
        .bind(existing.id).bind(receipt.payload_sha256.as_slice()).execute(tx).await?;
    Ok(ReceiptAcceptance::ConflictingDigest)
}

async fn claim_receipt(
    persistence: &PostgresPersistence,
    owner: WorkerId,
) -> AppResult<Option<ClaimedReceipt>> {
    let row: Option<ReceiptClaimRow> = sqlx::query_as(
        "WITH candidate AS (
            SELECT receipt.id FROM meeting_webhook_receipts AS receipt
            WHERE (receipt.state='pending' AND receipt.available_at <= clock_timestamp())
               OR (receipt.state='leased' AND receipt.lease_expires_at <= clock_timestamp())
            ORDER BY CASE receipt.state WHEN 'leased' THEN receipt.lease_expires_at ELSE receipt.available_at END,receipt.id
            LIMIT 1 FOR UPDATE SKIP LOCKED
         )
         UPDATE meeting_webhook_receipts AS receipt SET state='leased', attempts=receipt.attempts+1,
            lease_owner=$1, lease_execution=gen_random_uuid(), lease_expires_at=clock_timestamp()+interval '60 seconds'
         FROM candidate WHERE receipt.id=candidate.id
         RETURNING receipt.id,receipt.company_id,receipt.lease_owner,receipt.lease_execution,receipt.lease_expires_at,
            receipt.provider_account_id,receipt.provider_session_id,receipt.provider_request_id,
            receipt.event_at,receipt.capture_ended,receipt.kind",
    ).bind(owner.as_uuid()).fetch_optional(&persistence.pool).await?;
    row.map(|row| {
        Ok(ClaimedReceipt {
            lease: row.lease.lease(MeetingReceiptId::new),
            company: CompanyId::new(row.lease.company_id),
            account: MeetingProviderAccountId::new(row.provider_account_id),
            observation: ProviderObservation {
                handle: ProviderSessionHandle::new(row.provider_session_id),
                request: row.provider_request_id.map(MeetingRequestId::new),
                kind: ProviderEventKind::from_code(&row.kind)
                    .ok_or_else(|| AppError::Internal("Invalid meeting receipt kind".into()))?,
                event_at: row.event_at,
                capture_ended: row.capture_ended,
            },
        })
    })
    .transpose()
}

async fn apply_receipt(
    persistence: &PostgresPersistence,
    claim: &ClaimedReceipt,
    policy: WorkflowPolicyVerdict,
) -> AppResult<()> {
    let mut tx = persistence.pool.begin().await?;
    let active_epoch = lock_active_remote_epoch(&mut tx, claim.company).await?;
    let owned: Option<LockedReceipt> = sqlx::query_as(
        "SELECT expires_at<=clock_timestamp() AS expired,attempts FROM meeting_webhook_receipts
            WHERE (company_id,id,lease_owner,lease_execution)=($1,$2,$3,$4)
                AND state='leased' AND lease_expires_at>clock_timestamp() FOR UPDATE",
    )
    .bind(claim.company.as_uuid())
    .bind(claim.lease.row.as_uuid())
    .bind(claim.lease.owner.as_uuid())
    .bind(claim.lease.execution.as_uuid())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(owned) = owned else {
        return Ok(());
    };
    super::transitions::set_meeting_audit_actor_on(
        &mut tx,
        super::transitions::MeetingAuditActor::Worker(claim.lease.owner),
    )
    .await?;
    let disposition = if owned.attempts > MAX_RECEIPT_ATTEMPTS {
        "failed"
    } else {
        let disposition =
            set_receipt_disposition(&mut tx, claim, &owned, policy, active_epoch).await?;
        if disposition == "pending" && owned.attempts == MAX_RECEIPT_ATTEMPTS {
            "failed"
        } else {
            disposition
        }
    };
    let changed = sqlx::query(
        "UPDATE meeting_webhook_receipts SET state=$5,lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL,
            available_at=least(expires_at,clock_timestamp()+($6::bigint*interval '1 second'))
         WHERE (company_id,id,lease_owner,lease_execution)=($1,$2,$3,$4) AND lease_expires_at>clock_timestamp()",
    ).bind(claim.company.as_uuid()).bind(claim.lease.row.as_uuid()).bind(claim.lease.owner.as_uuid())
        .bind(claim.lease.execution.as_uuid()).bind(disposition)
        .bind(retry_delay(owned.attempts, claim.lease.row.as_uuid(), 2)).execute(&mut *tx).await?.rows_affected();
    if changed == 1 {
        tx.commit().await?;
    }
    Ok(())
}

async fn set_receipt_disposition(
    tx: &mut PgConnection,
    claim: &ClaimedReceipt,
    owned: &LockedReceipt,
    policy: WorkflowPolicyVerdict,
    active_epoch: Option<i64>,
) -> AppResult<&'static str> {
    let observation = claim.observation;
    let session: Option<SessionRow> = sqlx::query_as(&format!(
        "SELECT {SESSION_PROJECTION} FROM meeting_sessions
         WHERE (company_id,provider_account_id,provider_session_id)=($1,$2,$3) FOR UPDATE",
    ))
    .bind(claim.company.as_uuid())
    .bind(claim.account.as_uuid())
    .bind(observation.handle.as_uuid())
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(mut session) = session {
        if observation.request.is_some()
            && observation.request.map(MeetingRequestId::as_uuid) != session.provider_request_id
        {
            return Ok("quarantined");
        }
        let disabled = session.disabled_capture(active_epoch);
        if policy == WorkflowPolicyVerdict::Unavailable
            && !disabled
            && !session.closing()?
            && !owned.expired
        {
            return Ok("pending");
        }
        apply_observation(tx, &mut session, observation, policy, active_epoch).await?;
        return Ok(
            if policy == WorkflowPolicyVerdict::Unavailable && !disabled {
                "failed"
            } else {
                "applied"
            },
        );
    }
    let foreign_or_different: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM meeting_sessions AS session
            WHERE session.provider_session_id=$3
               OR (session.provider_request_id=$4 AND ((session.company_id,session.provider_account_id)<>($1,$2)
                   OR session.provider_session_id IS NOT NULL)))",
    ).bind(claim.company.as_uuid()).bind(claim.account.as_uuid()).bind(observation.handle.as_uuid())
        .bind(observation.request.map(MeetingRequestId::as_uuid)).fetch_one(tx).await?;
    Ok(if foreign_or_different {
        "quarantined"
    } else if owned.expired {
        "ignored"
    } else {
        "pending"
    })
}
