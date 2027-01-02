//! Interactive prompt delivery tracking and single-transaction callback settlement (WM-P01-D1 §D1.5).

use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        PostgresPersistence,
        delivery::enqueue::insert_binding_notification_delivery_on,
        workflow::decisions::{DecisionSubmitFailure, is_check_violation_error, submit_on_typed},
    },
    app_error::{AppError, AppResult},
    application::workflow::{
        WorkflowActor,
        decisions::{DecisionCommandKey, DecisionDisposition, DecisionId, SubmitDecision},
    },
    domain::workflow::CompanyId,
    entities::{
        address::AddressTarget,
        correlation::CorrelationId,
        transport::{
            CHAT_CARD_REFRESH_PAYLOAD_VERSION, ChannelBindingId, DeliveryId, ExternalMessageKey,
            ExternalThreadKey, InboundEventErrorClass, InboundEventId, InstallationId,
            InteractiveCallback, InteractiveCallbackAuditOutcome, InteractiveCardRefreshPayload,
            InteractiveDecisionBinding, InteractivePromptDelivery, InteractivePromptDeliveryStatus,
            InteractivePromptId, InteractivePromptKind, PrincipalId, TransportKind,
        },
    },
    transport::{
        ContentDigest, DeliveryKey, ExecutionLease, MAX_DELIVERY_ATTEMPTS,
        NewBindingNotificationDelivery, NewDelivery, PartIndex, PartKey, RenderedPart,
        TransportPayload,
        chat_kit::{
            InteractiveCallbackExecution, InteractiveCallbackOutcome, InteractiveCallbackStore,
            InteractivePromptDeliveryStore, NewInteractivePromptDelivery,
            UNLINKED_ACTOR_APPROVAL_HINT,
        },
    },
};

