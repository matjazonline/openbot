//! PostgreSQL adapter for inbound webhook dual-secret lifecycle, endpoint lookup, durable
//! delivery inbox, and leased worker queue (plan/.archive/07-external-event-triggers 02A–02B).

use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use chrono::{DateTime, Utc};
use ring::rand::{SecureRandom, SystemRandom};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use uuid::Uuid;

use super::*;
use crate::adapters::persistence::credentials::{CredentialContext, WebhookSecretSlot};
use crate::application::transport::{ExecutionId, ExecutionLease, WorkerId};
use crate::application::workflow::trigger_admission::MAX_ADMISSION_DEFERRAL;
use crate::application::workflow::webhook_trigger::{
    AuthenticatedWebhookDelivery, ClaimedWebhookDelivery, MAX_UNSETTLED_WEBHOOK_DELIVERIES,
    MAX_WEBHOOK_DELIVERY_ATTEMPTS, ResolvedWebhookEndpoint, WEBHOOK_PRUNE_BATCH_LIMIT,
    WebhookDeliveryErrorClass, WebhookDeliveryIgnoreReason, WebhookDeliveryInbox,
    WebhookDeliveryQueue, WebhookDeliveryStoreOutcome, WebhookEndpointAddress, WebhookIngressStore,
    WebhookSecretManager,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::webhook_signing::WebhookSigningSecret;
use crate::domain::workflow::{
    CompanyId, TriggerRefusalReason, TriggerSlug, WebhookDeliveryId, WebhookTriggerId,
    WebhookVerifierKind,
};

pub(super) fn generate_webhook_secret() -> AppResult<SecretString> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| AppError::Internal("Failed to generate webhook signing secret".into()))?;
    Ok(SecretString::from(format!(
        "whsec_{}",
        STANDARD_NO_PAD.encode(bytes)
    )))
}

impl PostgresPersistence {
    /// Makes `choose(scheme)` the trigger's primary signing secret, sealed under its
    /// `(company, trigger, Primary)` context, while the trigger row is locked. When
    /// `grace_window` is not zero, the previous primary moves to the secondary slot until it
    /// expires; otherwise any secondary is cleared.
    async fn replace_primary_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
        grace_window: Duration,
        choose: impl FnOnce(WebhookVerifierKind) -> AppResult<SecretString> + Send,
    ) -> AppResult<SecretString> {
        let cipher = self.credential_cipher()?;
        let primary_ctx = CredentialContext::workflow_webhook_trigger_secret(
            company_id.as_uuid(),
            trigger_id.as_uuid(),
            WebhookSecretSlot::Primary,
        );
        let mut tx = self.pool.begin().await?;
        super::super::company::sandbox::require_live_credentials_on(&mut tx, company_id.as_uuid())
            .await?;
        let existing: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT verifier_kind, encrypted_primary_secret \
             FROM workflow_webhook_triggers \
             WHERE company_id = $1 AND id = $2 \
             FOR UPDATE",
        )
        .bind(company_id.as_uuid())
        .bind(trigger_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((verifier_kind, old_primary)) = existing else {
            tx.rollback().await?;
            return Err(AppError::NotFound("Webhook trigger not found".into()));
        };
        let verifier_kind = WebhookVerifierKind::from_str(&verifier_kind)
            .map_err(|_| AppError::Internal("Stored webhook verifier kind is invalid".into()))?;
        let new_plaintext = choose(verifier_kind)?;
        let new_primary_envelope = cipher.seal_envelope(&primary_ctx, &new_plaintext)?;

        if !grace_window.is_zero()
            && let Some(old_primary_envelope) = old_primary
        {
            let old_plaintext = cipher.open_envelope(&primary_ctx, &old_primary_envelope)?;
            let secondary_ctx = CredentialContext::workflow_webhook_trigger_secret(
                company_id.as_uuid(),
                trigger_id.as_uuid(),
                WebhookSecretSlot::Secondary,
            );
            let secondary_envelope = cipher.seal_envelope(&secondary_ctx, &old_plaintext)?;
            let grace_secs = grace_window.as_secs_f64();
            sqlx::query(
                "UPDATE workflow_webhook_triggers \
                 SET encrypted_primary_secret = $3, \
                     encrypted_secondary_secret = $4, \
                     secondary_expires_at = clock_timestamp() + make_interval(secs => $5), \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2",
            )
            .bind(company_id.as_uuid())
            .bind(trigger_id.as_uuid())
            .bind(&new_primary_envelope)
            .bind(&secondary_envelope)
            .bind(grace_secs)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "UPDATE workflow_webhook_triggers \
                 SET encrypted_primary_secret = $3, \
                     encrypted_secondary_secret = NULL, \
                     secondary_expires_at = NULL, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2",
            )
            .bind(company_id.as_uuid())
            .bind(trigger_id.as_uuid())
            .bind(&new_primary_envelope)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(new_plaintext)
    }
}

