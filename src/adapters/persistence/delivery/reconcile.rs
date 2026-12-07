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
        FailureClass, aggregate_parent_status, cancelled_parent_status,
    },
    transport::chat_kit::{
        ChatDeliveryReconciler, ChatReconcileOutcome, ChatReconcileSettlement,
        DeliveryStatusReceiptStore, MAX_RECONCILE_PROBES, ProviderDeliveryStatus,
        ProviderStatusReceipt, StatusReceiptOutcome,
    },
};

#[derive(sqlx::FromRow)]
struct LockedDelivery {
    status: String,
    attempt_count: i32,
    max_attempts: i32,
    message_id: Option<Uuid>,
    destination_binding_id: Option<Uuid>,
    cancellation_requested_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(sqlx::FromRow)]
struct LockedPart {
    id: Uuid,
    status: String,
    reconcile_attempts: i32,
}

#[async_trait]
impl ChatDeliveryReconciler for PostgresPersistence {
    async fn settle_unknown_part(
        &self,
        company_id: Uuid,
        delivery_id: DeliveryId,
        part_id: DeliveryPartId,
        outcome: ChatReconcileOutcome,
    ) -> AppResult<ChatReconcileSettlement> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;

        // Parent before part `FOR UPDATE`, matching `begin_part`, `complete_part`, and `evidence.rs`.
        let Some(parent) = sqlx::query_as::<_, LockedDelivery>(
            r#"SELECT status, attempt_count, max_attempts, message_id,
                      destination_binding_id, cancellation_requested_at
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
            r#"SELECT id, status, reconcile_attempts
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

        let cancelled = parent.cancellation_requested_at.is_some();

        let (new_part_status, part_class, part_detail, settlement) = match outcome {
            ChatReconcileOutcome::ConfirmedDelivered { provider_key } => {
                sqlx::query(
                    r#"UPDATE message_delivery_parts
                          SET status = 'delivered',
                              provider_message_key = COALESCE($3, provider_message_key),
                              delivered_at = CURRENT_TIMESTAMP,
                              last_error_class = NULL,
                              last_error_detail = NULL,
                              updated_at = CURRENT_TIMESTAMP
                        WHERE company_id = $1 AND id = $2"#,
                )
                .bind(company_id)
                .bind(part_id.as_uuid())
                .bind(provider_key.as_ref().map(|k| k.as_str()))
                .execute(&mut *tx)
                .await
                .map_err(AppError::from)?;

                if let (Some(message_id), Some(binding_id), Some(key)) = (
                    parent.message_id,
                    parent.destination_binding_id,
                    provider_key.as_ref(),
                ) {
                    sqlx::query(
                        r#"INSERT INTO external_messages
                               (id, company_id, binding_id, external_message_key, message_id)
                           VALUES ($1, $2, $3, $4, $5)
                           ON CONFLICT (binding_id, external_message_key) DO NOTHING"#,
                    )
                    .bind(Uuid::new_v4())
                    .bind(company_id)
                    .bind(binding_id)
                    .bind(key.as_str())
                    .bind(message_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(AppError::from)?;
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
                    sqlx::query(
                        r#"UPDATE message_delivery_parts
                              SET reconcile_attempts = $3,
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
            DeliveryStatus::Pending | DeliveryStatus::Sending => {
                unreachable!("reconciliation never aggregates parent to pending/sending")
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
                .settle_unknown_part(company_id, delivery_id, part_id, outcome)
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