#[derive(sqlx::FromRow)]
struct PromptDeliveryDb {
    company_id: Uuid,
    prompt_id: Uuid,
    binding_id: Uuid,
    transport: String,
    prompt_kind: String,
    decision_id: Option<Uuid>,
    expected_revision: Option<i64>,
    expected_artifact: Option<String>,
    external_thread_key: Option<String>,
    external_message_key: String,
    status: String,
    settled_summary: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<PromptDeliveryDb> for InteractivePromptDelivery {
    type Error = AppError;

    fn try_from(row: PromptDeliveryDb) -> AppResult<Self> {
        let transport = TransportKind::from_str(&row.transport)
            .map_err(|e| AppError::Internal(format!("Invalid prompt delivery transport: {e}")))?;
        let prompt_kind = InteractivePromptKind::from_str(&row.prompt_kind)
            .map_err(|e| AppError::Internal(format!("Invalid prompt delivery kind: {e}")))?;
        let status = InteractivePromptDeliveryStatus::from_str(&row.status)
            .map_err(|e| AppError::Internal(format!("Invalid prompt delivery status: {e}")))?;
        let decision_binding = match (
            row.decision_id,
            row.expected_revision,
            row.expected_artifact,
        ) {
            (Some(decision_id), Some(expected_revision), Some(expected_artifact)) => {
                Some(InteractiveDecisionBinding {
                    decision_id,
                    expected_revision,
                    expected_artifact,
                })
            }
            (None, None, None) => None,
            _ => {
                return Err(AppError::Internal(
                    "Partial decision binding columns on interactive_prompt_deliveries".into(),
                ));
            }
        };
        let external_thread_key = row
            .external_thread_key
            .map(ExternalThreadKey::parse)
            .transpose()
            .map_err(|e| AppError::Internal(format!("Invalid external_thread_key: {e}")))?;
        let external_message_key = ExternalMessageKey::parse(row.external_message_key)
            .map_err(|e| AppError::Internal(format!("Invalid external_message_key: {e}")))?;
        Ok(Self {
            company_id: row.company_id,
            prompt_id: InteractivePromptId::new(row.prompt_id),
            binding_id: ChannelBindingId::new(row.binding_id),
            transport,
            prompt_kind,
            decision_binding,
            external_thread_key,
            external_message_key,
            status,
            settled_summary: row.settled_summary,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct BindingCheckRow {
    transport: String,
    installation_id: Option<Uuid>,
    binding_status: String,
    installation_status: Option<String>,
}

#[derive(sqlx::FromRow)]
struct LinkedPersonRow {
    principal_id: Uuid,
    user_id: Uuid,
    display_label: String,
}

#[derive(sqlx::FromRow)]
struct SettledDecisionRow {
    choice: Option<String>,
    submitted_at: Option<DateTime<Utc>>,
    submitted_by_label: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ActiveRefreshTargetRow {
    binding_id: Uuid,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    installation_id: Option<Uuid>,
    transport: String,
    external_thread_key: Option<String>,
    external_message_key: String,
}

const PROMPT_DELIVERY_COLUMNS: &str = "\
    company_id, prompt_id, binding_id, transport, prompt_kind, decision_id, \
    expected_revision, expected_artifact, external_thread_key, external_message_key, \
    status, settled_summary, created_at, updated_at";

#[async_trait]
impl InteractivePromptDeliveryStore for PostgresPersistence {
    async fn record_prompt_delivery(
        &self,
        record: NewInteractivePromptDelivery,
    ) -> AppResult<InteractivePromptDelivery> {
        if let Some(binding) = &record.decision_binding {
            if sqlx::query_scalar("SELECT workflow_financial_decision($1,$2)")
                .bind(record.company_id)
                .bind(binding.decision_id)
                .fetch_one(self.pool())
                .await?
            {
                return Err(crate::application::workflow::meta_financial::denied());
            }
            binding
                .validate()
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
        if record.prompt_kind.requires_decision_binding() != record.decision_binding.is_some() {
            return Err(AppError::BadRequest(
                "Prompt decision binding presence must match prompt_kind".into(),
            ));
        }

        let (decision_id, expected_revision, expected_artifact) = match &record.decision_binding {
            Some(b) => (
                Some(b.decision_id),
                Some(b.expected_revision),
                Some(b.expected_artifact.as_str()),
            ),
            None => (None, None, None),
        };

        let query = format!(
            r#"INSERT INTO interactive_prompt_deliveries AS saved (
                   company_id, prompt_id, binding_id, transport, prompt_kind,
                   decision_id, expected_revision, expected_artifact,
                   external_thread_key, external_message_key, status
               ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'active')
               ON CONFLICT (company_id, prompt_id, binding_id) DO UPDATE
                   SET external_thread_key = EXCLUDED.external_thread_key,
                       external_message_key = EXCLUDED.external_message_key,
                       updated_at = CURRENT_TIMESTAMP
                   WHERE NOT workflow_financial_decision(saved.company_id,saved.decision_id)
               RETURNING {PROMPT_DELIVERY_COLUMNS}"#
        );

        let row = sqlx::query_as::<_, PromptDeliveryDb>(&query)
            .bind(record.company_id)
            .bind(record.prompt_id.as_uuid())
            .bind(record.binding_id.as_uuid())
            .bind(record.transport.as_str())
            .bind(record.prompt_kind.as_str())
            .bind(decision_id)
            .bind(expected_revision)
            .bind(expected_artifact)
            .bind(record.external_thread_key.as_ref().map(|k| k.as_str()))
            .bind(record.external_message_key.as_str())
            .fetch_one(&self.pool)
            .await
            .map_err(AppError::from)?;
        row.try_into()
    }

    async fn list_prompt_deliveries(
        &self,
        company_id: Uuid,
        prompt_id: InteractivePromptId,
    ) -> AppResult<Vec<InteractivePromptDelivery>> {
        let query = format!(
            "SELECT {PROMPT_DELIVERY_COLUMNS} FROM interactive_prompt_deliveries \
             WHERE company_id = $1 AND prompt_id = $2
               AND NOT workflow_financial_decision(company_id,decision_id)
             ORDER BY created_at ASC, binding_id ASC"
        );
        let rows = sqlx::query_as::<_, PromptDeliveryDb>(&query)
            .bind(company_id)
            .bind(prompt_id.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(AppError::from)?;
        rows.into_iter().map(TryInto::try_into).collect()
    }
}

#[async_trait]
impl InteractiveCallbackStore for PostgresPersistence {
    async fn settle_callback(
        &self,
        callback: &InteractiveCallback,
        expected_installation_id: Option<InstallationId>,
        fence: Option<&ExecutionLease<InboundEventId>>,
    ) -> AppResult<InteractiveCallbackExecution> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;

        // 1. Active binding & usable installation check (zero row locks taken before `submit_on_typed`).
        let binding_check: Option<BindingCheckRow> = sqlx::query_as(
            r#"SELECT cb.transport,
                      cb.installation_id,
                      cb.status AS binding_status,
                      inst.status AS installation_status
                 FROM channel_bindings AS cb
                 LEFT JOIN integration_installations AS inst
                   ON inst.company_id = cb.company_id
                  AND inst.id = cb.installation_id
                WHERE cb.company_id = $1 AND cb.id = $2"#,
        )
        .bind(callback.company_id)
        .bind(callback.binding_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::from)?;

        let Some(binding_row) = binding_check else {
            if !complete_fenced_event_if_present(&mut tx, fence).await? {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::LeaseLost);
            }
            tx.commit().await.map_err(AppError::from)?;
            return Ok(InteractiveCallbackExecution::Completed(
                InteractiveCallbackOutcome::InactiveBinding,
            ));
        };

        let expected_inst_uuid = expected_installation_id.map(InstallationId::as_uuid);
        let transport_matches =
            binding_row.transport == callback.actor_identity.transport().as_str();
        let installation_matches = binding_row.installation_id == expected_inst_uuid;
        let binding_active = binding_row.binding_status == "active";
        let installation_usable = binding_row.installation_id.is_none()
            || binding_row.installation_status.as_deref() == Some("active");

        if !transport_matches || !installation_matches || !binding_active || !installation_usable {
            if transport_matches {
                insert_audit_row(
                    &mut tx,
                    callback,
                    None,
                    None,
                    InteractiveCallbackAuditOutcome::InactiveBinding,
                    Some("Binding or installation is inactive or mismatched"),
                )
                .await?;
            }
            if !complete_fenced_event_if_present(&mut tx, fence).await? {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::LeaseLost);
            }
            tx.commit().await.map_err(AppError::from)?;
            return Ok(InteractiveCallbackExecution::Completed(
                InteractiveCallbackOutcome::InactiveBinding,
            ));
        }

        // 2. Prompt lookup on `(company_id, prompt_id, binding_id)` with transport match.
        let protected_prompt: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM interactive_prompt_deliveries
              WHERE (company_id,prompt_id,binding_id,transport)=($1,$2,$3,$4)
                AND workflow_financial_decision(company_id,decision_id))",
        )
        .bind(callback.company_id)
        .bind(callback.prompt_id.as_uuid())
        .bind(callback.binding_id.as_uuid())
        .bind(callback.actor_identity.transport().as_str())
        .fetch_one(&mut *tx)
        .await?;
        if protected_prompt {
            if !complete_fenced_event_if_present(&mut tx, fence).await? {
                tx.rollback().await?;
                return Ok(InteractiveCallbackExecution::LeaseLost);
            }
            tx.commit().await?;
            return Ok(InteractiveCallbackExecution::Completed(
                InteractiveCallbackOutcome::PromptNotFound,
            ));
        }
        let prompt_query = format!(
            "SELECT {PROMPT_DELIVERY_COLUMNS} FROM interactive_prompt_deliveries \
             WHERE company_id = $1 AND prompt_id = $2 AND binding_id = $3 AND transport = $4
               AND NOT workflow_financial_decision(company_id,decision_id)"
        );
        let prompt_row = sqlx::query_as::<_, PromptDeliveryDb>(&prompt_query)
            .bind(callback.company_id)
            .bind(callback.prompt_id.as_uuid())
            .bind(callback.binding_id.as_uuid())
            .bind(callback.actor_identity.transport().as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(AppError::from)?;

        let Some(prompt_row) = prompt_row else {
            // A click can land before the sender records the prompt it answers. The first
            // attempt of a fenced event is retried once, after the inbox's first backoff,
            // before the clicker is told it is no longer open (fix-review 2.4).
            if first_fenced_attempt(&mut tx, fence).await? {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::Retryable {
                    class: InboundEventErrorClass::Dependency,
                    detail: "Interactive prompt delivery not recorded yet; retrying once".into(),
                });
            }
            insert_audit_row(
                &mut tx,
                callback,
                None,
                None,
                InteractiveCallbackAuditOutcome::PromptNotFound,
                Some("Interactive prompt delivery not found for binding"),
            )
            .await?;
            if !complete_fenced_event_if_present(&mut tx, fence).await? {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::LeaseLost);
            }
            tx.commit().await.map_err(AppError::from)?;
            return Ok(InteractiveCallbackExecution::Completed(
                InteractiveCallbackOutcome::PromptNotFound,
            ));
        };
        let prompt: InteractivePromptDelivery = prompt_row.try_into()?;
        let decision_id_opt = prompt.decision_binding.as_ref().map(|b| b.decision_id);

        // 3. Verified identity lookup: ONLY `status = 'verified'` linked to a `kind = 'person'`
        //    principal with a real `users` account. Never matches `observed`, `external`, or email claims.
        let linked_person: Option<LinkedPersonRow> = sqlx::query_as(
            r#"SELECT p.id AS principal_id,
                      u.id AS user_id,
                      p.display_label
                 FROM participant_identities AS pi
                 JOIN principals AS p
                   ON p.company_id = pi.company_id
                  AND p.id = pi.principal_id
                 JOIN users AS u
                   ON u.id = p.user_id
                WHERE pi.company_id = $1
                  AND pi.transport = $2
                  AND pi.namespace = $3
                  AND pi.subject = $4
                  AND pi.status = 'verified'
                  AND p.kind = 'person'
                  AND p.user_id IS NOT NULL
                LIMIT 1"#,
        )
        .bind(callback.company_id)
        .bind(callback.actor_identity.transport().as_str())
        .bind(callback.actor_identity.namespace().as_str())
        .bind(callback.actor_identity.subject().as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::from)?;

        let Some(person) = linked_person else {
            insert_audit_row(
                &mut tx,
                callback,
                decision_id_opt,
                None,
                InteractiveCallbackAuditOutcome::UnlinkedActor,
                Some(UNLINKED_ACTOR_APPROVAL_HINT),
            )
            .await?;
            if !complete_fenced_event_if_present(&mut tx, fence).await? {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::LeaseLost);
            }
            tx.commit().await.map_err(AppError::from)?;
            return Ok(InteractiveCallbackExecution::Completed(
                InteractiveCallbackOutcome::UnlinkedActor {
                    hint: UNLINKED_ACTOR_APPROVAL_HINT,
                },
            ));
        };

        // 4. `ConnectAppCard` / `RequestSecretCard` branch (no workflow decision attached).
        if matches!(
            prompt.prompt_kind,
            InteractivePromptKind::ConnectAppCard | InteractivePromptKind::RequestSecretCard
        ) {
            insert_audit_row(
                &mut tx,
                callback,
                None,
                Some(person.principal_id),
                InteractiveCallbackAuditOutcome::ConnectAppAcknowledged,
                Some("Connect-app card action acknowledged"),
            )
            .await?;
            if !complete_fenced_event_if_present(&mut tx, fence).await? {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::LeaseLost);
            }
            tx.commit().await.map_err(AppError::from)?;
            return Ok(InteractiveCallbackExecution::Completed(
                InteractiveCallbackOutcome::ConnectAppAcknowledged {
                    principal_id: PrincipalId::new(person.principal_id),
                    user_id: person.user_id,
                    prompt_id: callback.prompt_id,
                    action_id: callback.action_id.clone(),
                },
            ));
        }