/// Keeps a trigger's retained deliveries at its `max_dedup_rows` (finding 03 #15). `$1` company,
/// `$2` trigger, `$3` batch limit.
///
/// The bound is kept with one walk of the history index to the first row past it, with no
/// ranking of every retained row, and at most `$3` deletes. Age-based retention is the periodic
/// `prune_expired_deliveries` sweep's job. Rows another transaction is deleting are skipped, not
/// waited for.
pub(super) const PRUNE_TO_DEDUP_BOUND_SQL: &str = "WITH boundary AS ( \
                         SELECT delivery.received_at, delivery.id \
                         FROM workflow_webhook_deliveries AS delivery \
                         WHERE delivery.company_id = $1 AND delivery.trigger_id = $2 \
                         ORDER BY delivery.received_at DESC, delivery.id DESC \
                         OFFSET (SELECT max_dedup_rows FROM workflow_webhook_triggers \
                                  WHERE company_id = $1 AND id = $2) \
                         LIMIT 1 \
                     ), \
                     victims AS ( \
                         SELECT delivery.id \
                         FROM workflow_webhook_deliveries AS delivery \
                         CROSS JOIN boundary \
                         WHERE delivery.company_id = $1 AND delivery.trigger_id = $2 \
                           AND delivery.status IN ('completed', 'ignored', 'dead_letter') \
                           AND (delivery.received_at, delivery.id) <= (boundary.received_at, boundary.id) \
                         ORDER BY delivery.received_at ASC, delivery.id ASC \
                         LIMIT $3 \
                         FOR UPDATE OF delivery SKIP LOCKED \
                     ) \
                     DELETE FROM workflow_webhook_deliveries AS delivery \
                     USING victims AS victim \
                     WHERE delivery.company_id = $1 AND delivery.id = victim.id";

