//! Honest reconciliation of non-workflow `outcome_unknown` chat delivery parts (WM-P01-D1 §D1.4).
//!
//! Workflow-owned deliveries (`public.workflow_delivery_origin(company_id, id) IS NOT NULL`) are
//! strictly excluded and must settle via `workflow_action_evidence` (`evidence.rs`).

use std::str::FromStr;

use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    entities::transport::{
        ChannelBindingId, DeliveryId, DeliveryPartId, DeliveryPartStatus, DeliveryStatus,
        ExternalMessageKey, FailureClass, aggregate_parent_status, cancelled_parent_status,
    },
    transport::chat_kit::{
        ChatDeliveryReconciler, ChatReconcileOutcome, ChatReconcileQueue, ChatReconcileSettlement,
        ClaimedUnknownPart, DeliveryStatusReceiptStore, MAX_RECONCILE_PROBES,
        ProviderDeliveryStatus, ProviderStatusReceipt, ReconcileAuthority, StatusReceiptOutcome,
    },
};

#[derive(sqlx::FromRow)]
struct LockedDelivery {
    status: String,
    attempt_count: i32,
    max_attempts: i32,
    cancellation_requested_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(sqlx::FromRow)]
struct LockedPart {
    id: Uuid,
    part_index: i32,
    status: String,
    reconcile_attempts: i32,
    reconcile_lease_owner: Option<Uuid>,
    /// The lease is held and has not lapsed.
    lease_live: bool,
}

#[async_trait]
impl ChatDeliveryReconciler for PostgresPersistence {
    async fn settle_unknown_part(
        &self,
        company_id: Uuid,
        delivery_id: DeliveryId,
        part_id: DeliveryPartId,
        outcome: ChatReconcileOutcome,
        authority: ReconcileAuthority,
    ) -> AppResult<ChatReconcileSettlement> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;

        // Parent before part `FOR UPDATE`, matching `begin_part`, `complete_part`, and `evidence.rs`.
        let Some(parent) = sqlx::query_as::<_, LockedDelivery>(
            r#"SELECT status, attempt_count, max_attempts, cancellation_requested_at
                 FROM message_deliveries
                WHERE company_id = $1 AND id = $2
                  FOR UPDATE"#,
        )
        .bind(company_id)
        .bind(delivery_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::from)?
        else {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(ChatReconcileSettlement::NotOutcomeUnknown);
        };