        let Some(decision_binding) = prompt.decision_binding.as_ref() else {
            tx.rollback().await.map_err(AppError::from)?;
            return Err(AppError::Internal(
                "Decision prompt delivery is missing decision_binding".into(),
            ));
        };

        // 5. Settle decision through the exact same `submit_on_typed` gate as `/ui/workflow-decisions/{id}`.
        let command_key_raw = format!("cb:{}", callback.callback_correlation_id);
        let command_key = DecisionCommandKey::parse(truncate_ascii(&command_key_raw, 128))?;
        let command = SubmitDecision {
            company: CompanyId::new(callback.company_id),
            actor: WorkflowActor::authenticated(person.user_id)?,
            decision: DecisionId(decision_binding.decision_id),
            command_key,
            expected_revision: decision_binding.expected_revision,
            expected_artifact: decision_binding.expected_artifact.clone(),
            choice: callback.action_id.clone(),
            feedback: callback.note.clone().unwrap_or_default(),
            data: json!({}),
            teach: None,
        };

        let submit_result = Box::pin(submit_on_typed(
            &mut tx,
            self.app_domain(),
            &command,
            self.channel_reply_notices(),
        ))
        .await;

        let outcome = match submit_result {
            Ok(submission) => {
                let summary =
                    format_decision_summary(&callback.action_id, &person.display_label, Utc::now());
                let wake_workflow = submission.successor.is_some()
                    || prompt.prompt_kind == InteractivePromptKind::ActionApproval;

                match submission.disposition {
                    DecisionDisposition::Applied => {
                        let refresh_enqueued = mark_updated_and_enqueue_refreshes_on(
                            &mut tx,
                            callback.company_id,
                            callback.prompt_id,
                            &summary,
                        )
                        .await?;
                        insert_audit_row(
                            &mut tx,
                            callback,
                            Some(decision_binding.decision_id),
                            Some(person.principal_id),
                            InteractiveCallbackAuditOutcome::Settled,
                            Some(&summary),
                        )
                        .await?;
                        InteractiveCallbackOutcome::Settled {
                            decision_id: decision_binding.decision_id,
                            choice: callback.action_id.clone(),
                            summary,
                            refresh_enqueued,
                            wake_workflow,
                        }
                    }
                    DecisionDisposition::Replayed => {
                        insert_audit_row(
                            &mut tx,
                            callback,
                            Some(decision_binding.decision_id),
                            Some(person.principal_id),
                            InteractiveCallbackAuditOutcome::Replayed,
                            Some(&summary),
                        )
                        .await?;
                        InteractiveCallbackOutcome::Replayed {
                            decision_id: decision_binding.decision_id,
                            summary,
                            wake_workflow,
                        }
                    }
                }
            }
            Err(DecisionSubmitFailure::Closed) => {
                let summary = load_settled_summary(
                    &mut tx,
                    callback.company_id,
                    decision_binding.decision_id,
                )
                .await?;
                let refresh_enqueued = mark_updated_and_enqueue_refreshes_on(
                    &mut tx,
                    callback.company_id,
                    callback.prompt_id,
                    &summary,
                )
                .await?;
                insert_audit_row(
                    &mut tx,
                    callback,
                    Some(decision_binding.decision_id),
                    Some(person.principal_id),
                    InteractiveCallbackAuditOutcome::AlreadySettled,
                    Some(&summary),
                )
                .await?;
                InteractiveCallbackOutcome::AlreadySettled {
                    decision_id: decision_binding.decision_id,
                    summary,
                    refresh_enqueued,
                }
            }
            Err(DecisionSubmitFailure::StalePrompt) => {
                insert_audit_row(
                    &mut tx,
                    callback,
                    Some(decision_binding.decision_id),
                    Some(person.principal_id),
                    InteractiveCallbackAuditOutcome::StalePrompt,
                    Some("Prompt revision or artifact is stale"),
                )
                .await?;
                InteractiveCallbackOutcome::StalePrompt
            }
            Err(DecisionSubmitFailure::Unauthorized) => {
                insert_audit_row(
                    &mut tx,
                    callback,
                    Some(decision_binding.decision_id),
                    Some(person.principal_id),
                    InteractiveCallbackAuditOutcome::UnauthorizedActor,
                    Some("Actor is not an authorized reviewer for this decision"),
                )
                .await?;
                InteractiveCallbackOutcome::UnauthorizedActor
            }
            Err(DecisionSubmitFailure::InvalidAction(detail)) => {
                let bounded = truncate_chars(&detail, 512).to_string();
                insert_audit_row(
                    &mut tx,
                    callback,
                    Some(decision_binding.decision_id),
                    Some(person.principal_id),
                    InteractiveCallbackAuditOutcome::InvalidAction,
                    Some(&bounded),
                )
                .await?;
                InteractiveCallbackOutcome::InvalidAction { detail: bounded }
            }
            Err(DecisionSubmitFailure::RetryAccountPrelock) => {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::Retryable {
                    class: InboundEventErrorClass::Superseded,
                    detail: "Decision account prelock changed concurrently; retry callback".into(),
                });
            }
            Err(DecisionSubmitFailure::TransientDb(error)) => {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(InteractiveCallbackExecution::Retryable {
                    class: InboundEventErrorClass::Dependency,
                    detail: error.to_string(),
                });
            }
            Err(DecisionSubmitFailure::Internal(error)) => {
                tx.rollback().await.map_err(AppError::from)?;
                return Err(error);
            }
        };

        if !complete_fenced_event_if_present(&mut tx, fence).await? {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(InteractiveCallbackExecution::LeaseLost);
        }

        // 6. Commit, handling deferred wait-deadline check violation (`23514`) in a fresh tx.
        match tx.commit().await {
            Ok(()) => Ok(InteractiveCallbackExecution::Completed(outcome)),
            Err(error) if is_check_violation_error(&error) => {
                self.record_closed_after_commit_race(
                    callback,
                    decision_binding.decision_id,
                    person.principal_id,
                    fence,
                )
                .await
            }
            Err(error) => Err(AppError::from(error)),
        }
    }
}