/// Claims up to `$3` due deliveries for worker `$1` with a `$2`-second lease, each company's
/// oldest first (finding 03 #15).
///
/// The ranking is over a bounded candidate set: a loose index scan finds each company with queued
/// rows, a `LATERAL` takes that company's oldest due rows (four batches' worth, so a competing
/// claimer that skips another's locks still finds work), and only those are ranked. Locking is
/// unchanged.
pub(super) const CLAIM_PENDING_SQL: &str = "WITH RECURSIVE due_companies AS ( \
                 (SELECT queued.company_id \
                    FROM workflow_webhook_deliveries AS queued \
                   WHERE queued.status IN ('pending', 'retryable') \
                     AND company_is_production(queued.company_id) \
                   ORDER BY queued.company_id \
                   LIMIT 1) \
                 UNION ALL \
                 SELECT (SELECT queued.company_id \
                           FROM workflow_webhook_deliveries AS queued \
                          WHERE queued.status IN ('pending', 'retryable') \
                            AND company_is_production(queued.company_id) \
                            AND queued.company_id > due.company_id \
                          ORDER BY queued.company_id \
                          LIMIT 1) \
                   FROM due_companies AS due \
                  WHERE due.company_id IS NOT NULL \
             ), \
             ranked AS ( \
                 SELECT due.company_id, candidate.id, candidate.available_at, \
                        ROW_NUMBER() OVER (PARTITION BY due.company_id \
                                           ORDER BY candidate.available_at ASC, candidate.id ASC) AS company_rank \
                 FROM due_companies AS due \
                 CROSS JOIN LATERAL ( \
                     SELECT delivery.id, delivery.available_at \
                       FROM workflow_webhook_deliveries AS delivery \
                      WHERE delivery.company_id = due.company_id \
                        AND delivery.status IN ('pending', 'retryable') \
                        AND delivery.available_at <= clock_timestamp() \
                        AND delivery.attempt_count < delivery.max_attempts \
                      ORDER BY delivery.available_at ASC, delivery.id ASC \
                      LIMIT $3 * 4 \
                 ) AS candidate \
                 WHERE due.company_id IS NOT NULL \
             ), \
             locked AS ( \
                 SELECT delivery.company_id, delivery.id \
                 FROM workflow_webhook_deliveries AS delivery \
                 JOIN ranked AS ranked_row \
                   ON ranked_row.company_id = delivery.company_id \
                  AND ranked_row.id = delivery.id \
                 WHERE delivery.status IN ('pending', 'retryable') \
                   AND delivery.available_at <= clock_timestamp() \
                   AND delivery.attempt_count < delivery.max_attempts \
                 ORDER BY ranked_row.company_rank ASC, delivery.available_at ASC, delivery.id ASC \
                 FOR UPDATE OF delivery SKIP LOCKED \
                 LIMIT $3 \
             ), \
             claimed AS ( \
                 UPDATE workflow_webhook_deliveries AS delivery \
                    SET status = 'processing', \
                        attempt_count = delivery.attempt_count + 1, \
                        ignore_reason = NULL, \
                        last_error_class = NULL, \
                        last_error_detail = NULL, \
                        processed_at = NULL, \
                        execution_id = gen_random_uuid(), \
                        owner_worker_id = $1, \
                        locked_at = clock_timestamp(), \
                        lock_expires_at = clock_timestamp() + make_interval(secs => $2), \
                        updated_at = clock_timestamp() \
                   FROM locked AS locked_row \
                  WHERE delivery.company_id = locked_row.company_id \
                    AND delivery.id = locked_row.id \
                 RETURNING delivery.id, delivery.company_id, delivery.trigger_id, \
                           delivery.idempotency_key, delivery.correlation_id, \
                           delivery.raw_payload, delivery.received_at, delivery.attempt_count, \
                           delivery.max_attempts, delivery.execution_id, \
                           delivery.owner_worker_id, delivery.lock_expires_at \
             ) \
             SELECT claimed_row.id, claimed_row.company_id, claimed_row.trigger_id, \
                    trigger_row.slug AS trigger_slug, \
                    claimed_row.idempotency_key, claimed_row.correlation_id, \
                    claimed_row.raw_payload, claimed_row.received_at, \
                    claimed_row.attempt_count, claimed_row.max_attempts, \
                    trigger_row.filter_rules, trigger_row.input_mapping, \
                    claimed_row.execution_id, claimed_row.owner_worker_id, \
                    claimed_row.lock_expires_at \
             FROM claimed AS claimed_row \
             JOIN workflow_webhook_triggers AS trigger_row \
               ON trigger_row.company_id = claimed_row.company_id \
              AND trigger_row.id = claimed_row.trigger_id";