        let origin: Option<String> =
            sqlx::query_scalar("SELECT public.workflow_delivery_origin($1, $2)")
                .bind(company_id)
                .bind(delivery_id.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(AppError::from)?;
        if origin.is_some() {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(ChatReconcileSettlement::WorkflowOwnedRequiresEvidence);
        }

        if parent.status != DeliveryStatus::OutcomeUnknown.as_str() {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(ChatReconcileSettlement::NotOutcomeUnknown);
        }

        let parts: Vec<LockedPart> = sqlx::query_as(
            r#"SELECT id, part_index, status, reconcile_attempts, reconcile_lease_owner,
                      COALESCE(reconcile_lease_until > clock_timestamp(), false) AS lease_live
                 FROM message_delivery_parts
                WHERE company_id = $1 AND delivery_id = $2
                ORDER BY part_index ASC
                  FOR UPDATE"#,
        )
        .bind(company_id)
        .bind(delivery_id.as_uuid())
        .fetch_all(&mut *tx)
        .await
        .map_err(AppError::from)?;

        let Some(target_part) = parts.iter().find(|p| p.id == part_id.as_uuid()) else {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(ChatReconcileSettlement::NotOutcomeUnknown);
        };
        if target_part.status != DeliveryPartStatus::OutcomeUnknown.as_str() {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(ChatReconcileSettlement::NotOutcomeUnknown);
        }
        // A probe settles only under the sweeper's own live lease; a provider's statement (a signed
        // receipt) settles regardless, because it is the provider saying what it did (01 #6).
        if let ReconcileAuthority::Sweep { owner } = authority
            && !(target_part.lease_live && target_part.reconcile_lease_owner == Some(owner))
        {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(ChatReconcileSettlement::LeaseLost);
        }

        let cancelled = parent.cancellation_requested_at.is_some();

        let (new_part_status, part_class, part_detail, settlement) = match outcome {
            ChatReconcileOutcome::ConfirmedDelivered { provider_key } => {
                let stored_key: Option<String> = sqlx::query_scalar(
                    r#"UPDATE message_delivery_parts
                          SET status = 'delivered',
                              provider_message_key = COALESCE($3, provider_message_key),
                              delivered_at = CURRENT_TIMESTAMP,
                              last_error_class = NULL,
                              last_error_detail = NULL,
                              updated_at = CURRENT_TIMESTAMP
                        WHERE company_id = $1 AND id = $2
                    RETURNING provider_message_key"#,
                )
                .bind(company_id)
                .bind(part_id.as_uuid())
                .bind(provider_key.as_ref().map(|k| k.as_str()))
                .fetch_one(&mut *tx)
                .await
                .map_err(AppError::from)?;

                let effective_key = match provider_key {
                    Some(key) => Some(key),
                    None => stored_key
                        .map(ExternalMessageKey::parse)
                        .transpose()
                        .map_err(|error| {
                            AppError::Internal(format!(
                                "Invalid stored provider_message_key: {error}"
                            ))
                        })?,
                };
                if let Some(key) = effective_key.as_ref() {
                    super::queue::map_delivered_key_on(&mut tx, delivery_id.as_uuid(), key).await?;
                    if target_part.part_index == 0 {
                        super::queue::record_prompt_delivery_on(
                            &mut tx,
                            delivery_id.as_uuid(),
                            key,
                        )
                        .await?;
                    }
                }

                (
                    DeliveryPartStatus::Delivered,
                    None,
                    None,
                    ChatReconcileSettlement::Delivered,
                )
            }
            ChatReconcileOutcome::ConfirmedNotApplied => {
                if cancelled {
                    (
                        DeliveryPartStatus::Dead,
                        Some(FailureClass::Superseded),
                        Some("Verified not applied while delivery was cancelled"),
                        ChatReconcileSettlement::DeadLettered {
                            class: FailureClass::Superseded,
                        },
                    )
                } else if parent.attempt_count >= parent.max_attempts {
                    (
                        DeliveryPartStatus::Dead,
                        Some(FailureClass::NotAppliedExhausted),
                        Some("Verified not applied; no delivery attempt remains"),
                        ChatReconcileSettlement::DeadLettered {
                            class: FailureClass::NotAppliedExhausted,
                        },
                    )
                } else {
                    (
                        DeliveryPartStatus::Retryable,
                        Some(FailureClass::ReconciledNotApplied),
                        Some("Verified not applied; safe to retry"),
                        ChatReconcileSettlement::RequeuedNotApplied,
                    )
                }
            }
            ChatReconcileOutcome::Unresolvable => {
                sqlx::query(
                    r#"UPDATE message_delivery_parts
                          SET status = 'dead',
                              last_error_class = 'timeout',
                              last_error_detail = 'No delivery receipt arrived in the provider''s window; manual inspection required',
                              updated_at = CURRENT_TIMESTAMP
                        WHERE company_id = $1 AND id = $2"#,
                )
                .bind(company_id)
                .bind(part_id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(AppError::from)?;
                (
                    DeliveryPartStatus::Dead,
                    Some(FailureClass::Timeout),
                    Some(
                        "No delivery receipt arrived in the provider's window; manual inspection required",
                    ),
                    ChatReconcileSettlement::DeadLettered {
                        class: FailureClass::Timeout,
                    },
                )
            }
            ChatReconcileOutcome::StillUnknown => {
                let next_probes = target_part.reconcile_attempts + 1;
                if next_probes >= MAX_RECONCILE_PROBES {
                    sqlx::query(
                        r#"UPDATE message_delivery_parts
                              SET reconcile_attempts = $3,
                                  status = 'dead',
                                  last_error_class = 'timeout',
                                  last_error_detail = 'Reconciliation probes exhausted; manual inspection required',
                                  updated_at = CURRENT_TIMESTAMP
                            WHERE company_id = $1 AND id = $2"#,
                    )
                    .bind(company_id)
                    .bind(part_id.as_uuid())
                    .bind(next_probes)
                    .execute(&mut *tx)
                    .await
                    .map_err(AppError::from)?;
                    (
                        DeliveryPartStatus::Dead,
                        Some(FailureClass::Timeout),
                        Some("Reconciliation probes exhausted; manual inspection required"),
                        ChatReconcileSettlement::DeadLettered {
                            class: FailureClass::Timeout,
                        },
                    )
                } else {
                    // Looked at again later, backing off: 30s, 60s, 120s, ... between probes.
                    sqlx::query(
                        r#"UPDATE message_delivery_parts
                              SET reconcile_attempts = $3,
                                  next_reconcile_at = clock_timestamp()
                                      + make_interval(secs => 30 * power(2, $3)::double precision),
                                  reconcile_lease_owner = NULL,
                                  reconcile_lease_until = NULL,
                                  updated_at = CURRENT_TIMESTAMP
                            WHERE company_id = $1 AND id = $2"#,
                    )
                    .bind(company_id)
                    .bind(part_id.as_uuid())
                    .bind(next_probes)
                    .execute(&mut *tx)
                    .await
                    .map_err(AppError::from)?;
                    tx.commit().await.map_err(AppError::from)?;
                    return Ok(ChatReconcileSettlement::StillUnknown {
                        probes_used: next_probes,
                    });
                }
            }
        };

        // Update target part if not already updated by ConfirmedDelivered / StillUnknown-exhausted.
        if !matches!(
            (new_part_status, settlement),
            (DeliveryPartStatus::Delivered, _)
                | (
                    DeliveryPartStatus::Dead,
                    ChatReconcileSettlement::DeadLettered {
                        class: FailureClass::Timeout
                    }
                )
        ) {
            sqlx::query(
                r#"UPDATE message_delivery_parts
                      SET status = $3,
                          last_error_class = $4,
                          last_error_detail = $5,
                          updated_at = CURRENT_TIMESTAMP
                    WHERE company_id = $1 AND id = $2"#,
            )
            .bind(company_id)
            .bind(part_id.as_uuid())
            .bind(new_part_status.as_str())
            .bind(part_class.map(FailureClass::as_str))
            .bind(part_detail)
            .execute(&mut *tx)
            .await
            .map_err(AppError::from)?;
        }

        // If cancelled, also mark any remaining unfinished sibling parts dead so cancellation
        // cannot reopen a cancelled parent into `retryable`.
        if cancelled {
            sqlx::query(
                r#"UPDATE message_delivery_parts
                      SET status = 'dead',
                          last_error_class = 'superseded',
                          last_error_detail = 'Cancelled before dispatch',
                          updated_at = CURRENT_TIMESTAMP
                    WHERE company_id = $1 AND delivery_id = $2
                      AND status IN ('prepared', 'retryable')"#,
            )
            .bind(company_id)
            .bind(delivery_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(AppError::from)?;
        }

        // Recompute parent status from every part's final status.
        let mut final_statuses = Vec::with_capacity(parts.len());
        for part in &parts {
            let status = if part.id == part_id.as_uuid() {
                new_part_status
            } else {
                let current = DeliveryPartStatus::from_str(&part.status).map_err(|error| {
                    AppError::Internal(format!(
                        "Invalid message_delivery_parts.status on {}: {error}",
                        part.id
                    ))
                })?;
                if cancelled && current.is_unfinished() {
                    DeliveryPartStatus::Dead
                } else {
                    current
                }
            };
            final_statuses.push(status);
        }

        let parent_status = if cancelled {
            cancelled_parent_status(&final_statuses)
        } else {
            aggregate_parent_status(&final_statuses)
        };

        let final_settlement = match parent_status {
            DeliveryStatus::Delivered => {
                sqlx::query(
                    r#"UPDATE message_deliveries
                          SET status = 'delivered',
                              delivered_at = CURRENT_TIMESTAMP,
                              last_error_class = NULL,
                              last_error_detail = NULL,
                              updated_at = CURRENT_TIMESTAMP
                        WHERE company_id = $1 AND id = $2"#,
                )
                .bind(company_id)
                .bind(delivery_id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(AppError::from)?;
                ChatReconcileSettlement::Delivered
            }
            DeliveryStatus::Retryable => {
                let (err_class, err_detail, result) =
                    if new_part_status == DeliveryPartStatus::Delivered {
                        (
                            FailureClass::ReconciledPartContinuation,
                            "Reconciled part delivered; continuing remaining parts",
                            ChatReconcileSettlement::RequeuedForContinuation,
                        )
                    } else {
                        (
                            part_class.unwrap_or(FailureClass::ReconciledNotApplied),
                            part_detail.unwrap_or("Verified not applied; safe to retry"),
                            ChatReconcileSettlement::RequeuedNotApplied,
                        )
                    };
                sqlx::query(
                    r#"UPDATE message_deliveries
                          SET status = 'retryable',
                              available_at = CURRENT_TIMESTAMP,
                              last_error_class = $3,
                              last_error_detail = $4,
                              updated_at = CURRENT_TIMESTAMP
                        WHERE company_id = $1 AND id = $2"#,
                )
                .bind(company_id)
                .bind(delivery_id.as_uuid())
                .bind(err_class.as_str())
                .bind(err_detail)
                .execute(&mut *tx)
                .await
                .map_err(AppError::from)?;
                result
            }
            DeliveryStatus::DeadLetter => {
                // Preserve `FailureClass::Timeout` on StillUnknown probe exhaustion even if the
                // delivery was cancelled so unresolved ambiguous sends still alert operators.
                let probes_exhausted = matches!(
                    settlement,
                    ChatReconcileSettlement::DeadLettered {
                        class: FailureClass::Timeout
                    }
                );
                let err_class = if probes_exhausted {
                    FailureClass::Timeout
                } else if cancelled {
                    FailureClass::Superseded
                } else {
                    part_class.unwrap_or(FailureClass::Timeout)
                };
                let err_detail = if probes_exhausted {
                    part_detail
                        .unwrap_or("Reconciliation probes exhausted; manual inspection required")
                } else if cancelled {
                    "Cancelled after reconciliation"
                } else {
                    part_detail.unwrap_or("Delivery dead-lettered after reconciliation")
                };
                sqlx::query(
                    r#"UPDATE message_deliveries
                          SET status = 'dead_letter',
                              last_error_class = $3,
                              last_error_detail = $4,
                              updated_at = CURRENT_TIMESTAMP
                        WHERE company_id = $1 AND id = $2"#,
                )
                .bind(company_id)
                .bind(delivery_id.as_uuid())
                .bind(err_class.as_str())
                .bind(err_detail)
                .execute(&mut *tx)
                .await
                .map_err(AppError::from)?;
                ChatReconcileSettlement::DeadLettered { class: err_class }
            }
            DeliveryStatus::OutcomeUnknown => {
                // Another sibling part is still outcome_unknown; parent stays outcome_unknown.
                ChatReconcileSettlement::StillUnknown {
                    probes_used: target_part.reconcile_attempts,
                }
            }
            DeliveryStatus::Pending
            | DeliveryStatus::Sending
            | DeliveryStatus::SandboxIntercepted => {
                return Err(AppError::Internal(
                    "Invalid delivery aggregate during provider reconciliation".into(),
                ));
            }
        };

        tx.commit().await.map_err(AppError::from)?;
        Ok(final_settlement)
    }
}

#[async_trait]
impl DeliveryStatusReceiptStore for PostgresPersistence {
    async fn apply_provider_status_receipt(
        &self,
        company_id: Uuid,
        binding_id: ChannelBindingId,
        receipt: &ProviderStatusReceipt,
    ) -> AppResult<StatusReceiptOutcome> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;

        // Resolve and lock parent `message_deliveries` BEFORE `message_delivery_parts` `FOR UPDATE`
        // (matching `settle_unknown_part` lock order, WM-P04-B1-R1-F3).
        let matched: Option<(Uuid, Uuid, String)> =
            if let Some((delivery_id, part_index)) = receipt.correlated_delivery {
                sqlx::query_as(
                    r#"SELECT p.delivery_id, p.id, p.status
                         FROM message_deliveries AS d
                         JOIN message_delivery_parts AS p
                           ON p.company_id = d.company_id AND p.delivery_id = d.id
                        WHERE d.company_id = $1
                          AND d.destination_binding_id = $2
                          AND d.id = $3
                          AND p.part_index = $4
                          FOR UPDATE OF d, p"#,
                )
                .bind(company_id)
                .bind(binding_id.as_uuid())
                .bind(delivery_id.as_uuid())
                .bind(i32::from(part_index))
                .fetch_optional(&mut *tx)
                .await
                .map_err(AppError::from)?
            } else {
                sqlx::query_as(
                    r#"SELECT p.delivery_id, p.id, p.status
                         FROM message_deliveries AS d
                         JOIN message_delivery_parts AS p
                           ON p.company_id = d.company_id AND p.delivery_id = d.id
                        WHERE d.company_id = $1
                          AND d.destination_binding_id = $2
                          AND p.provider_message_key = $3
                        ORDER BY p.updated_at DESC
                        LIMIT 1
                          FOR UPDATE OF d, p"#,
                )
                .bind(company_id)
                .bind(binding_id.as_uuid())
                .bind(receipt.provider_message_key.as_str())
                .fetch_optional(&mut *tx)
                .await
                .map_err(AppError::from)?
            };

        let Some((delivery_uuid, part_uuid, part_status)) = matched else {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(StatusReceiptOutcome::Unmatched);
        };

        // Workflow-owned deliveries must settle exclusively via `workflow_action_evidence`.
        let origin: Option<String> =
            sqlx::query_scalar("SELECT public.workflow_delivery_origin($1, $2)")
                .bind(company_id)
                .bind(delivery_uuid)
                .fetch_one(&mut *tx)
                .await
                .map_err(AppError::from)?;
        if origin.is_some() {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(StatusReceiptOutcome::Reconciled(
                ChatReconcileSettlement::WorkflowOwnedRequiresEvidence,
            ));
        }

        let delivery_id = DeliveryId::new(delivery_uuid);
        let part_id = DeliveryPartId::new(part_uuid);

        if part_status == DeliveryPartStatus::OutcomeUnknown.as_str() {
            tx.rollback().await.map_err(AppError::from)?;
            let outcome = match receipt.status {
                ProviderDeliveryStatus::Sent
                | ProviderDeliveryStatus::Delivered
                | ProviderDeliveryStatus::Read => ChatReconcileOutcome::ConfirmedDelivered {
                    provider_key: Some(receipt.provider_message_key.clone()),
                },
                ProviderDeliveryStatus::Failed => ChatReconcileOutcome::ConfirmedNotApplied,
            };
            let settlement = self
                .settle_unknown_part(
                    company_id,
                    delivery_id,
                    part_id,
                    outcome,
                    ReconcileAuthority::ProviderStatement,
                )
                .await?;
            return Ok(StatusReceiptOutcome::Reconciled(settlement));
        }

        // For already-settled parts, record provider key or UTF-8 byte-bounded asynchronous
        // delivery failure detail (<= MAX_FAILURE_DETAIL_BYTES = 512 bytes).
        if receipt.status == ProviderDeliveryStatus::Failed {
            let detail = receipt
                .failure_detail
                .as_deref()
                .unwrap_or("WhatsApp reported asynchronous delivery failure");
            let bounded =
                truncate_utf8_bytes(detail, crate::transport::delivery::MAX_FAILURE_DETAIL_BYTES);
            sqlx::query(
                r#"UPDATE message_delivery_parts
                      SET provider_message_key = COALESCE(provider_message_key, $3),
                          last_error_class = COALESCE(last_error_class, $4),
                          last_error_detail = $5,
                          updated_at = CURRENT_TIMESTAMP
                    WHERE company_id = $1 AND id = $2"#,
            )
            .bind(company_id)
            .bind(part_uuid)
            .bind(receipt.provider_message_key.as_str())
            .bind(FailureClass::ProviderFault.as_str())
            .bind(bounded)
            .execute(&mut *tx)
            .await
            .map_err(AppError::from)?;
        } else {
            sqlx::query(
                r#"UPDATE message_delivery_parts
                      SET provider_message_key = COALESCE(provider_message_key, $3),
                          updated_at = CURRENT_TIMESTAMP
                    WHERE company_id = $1 AND id = $2"#,
            )
            .bind(company_id)
            .bind(part_uuid)
            .bind(receipt.provider_message_key.as_str())
            .execute(&mut *tx)
            .await
            .map_err(AppError::from)?;
        }

        tx.commit().await.map_err(AppError::from)?;
        Ok(StatusReceiptOutcome::RecordedTelemetry)
    }
}

fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    let cleaned: String = input
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "WhatsApp reported asynchronous delivery failure".into();
    }
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let slice = trimmed[..end].trim();
    if slice.is_empty() {
        "WhatsApp reported asynchronous delivery failure".into()
    } else {
        slice.to_string()
    }
}