impl PostgresPersistence {
    /// Fresh follow-up transaction after `tx.commit()` rolled back with `SQLSTATE 23514`
    /// (`check_workflow_wait_commit`), recording the already-closed state cleanly.
    async fn record_closed_after_commit_race(
        &self,
        callback: &InteractiveCallback,
        decision_id: Uuid,
        principal_id: Uuid,
        fence: Option<&ExecutionLease<InboundEventId>>,
    ) -> AppResult<InteractiveCallbackExecution> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        let summary = load_settled_summary(&mut tx, callback.company_id, decision_id).await?;
        let refresh_enqueued = mark_updated_and_enqueue_refreshes_on(
            &mut tx,
            callback.company_id,
            callback.prompt_id,
            &summary,
        )
        .await?;
        insert_audit_row(
            &mut tx,
            callback,
            Some(decision_id),
            Some(principal_id),
            InteractiveCallbackAuditOutcome::AlreadySettled,
            Some(&summary),
        )
        .await?;
        if !complete_fenced_event_if_present(&mut tx, fence).await? {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(InteractiveCallbackExecution::LeaseLost);
        }
        tx.commit().await.map_err(AppError::from)?;
        Ok(InteractiveCallbackExecution::Completed(
            InteractiveCallbackOutcome::AlreadySettled {
                decision_id,
                summary,
                refresh_enqueued,
            },
        ))
    }
}