#[async_trait]
impl WebhookSecretManager for PostgresPersistence {
    async fn mint_or_rotate_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
        grace_window: Duration,
    ) -> AppResult<SecretString> {
        self.replace_primary_secret(company_id, trigger_id, grace_window, |kind| {
            if kind.provider_issues_secret() {
                return Err(AppError::BadRequest(
                    "The provider issues this trigger's signing secret; set it instead".into(),
                ));
            }
            generate_webhook_secret()
        })
        .await
    }

    async fn import_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
        secret: SecretString,
        grace_window: Duration,
    ) -> AppResult<()> {
        self.replace_primary_secret(company_id, trigger_id, grace_window, |kind| {
            WebhookSigningSecret::parse(kind, secret.expose_secret())
                .map(WebhookSigningSecret::into_secret)
                .map_err(|refusal| AppError::BadRequest(refusal.to_string()))
        })
        .await
        .map(|_| ())
    }

    async fn expire_secondary_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<()> {
        let updated = sqlx::query(
            "UPDATE workflow_webhook_triggers \
             SET encrypted_secondary_secret = NULL, \
                 secondary_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(company_id.as_uuid())
        .bind(trigger_id.as_uuid())
        .execute(&self.pool)
        .await?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::NotFound("Webhook trigger not found".into()));
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct ActiveEndpointRow {
    company_id: Uuid,
    id: Uuid,
    slug: String,
    verifier_kind: String,
    verifier_config: Value,
    idempotency_key_path: Option<String>,
    max_payload_bytes: i32,
    max_runs_per_minute: i32,
    retention_days: i32,
    max_dedup_rows: i32,
    encrypted_primary_secret: String,
    active_secondary_secret: Option<String>,
    filter_rules: Value,
    input_mapping: Value,
    max_context_bytes: Option<i32>,
}

#[async_trait]
impl WebhookIngressStore for PostgresPersistence {
    async fn resolve_active_endpoint(
        &self,
        address: WebhookEndpointAddress<'_>,
    ) -> AppResult<Option<ResolvedWebhookEndpoint>> {
        let row = sqlx::query_as::<_, ActiveEndpointRow>(
            "SELECT trigger_row.company_id, trigger_row.id, trigger_row.slug, \
                    trigger_row.verifier_kind, trigger_row.verifier_config, \
                    trigger_row.idempotency_key_path, trigger_row.max_payload_bytes, \
                    trigger_row.max_runs_per_minute, trigger_row.retention_days, \
                    trigger_row.max_dedup_rows, trigger_row.encrypted_primary_secret, \
                    CASE WHEN trigger_row.encrypted_secondary_secret IS NOT NULL \
                          AND trigger_row.secondary_expires_at > clock_timestamp() \
                         THEN trigger_row.encrypted_secondary_secret \
                         ELSE NULL \
                    END AS active_secondary_secret, \
                    trigger_row.filter_rules, trigger_row.input_mapping, \
                    version_row.max_context_bytes \
             FROM workflow_webhook_triggers AS trigger_row \
             JOIN companies AS company_row ON company_row.id = trigger_row.company_id \
             LEFT JOIN workflow_bindings AS binding_row \
               ON binding_row.company_id = trigger_row.company_id \
              AND binding_row.id = trigger_row.workflow_binding_id \
             LEFT JOIN workflow_binding_revisions AS revision_row \
               ON revision_row.company_id = binding_row.company_id \
              AND revision_row.binding_id = binding_row.id \
              AND revision_row.revision = binding_row.configuration_revision \
             LEFT JOIN workflow_versions AS version_row \
               ON version_row.company_id = revision_row.company_id \
              AND version_row.id = revision_row.version_id \
             WHERE company_row.slug = $1 \
               AND company_is_production(company_row.id) \
               AND trigger_row.endpoint_key = $2 \
               AND trigger_row.status = 'active' \
               AND trigger_row.encrypted_primary_secret IS NOT NULL",
        )
        .bind(address.company_slug)
        .bind(address.endpoint_key)
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };

        let cipher = self.credential_cipher()?;
        let primary_ctx = CredentialContext::workflow_webhook_trigger_secret(
            row.company_id,
            row.id,
            WebhookSecretSlot::Primary,
        );
        let primary_secret = cipher.open_envelope(&primary_ctx, &row.encrypted_primary_secret)?;
        let secondary_secret = match row.active_secondary_secret {
            Some(ref sec_envelope) => {
                let secondary_ctx = CredentialContext::workflow_webhook_trigger_secret(
                    row.company_id,
                    row.id,
                    WebhookSecretSlot::Secondary,
                );
                Some(cipher.open_envelope(&secondary_ctx, sec_envelope)?)
            }
            None => None,
        };

        let verifier_kind = WebhookVerifierKind::from_str(&row.verifier_kind).map_err(|_| {
            AppError::Internal("Invalid workflow_webhook_triggers.verifier_kind".into())
        })?;
        let slug = TriggerSlug::parse(&row.slug)
            .map_err(|_| AppError::Internal("Invalid workflow_webhook_triggers.slug".into()))?;
        let max_payload_bytes = usize::try_from(row.max_payload_bytes)
            .map_err(|_| AppError::Internal("Invalid max_payload_bytes".into()))?;
        let max_runs_per_minute = u32::try_from(row.max_runs_per_minute)
            .map_err(|_| AppError::Internal("Invalid max_runs_per_minute".into()))?;

        Ok(Some(ResolvedWebhookEndpoint {
            company_id: CompanyId::new(row.company_id),
            trigger_id: WebhookTriggerId::new(row.id),
            slug,
            verifier_kind,
            verifier_config: row.verifier_config,
            idempotency_key_path: row.idempotency_key_path,
            max_payload_bytes,
            max_runs_per_minute,
            retention_days: row.retention_days,
            max_dedup_rows: row.max_dedup_rows,
            primary_secret,
            secondary_secret,
            filter_rules: row.filter_rules,
            input_mapping: row.input_mapping,
            max_context_bytes: row
                .max_context_bytes
                .and_then(|limit| usize::try_from(limit).ok()),
        }))
    }
}