#[async_trait]
impl ChatReconcileQueue for PostgresPersistence {
    async fn refresh_closed_decision_cards(&self, limit: i64) -> AppResult<usize> {
        crate::adapters::persistence::interactive::refresh_closed_decision_cards(self, limit).await
    }

    async fn claim_unknown_parts(
        &self,
        owner: Uuid,
        limit: i64,
        lease: std::time::Duration,
    ) -> AppResult<Vec<ClaimedUnknownPart>> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        // One statement: concurrent sweepers skip each other's rows, so claims are disjoint. The
        // locking CTE is evaluated once, so the claim never exceeds its limit.
        // Workflow-owned deliveries settle through workflow evidence, never through the sweep.
        let claimed: Vec<(Uuid, Uuid)> = sqlx::query_as(
            r#"WITH candidate AS MATERIALIZED (
                    SELECT candidate.id
                      FROM message_delivery_parts AS candidate
                      JOIN message_deliveries AS delivery ON delivery.id = candidate.delivery_id
                     WHERE candidate.status = 'outcome_unknown'
                       AND candidate.next_reconcile_at <= clock_timestamp()
                       AND (candidate.reconcile_lease_until IS NULL
                            OR candidate.reconcile_lease_until <= clock_timestamp())
                       AND delivery.transport <> 'email'
                       AND public.workflow_delivery_origin(delivery.company_id, delivery.id) IS NULL
                     ORDER BY candidate.next_reconcile_at, candidate.id
                     LIMIT $2
                       FOR UPDATE OF candidate SKIP LOCKED)
               UPDATE message_delivery_parts AS part
                  SET reconcile_lease_owner = $1,
                      reconcile_lease_until = clock_timestamp() + make_interval(secs => $3)
                 FROM candidate
                WHERE part.id = candidate.id
            RETURNING part.id, part.delivery_id"#,
        )
        .bind(owner)
        .bind(limit)
        .bind(lease.as_secs_f64())
        .fetch_all(&mut *tx)
        .await
        .map_err(AppError::from)?;

        let mut parts = Vec::with_capacity(claimed.len());
        for (part_id, delivery_id) in claimed {
            let delivery: super::DeliveryDb = sqlx::query_as(&format!(
                "SELECT {} FROM message_deliveries WHERE id = $1",
                super::DELIVERY_COLUMNS
            ))
            .bind(delivery_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(AppError::from)?;
            let part: super::PartDb = sqlx::query_as(&format!(
                "SELECT {} FROM message_delivery_parts WHERE id = $1",
                super::PART_COLUMNS
            ))
            .bind(part_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(AppError::from)?;
            // A row this deployment cannot read must not stop the rest of the batch, nor be leased
            // again every few minutes: it is looked at again in a day.
            match (delivery.record(), part.stored()) {
                (Ok(delivery), Ok(part)) => parts.push(ClaimedUnknownPart { delivery, part }),
                (Err(error), _) | (_, Err(error)) => {
                    tracing::warn!(
                        %delivery_id,
                        %part_id,
                        %error,
                        "An outcome-unknown chat part cannot be read for reconciliation"
                    );
                    sqlx::query(
                        "UPDATE message_delivery_parts \
                            SET next_reconcile_at = clock_timestamp() + interval '1 day', \
                                reconcile_lease_owner = NULL, reconcile_lease_until = NULL \
                          WHERE id = $1",
                    )
                    .bind(part_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(AppError::from)?;
                }
            }
        }
        tx.commit().await.map_err(AppError::from)?;
        Ok(parts)
    }

    async fn defer_unknown_part(
        &self,
        company_id: Uuid,
        part_id: DeliveryPartId,
        owner: Uuid,
        until: chrono::DateTime<chrono::Utc>,
    ) -> AppResult<bool> {
        let updated = sqlx::query(
            r#"UPDATE message_delivery_parts
                  SET next_reconcile_at = $4,
                      reconcile_lease_owner = NULL,
                      reconcile_lease_until = NULL,
                      updated_at = CURRENT_TIMESTAMP
                WHERE company_id = $1 AND id = $2
                  AND status = 'outcome_unknown'
                  AND reconcile_lease_owner = $3
                  AND reconcile_lease_until > clock_timestamp()"#,
        )
        .bind(company_id)
        .bind(part_id.as_uuid())
        .bind(owner)
        .bind(until)
        .execute(&self.pool)
        .await
        .map_err(AppError::from)?;
        Ok(updated.rows_affected() == 1)
    }
}