/// Whether `fence` is a live first attempt of its inbound event.
async fn first_fenced_attempt(
    tx: &mut Transaction<'_, Postgres>,
    fence: Option<&ExecutionLease<InboundEventId>>,
) -> AppResult<bool> {
    let Some(fence) = fence else {
        return Ok(false);
    };
    let attempts: Option<i32> = sqlx::query_scalar(
        "SELECT attempt_count FROM inbound_events \
          WHERE id = $1 AND status = 'processing' AND execution_id = $2 AND owner_worker_id = $3",
    )
    .bind(fence.row.as_uuid())
    .bind(fence.execution.as_uuid())
    .bind(fence.owner.as_uuid())
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(attempts == Some(0))
}

async fn complete_fenced_event_if_present(
    tx: &mut Transaction<'_, Postgres>,
    fence: Option<&ExecutionLease<InboundEventId>>,
) -> AppResult<bool> {
    let Some(fence) = fence else {
        return Ok(true);
    };
    let result = sqlx::query(
        r#"UPDATE inbound_events
              SET status = 'completed',
                  processed_at = CURRENT_TIMESTAMP,
                  last_error_class = NULL,
                  last_error_detail = NULL,
                  ignore_reason = NULL,
                  execution_id = NULL,
                  owner_worker_id = NULL,
                  locked_at = NULL,
                  lock_expires_at = NULL,
                  updated_at = CURRENT_TIMESTAMP
            WHERE id = $1
              AND status = 'processing'
              AND execution_id = $2
              AND owner_worker_id = $3
              AND lock_expires_at > CURRENT_TIMESTAMP"#,
    )
    .bind(fence.row.as_uuid())
    .bind(fence.execution.as_uuid())
    .bind(fence.owner.as_uuid())
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(result.rows_affected() == 1)
}