#[derive(sqlx::FromRow)]
struct DuplicateDeliveryRow {
    id: Uuid,
    content_hash: Vec<u8>,
}

#[async_trait]
impl WebhookDeliveryInbox for PostgresPersistence {
    async fn store_authenticated(
        &self,
        delivery: AuthenticatedWebhookDelivery,
    ) -> AppResult<WebhookDeliveryStoreOutcome> {
        let delivery_id = Uuid::new_v4();
        let safe_headers = serde_json::to_value(&delivery.safe_header_facts)
            .map_err(|_| AppError::Internal("Failed to serialize webhook header facts".into()))?;

        let mut tx = self.pool.begin().await?;
        for attempt in 0..2 {
            let inserted: Option<Uuid> = sqlx::query_scalar(
                "INSERT INTO workflow_webhook_deliveries \
                 (id, company_id, trigger_id, idempotency_key, correlation_id, raw_payload, \
                  content_type, content_hash, safe_header_facts, status, attempt_count, max_attempts, \
                  available_at, received_at, payload_preview) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'pending', 0, $10, clock_timestamp(), $11, $12) \
                 ON CONFLICT (company_id, trigger_id, idempotency_key) DO NOTHING \
                 RETURNING id",
            )
            .bind(delivery_id)
            .bind(delivery.company_id.as_uuid())
            .bind(delivery.trigger_id.as_uuid())
            .bind(delivery.idempotency_key.as_str())
            .bind(delivery.correlation_id.as_uuid())
            .bind(delivery.payload.as_bytes())
            .bind(delivery.content_type.as_ref().map(|ct| ct.as_str()))
            .bind(delivery.content_hash.as_bytes().as_slice())
            .bind(&safe_headers)
            .bind(MAX_WEBHOOK_DELIVERY_ATTEMPTS)
            .bind(delivery.received_at)
            .bind(&delivery.payload_preview)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some(inserted_id) = inserted {
                // Finding 03 #7: a new delivery the bound workflow cannot take as input is not
                // stored; a duplicate of a stored one never reaches this branch.
                if delivery.over_input_limit {
                    tx.rollback().await?;
                    return Ok(WebhookDeliveryStoreOutcome::InputTooLarge);
                }
                // Finding 03 #3 (FC-P03-F1): a trigger's unsettled backlog is bounded, so a
                // sender that stays over its rate is answered 429 instead of growing it. The
                // count includes this delivery and stops at the bound.
                let unsettled: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM ( \
                         SELECT 1 FROM workflow_webhook_deliveries \
                          WHERE company_id = $1 AND trigger_id = $2 \
                            AND status IN ('pending', 'retryable', 'processing') \
                          LIMIT $3 \
                     ) AS unsettled",
                )
                .bind(delivery.company_id.as_uuid())
                .bind(delivery.trigger_id.as_uuid())
                .bind(MAX_UNSETTLED_WEBHOOK_DELIVERIES + 1)
                .fetch_one(&mut *tx)
                .await?;
                if unsettled > MAX_UNSETTLED_WEBHOOK_DELIVERIES {
                    tx.rollback().await?;
                    return Ok(WebhookDeliveryStoreOutcome::BacklogFull);
                }
                // Finding 03 #15: bounded pruning to the trigger's `max_dedup_rows`.
                sqlx::query(PRUNE_TO_DEDUP_BOUND_SQL)
                    .bind(delivery.company_id.as_uuid())
                    .bind(delivery.trigger_id.as_uuid())
                    .bind(WEBHOOK_PRUNE_BATCH_LIMIT)
                    .execute(&mut *tx)
                    .await?;

                tx.commit().await?;
                return Ok(WebhookDeliveryStoreOutcome::Stored(WebhookDeliveryId::new(
                    inserted_id,
                )));
            }

            if let Some(existing) = sqlx::query_as::<_, DuplicateDeliveryRow>(
                "SELECT id, content_hash \
                 FROM workflow_webhook_deliveries \
                 WHERE company_id = $1 AND trigger_id = $2 AND idempotency_key = $3",
            )
            .bind(delivery.company_id.as_uuid())
            .bind(delivery.trigger_id.as_uuid())
            .bind(delivery.idempotency_key.as_str())
            .fetch_optional(&mut *tx)
            .await?
            {
                tx.commit().await?;
                return Ok(WebhookDeliveryStoreOutcome::Duplicate {
                    existing_id: WebhookDeliveryId::new(existing.id),
                    content_hash_matched: existing.content_hash.as_slice()
                        == delivery.content_hash.as_bytes().as_slice(),
                });
            }
            if attempt == 1 {
                break;
            }
        }
        tx.rollback().await?;
        Err(AppError::Database(
            "Concurrent pruning raced with webhook delivery deduplication".into(),
        ))
    }
}