async fn insert_audit_row(
    tx: &mut Transaction<'_, Postgres>,
    callback: &InteractiveCallback,
    decision_id: Option<Uuid>,
    resolved_principal_id: Option<Uuid>,
    outcome: InteractiveCallbackAuditOutcome,
    detail: Option<&str>,
) -> AppResult<()> {
    let bounded_detail = detail.map(|d| truncate_chars(d, 512));
    sqlx::query(
        r#"INSERT INTO interactive_callback_audits (
               id, company_id, binding_id, transport, prompt_id, decision_id,
               actor_namespace, actor_subject, resolved_principal_id,
               action_id, callback_correlation_id, outcome, detail
           ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"#,
    )
    .bind(Uuid::new_v4())
    .bind(callback.company_id)
    .bind(callback.binding_id.as_uuid())
    .bind(callback.actor_identity.transport().as_str())
    .bind(callback.prompt_id.as_uuid())
    .bind(decision_id)
    .bind(callback.actor_identity.namespace().as_str())
    .bind(callback.actor_identity.subject().as_str())
    .bind(resolved_principal_id)
    .bind(&callback.action_id)
    .bind(&callback.callback_correlation_id)
    .bind(outcome.as_str())
    .bind(bounded_detail)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

async fn load_settled_summary(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    decision_id: Uuid,
) -> AppResult<String> {
    if sqlx::query_scalar("SELECT workflow_financial_decision($1,$2)")
        .bind(company_id)
        .bind(decision_id)
        .fetch_one(&mut **tx)
        .await?
    {
        return Err(crate::application::workflow::meta_financial::denied());
    }
    let row: Option<SettledDecisionRow> = sqlx::query_as(
        r#"SELECT d.choice,
                  d.submitted_at,
                  p.display_label AS submitted_by_label
             FROM workflow_decisions AS d
             LEFT JOIN principals AS p
               ON p.company_id = d.company_id
              AND p.id = d.submitted_by
            WHERE d.company_id = $1 AND d.id = $2"#,
    )
    .bind(company_id)
    .bind(decision_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?;

    let summary = match row {
        Some(SettledDecisionRow {
            choice: Some(choice),
            submitted_at: Some(ts),
            submitted_by_label: Some(label),
        }) => format!(
            "Already decided ({choice}) by {label} at {}",
            ts.format("%H:%M UTC")
        ),
        Some(SettledDecisionRow {
            choice: Some(choice),
            ..
        }) => format!("Already decided ({choice})"),
        _ => "Decision is closed".into(),
    };
    Ok(truncate_chars(&summary, 512).to_string())
}

/// Marks every live delivery of `prompt_id` updated and enqueues one card refresh per active
/// binding. A refresh whose earlier delivery dead-lettered is enqueued again under the next
/// generation, so a later click or sweep can still correct a stale card (fix-review 2.3).
async fn mark_updated_and_enqueue_refreshes_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    prompt_id: InteractivePromptId,
    summary: &str,
) -> AppResult<usize> {
    let bounded_summary = truncate_chars(summary, 512);
    sqlx::query(
        r#"UPDATE interactive_prompt_deliveries
              SET status = 'updated',
                  settled_summary = $3,
                  updated_at = CURRENT_TIMESTAMP
            WHERE company_id = $1 AND prompt_id = $2 AND status = 'active'
              AND NOT workflow_financial_decision(company_id,decision_id)"#,
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .bind(bounded_summary)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;

    // Only active bindings on usable installations receive card-refresh deliveries (WM-P01-D1 §D1.5).
    let targets: Vec<ActiveRefreshTargetRow> = sqlx::query_as(
        r#"SELECT ipd.binding_id,
                  cb.channel_id,
                  cb.principal_id,
                  cb.installation_id,
                  ipd.transport,
                  ipd.external_thread_key,
                  ipd.external_message_key
             FROM interactive_prompt_deliveries AS ipd
             JOIN channel_bindings AS cb
               ON cb.company_id = ipd.company_id
              AND cb.id = ipd.binding_id
              AND cb.transport = ipd.transport
             LEFT JOIN integration_installations AS inst
               ON inst.company_id = cb.company_id
              AND inst.id = cb.installation_id
            WHERE ipd.company_id = $1
              AND ipd.prompt_id = $2
              AND NOT workflow_financial_decision(ipd.company_id,ipd.decision_id)
              AND cb.status = 'active'
              AND (cb.installation_id IS NULL OR inst.status = 'active')
            ORDER BY ipd.binding_id ASC"#,
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?;

    let mut enqueued = 0usize;
    for target_row in targets {
        let transport = TransportKind::from_str(&target_row.transport)
            .map_err(|e| AppError::Internal(format!("Invalid refresh transport: {e}")))?;
        let address_target = AddressTarget::from_parts(
            target_row.channel_id,
            target_row.principal_id.map(PrincipalId::new),
        )
        .ok_or_else(|| AppError::Internal("Binding missing target for card refresh".into()))?;
        let external_message_key = ExternalMessageKey::parse(target_row.external_message_key)
            .map_err(|e| AppError::Internal(format!("Invalid refresh message key: {e}")))?;
        let external_thread_key = target_row
            .external_thread_key
            .map(ExternalThreadKey::parse)
            .transpose()
            .map_err(|e| AppError::Internal(format!("Invalid refresh thread key: {e}")))?;

        let payload_body = InteractiveCardRefreshPayload {
            prompt_id,
            binding_id: ChannelBindingId::new(target_row.binding_id),
            installation_id: target_row.installation_id.map(InstallationId::new),
            external_thread_key,
            external_message_key,
            status: InteractivePromptDeliveryStatus::Updated,
            settled_summary: bounded_summary.to_string(),
        };
        let encoded_payload =
            TransportPayload::encode(transport, CHAT_CARD_REFRESH_PAYLOAD_VERSION, &payload_body)
                .map_err(|e| {
                AppError::Internal(format!("Failed to encode card refresh payload: {e}"))
            })?;
        let digest_bytes = serde_json::to_vec(&payload_body).map_err(|e| {
            AppError::Internal(format!("Failed to serialize card refresh digest: {e}"))
        })?;
        let part = RenderedPart {
            index: PartIndex::new(0),
            key: PartKey::parse("card_refresh").expect("valid part key"),
            payload: encoded_payload,
            digest: ContentDigest::sha256_of(&digest_bytes),
        };
        let parts = NewDelivery::frozen_parts(vec![part])
            .map_err(|e| AppError::Internal(format!("Invalid refresh parts: {e}")))?;
        let base = format!(
            "interactive_refresh:{}:{}:updated",
            prompt_id, target_row.binding_id
        );
        let (earlier, dead): (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE status = 'dead_letter') \
               FROM message_deliveries \
              WHERE company_id = $1 AND destination_binding_id = $2 \
                AND (idempotency_key = $3 OR idempotency_key LIKE $3 || ':%')",
        )
        .bind(company_id)
        .bind(target_row.binding_id)
        .bind(&base)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        // Every earlier refresh dead-lettered: the card is still stale, so try the next
        // generation. Otherwise the earlier key absorbs this one.
        let key = if earlier > 0 && earlier == dead {
            format!("{base}:{earlier}")
        } else {
            base
        };
        let idempotency_key = DeliveryKey::parse(key)
            .map_err(|e| AppError::Internal(format!("Invalid refresh idempotency key: {e}")))?;

        let creation = insert_binding_notification_delivery_on(
            tx as &mut PgConnection,
            &NewBindingNotificationDelivery {
                id: DeliveryId::random(),
                company_id,
                target: address_target,
                destination_binding_id: ChannelBindingId::new(target_row.binding_id),
                correlation_id: CorrelationId::new(),
                transport,
                idempotency_key,
                max_attempts: MAX_DELIVERY_ATTEMPTS,
                parts,
            },
        )
        .await?;
        if creation.was_created() {
            enqueued += 1;
        }
    }
    Ok(enqueued)
}

/// The sweep side of fix-review 2.3: approval-card prompts still `active` although their decision
/// closed off-chat. Rows are taken `FOR UPDATE SKIP LOCKED`, so concurrent sweepers take disjoint
/// prompts, and each prompt is refreshed in its own transaction, which moves it to `updated`.
pub(crate) async fn refresh_closed_decision_cards(
    persistence: &PostgresPersistence,
    limit: i64,
) -> AppResult<usize> {
    let candidates: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        r#"SELECT prompt.company_id, prompt.prompt_id, prompt.decision_id
             FROM interactive_prompt_deliveries AS prompt
            WHERE prompt.status = 'active'
              AND prompt.decision_id IS NOT NULL
              AND NOT workflow_financial_decision(prompt.company_id,prompt.decision_id)
              AND NOT EXISTS (
                  SELECT 1 FROM workflow_decisions AS decision
                    JOIN workflow_waits AS wait
                      ON wait.company_id = decision.company_id AND wait.id = decision.wait_id
                    JOIN workflow_runs AS run
                      ON run.company_id = decision.company_id AND run.id = decision.run_id
                   WHERE decision.company_id = prompt.company_id
                     AND decision.id = prompt.decision_id
                     AND decision.submitted_at IS NULL
                     AND wait.state = 'waiting'
                     AND run.state IN ('queued', 'running', 'waiting'))
            GROUP BY prompt.company_id, prompt.prompt_id, prompt.decision_id
            ORDER BY min(prompt.updated_at), prompt.prompt_id
            LIMIT $1"#,
    )
    .bind(limit)
    .fetch_all(persistence.pool())
    .await
    .map_err(AppError::from)?;
    let mut refreshed = 0usize;
    for (company_id, prompt_id, decision_id) in candidates {
        match refresh_closed_prompt(persistence, company_id, prompt_id, decision_id).await {
            Ok(true) => refreshed += 1,
            Ok(false) => {}
            Err(error) => {
                // Moved to the back of the queue, so a prompt that cannot be refreshed never
                // takes a whole batch on every sweep.
                tracing::warn!(%company_id, %prompt_id, %error, "Could not refresh a closed decision's card");
                sqlx::query(
                    "UPDATE interactive_prompt_deliveries SET updated_at = CURRENT_TIMESTAMP \
                      WHERE company_id = $1 AND prompt_id = $2 AND status = 'active'",
                )
                .bind(company_id)
                .bind(prompt_id)
                .execute(persistence.pool())
                .await
                .map_err(AppError::from)?;
            }
        }
    }
    Ok(refreshed)
}

async fn refresh_closed_prompt(
    persistence: &PostgresPersistence,
    company_id: Uuid,
    prompt_id: Uuid,
    decision_id: Uuid,
) -> AppResult<bool> {
    let mut tx = persistence.pool().begin().await.map_err(AppError::from)?;
    let still_active: Option<Uuid> = sqlx::query_scalar(
        "SELECT prompt_id FROM interactive_prompt_deliveries \
          WHERE company_id=$1 AND prompt_id=$2 AND decision_id=$3 AND status='active' \
            AND NOT workflow_financial_decision(company_id,decision_id) \
          LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .bind(company_id)
    .bind(prompt_id)
    .bind(decision_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(AppError::from)?;
    if still_active.is_none() {
        tx.rollback().await.map_err(AppError::from)?;
        return Ok(false);
    }
    let summary = load_settled_summary(&mut tx, company_id, decision_id).await?;
    mark_updated_and_enqueue_refreshes_on(
        &mut tx,
        company_id,
        InteractivePromptId::new(prompt_id),
        &summary,
    )
    .await?;
    tx.commit().await.map_err(AppError::from)?;
    Ok(true)
}

fn format_decision_summary(choice: &str, display_label: &str, at: DateTime<Utc>) -> String {
    let label = match choice {
        "approve" => "Approved",
        "reject" => "Rejected",
        other => other,
    };
    let text = format!("{label} by {display_label} at {}", at.format("%H:%M UTC"));
    truncate_chars(&text, 512).to_string()
}

fn truncate_ascii(value: &str, max: usize) -> &str {
    if value.len() <= max {
        value
    } else {
        &value[..max]
    }
}

fn truncate_chars(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