#[derive(sqlx::FromRow)]
struct ClaimedDeliveryRow {
    id: Uuid,
    company_id: Uuid,
    trigger_id: Uuid,
    trigger_slug: String,
    idempotency_key: String,
    correlation_id: Uuid,
    raw_payload: Vec<u8>,
    received_at: DateTime<Utc>,
    attempt_count: i32,
    max_attempts: i32,
    filter_rules: Value,
    input_mapping: Value,
    execution_id: Uuid,
    owner_worker_id: Uuid,
    lock_expires_at: DateTime<Utc>,
}

#[async_trait]
impl WebhookDeliveryQueue for PostgresPersistence {
    async fn reap_expired_leases(&self, batch_limit: i64) -> AppResult<u64> {
        let limit = batch_limit.clamp(1, 256);
        let result = sqlx::query(
            "WITH expired AS ( \
                 SELECT company_id, id \
                 FROM workflow_webhook_deliveries \
                 WHERE status = 'processing' \
                   AND (execution_id IS NULL OR owner_worker_id IS NULL OR locked_at IS NULL \
                        OR lock_expires_at IS NULL OR lock_expires_at <= locked_at \
                        OR lock_expires_at <= clock_timestamp()) \
                 ORDER BY lock_expires_at ASC NULLS FIRST, id ASC \
                 FOR UPDATE SKIP LOCKED \
                 LIMIT $1 \
             ) \
             UPDATE workflow_webhook_deliveries AS delivery \
                SET status = CASE WHEN delivery.attempt_count >= delivery.max_attempts \
                                  THEN 'dead_letter' ELSE 'retryable' END, \
                    available_at = CASE WHEN delivery.attempt_count >= delivery.max_attempts \
                                        THEN delivery.available_at \
                                        ELSE clock_timestamp() + make_interval( \
                                            secs => LEAST(300, 5 * POWER(2, LEAST(GREATEST(delivery.attempt_count - 1, 0), 10))) \
                                        ) END, \
                    last_error_class = 'lease_expired', \
                    last_error_detail = 'The webhook delivery lease expired before completion', \
                    processed_at = CASE WHEN delivery.attempt_count >= delivery.max_attempts \
                                        THEN clock_timestamp() ELSE NULL END, \
                    execution_id = NULL, \
                    owner_worker_id = NULL, \
                    locked_at = NULL, \
                    lock_expires_at = NULL, \
                    updated_at = clock_timestamp() \
               FROM expired AS expired_row \
              WHERE delivery.company_id = expired_row.company_id \
                AND delivery.id = expired_row.id",
        )
        .bind(limit)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    async fn claim_pending(
        &self,
        worker_id: WorkerId,
        lease_duration: Duration,
        batch_limit: i64,
    ) -> AppResult<Vec<ClaimedWebhookDelivery>> {
        let limit = batch_limit.clamp(1, 64);
        let lease_secs = lease_duration.as_secs_f64().max(1.0);
        let rows = sqlx::query_as::<_, ClaimedDeliveryRow>(CLAIM_PENDING_SQL)
            .bind(worker_id.as_uuid())
            .bind(lease_secs)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;

        rows.into_iter()
            .map(|row| {
                let trigger_slug = TriggerSlug::parse(&row.trigger_slug).map_err(|_| {
                    AppError::Internal("Invalid workflow_webhook_triggers.slug".into())
                })?;
                let delivery_id = WebhookDeliveryId::new(row.id);
                Ok(ClaimedWebhookDelivery {
                    delivery_id,
                    company_id: CompanyId::new(row.company_id),
                    trigger_id: WebhookTriggerId::new(row.trigger_id),
                    trigger_slug,
                    idempotency_key: row.idempotency_key,
                    correlation_id: CorrelationId::from(row.correlation_id),
                    raw_payload: row.raw_payload,
                    received_at: row.received_at,
                    attempt_count: row.attempt_count,
                    max_attempts: row.max_attempts,
                    filter_rules: row.filter_rules,
                    input_mapping: row.input_mapping,
                    lease: ExecutionLease {
                        row: delivery_id,
                        execution: ExecutionId::new(row.execution_id),
                        owner: WorkerId::new(row.owner_worker_id),
                        expires_at: row.lock_expires_at,
                    },
                })
            })
            .collect()
    }

    async fn mark_ignored(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        ignore_reason: WebhookDeliveryIgnoreReason,
    ) -> AppResult<bool> {
        let updated = sqlx::query(
            "UPDATE workflow_webhook_deliveries \
             SET status = 'ignored', \
                 ignore_reason = $5, \
                 processed_at = clock_timestamp(), \
                 last_error_class = NULL, \
                 last_error_detail = NULL, \
                 execution_id = NULL, \
                 owner_worker_id = NULL, \
                 locked_at = NULL, \
                 lock_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 \
               AND status = 'processing' \
               AND execution_id = $3 AND owner_worker_id = $4 \
               AND lock_expires_at > clock_timestamp()",
        )
        .bind(company_id.as_uuid())
        .bind(delivery_id.as_uuid())
        .bind(lease.execution.as_uuid())
        .bind(lease.owner.as_uuid())
        .bind(ignore_reason.as_str())
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(updated == 1)
    }

    async fn mark_retryable_or_dead_letter(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        error_class: WebhookDeliveryErrorClass,
        error_detail: &str,
        retry_after: Duration,
    ) -> AppResult<bool> {
        let retry_secs = retry_after.as_secs_f64().max(1.0);
        let updated = sqlx::query(
            "UPDATE workflow_webhook_deliveries \
             SET status = CASE WHEN attempt_count >= max_attempts \
                               THEN 'dead_letter' ELSE 'retryable' END, \
                 available_at = CASE WHEN attempt_count >= max_attempts \
                                     THEN available_at \
                                     ELSE clock_timestamp() + make_interval(secs => $7) END, \
                 processed_at = CASE WHEN attempt_count >= max_attempts \
                                     THEN clock_timestamp() ELSE NULL END, \
                 ignore_reason = NULL, \
                 last_error_class = $5, \
                 last_error_detail = $6, \
                 execution_id = NULL, \
                 owner_worker_id = NULL, \
                 locked_at = NULL, \
                 lock_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 \
               AND status = 'processing' \
               AND execution_id = $3 AND owner_worker_id = $4 \
               AND lock_expires_at > clock_timestamp()",
        )
        .bind(company_id.as_uuid())
        .bind(delivery_id.as_uuid())
        .bind(lease.execution.as_uuid())
        .bind(lease.owner.as_uuid())
        .bind(error_class.as_str())
        .bind(error_detail)
        .bind(retry_secs)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(updated == 1)
    }

    async fn mark_dead_letter(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        error_class: WebhookDeliveryErrorClass,
        error_detail: &str,
    ) -> AppResult<bool> {
        let updated = sqlx::query(
            "UPDATE workflow_webhook_deliveries \
             SET status = 'dead_letter', \
                 processed_at = clock_timestamp(), \
                 ignore_reason = NULL, \
                 last_error_class = $5, \
                 last_error_detail = $6, \
                 execution_id = NULL, \
                 owner_worker_id = NULL, \
                 locked_at = NULL, \
                 lock_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 \
               AND status = 'processing' \
               AND execution_id = $3 AND owner_worker_id = $4 \
               AND lock_expires_at > clock_timestamp()",
        )
        .bind(company_id.as_uuid())
        .bind(delivery_id.as_uuid())
        .bind(lease.execution.as_uuid())
        .bind(lease.owner.as_uuid())
        .bind(error_class.as_str())
        .bind(error_detail)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(updated == 1)
    }

    async fn defer(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        reason: TriggerRefusalReason,
    ) -> AppResult<bool> {
        // One fenced statement decides on the database clock whether the deferral has expired,
        // so no read-then-write races the reaper or another worker.
        let updated = sqlx::query(&format!(
            "WITH target AS ( \
                 SELECT id, \
                        received_at <= clock_timestamp() - make_interval(secs => $5) AS expired, \
                        {} AS wait \
                 FROM workflow_webhook_deliveries \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'processing' \
                   AND execution_id = $3 AND owner_worker_id = $4 \
                   AND lock_expires_at > clock_timestamp() \
                 FOR UPDATE \
             ) \
             UPDATE workflow_webhook_deliveries AS delivery \
             SET status = CASE WHEN target.expired THEN 'dead_letter' ELSE 'retryable' END, \
                 attempt_count = CASE WHEN target.expired THEN delivery.attempt_count \
                                      ELSE delivery.attempt_count - 1 END, \
                 available_at = CASE WHEN target.expired THEN delivery.available_at \
                                     ELSE clock_timestamp() + target.wait END, \
                 processed_at = CASE WHEN target.expired THEN clock_timestamp() ELSE NULL END, \
                 ignore_reason = NULL, \
                 last_error_class = CASE WHEN target.expired THEN $6 ELSE $7 END, \
                 last_error_detail = $8, \
                 execution_id = NULL, \
                 owner_worker_id = NULL, \
                 locked_at = NULL, \
                 lock_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             FROM target \
             WHERE delivery.company_id = $1 AND delivery.id = target.id",
            work_limits::deferral_wait("received_at")
        ))
        .bind(company_id.as_uuid())
        .bind(delivery_id.as_uuid())
        .bind(lease.execution.as_uuid())
        .bind(lease.owner.as_uuid())
        .bind(MAX_ADMISSION_DEFERRAL.as_secs_f64())
        .bind(WebhookDeliveryErrorClass::DeferralExpired.as_str())
        .bind(WebhookDeliveryErrorClass::Deferred.as_str())
        .bind(format!("Admission deferred: {}", reason.code()))
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(updated == 1)
    }

    async fn prune_expired_deliveries(&self, batch_limit: i64) -> AppResult<u64> {
        let limit = batch_limit.clamp(1, 512);
        let result = sqlx::query(
            "WITH victims AS ( \
                 SELECT delivery.company_id, delivery.id \
                 FROM workflow_webhook_deliveries AS delivery \
                 JOIN workflow_webhook_triggers AS trigger_row \
                   ON trigger_row.company_id = delivery.company_id \
                  AND trigger_row.id = delivery.trigger_id \
                 WHERE delivery.status IN ('completed', 'ignored', 'dead_letter') \
                   AND delivery.received_at < clock_timestamp() - make_interval(days => trigger_row.retention_days) \
                 ORDER BY delivery.received_at ASC, delivery.id ASC \
                 FOR UPDATE OF delivery SKIP LOCKED \
                 LIMIT $1 \
             ) \
             DELETE FROM workflow_webhook_deliveries AS delivery \
             USING victims AS victim \
             WHERE delivery.company_id = victim.company_id AND delivery.id = victim.id",
        )
        .bind(limit)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }
}
