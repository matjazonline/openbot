//! Leased background worker dispatching durable `workflow_webhook_deliveries` through
//! deterministic filtering, projection, and atomically lease-fenced `TriggerAdmissionService`
//! admission (plan/07-external-event-triggers 02B, `ET-P02-D4`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::application::app_error::AppResult;
use crate::application::transport::WorkerId;
use crate::application::workflow::message_admission::WorkflowAdmitter;
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, ExternalAdmissionOutcome, ExternalTriggerAdmissionRequest,
    ExternalTriggerAdmissionStore, LiveCompanyExecutionPolicy, TriggerAdmissionService,
    WebhookDeliveryFence,
};
use crate::application::workflow::webhook_trigger::{
    ClaimedWebhookDelivery, WEBHOOK_DELIVERY_BATCH, WEBHOOK_DELIVERY_LEASE,
    WEBHOOK_IGNORE_FILTER_NOT_MATCHED, WEBHOOK_PRUNE_BATCH_LIMIT, WebhookDeliveryErrorClass,
    WebhookDeliveryQueue, truncate_error_detail, webhook_retry_backoff,
};
use crate::application::workflow::{DeliveryPolicy, IdempotencyKey};
use crate::domain::monitoring::MonitoringService;
use crate::domain::workflow::WorkflowTriggerKind;
use crate::domain::workflow::webhook_filter::{
    WebhookDeliveryMeta, evaluate_filter_rules, parse_filter_rules, project_webhook_input,
};

/// Interval between periodic retention sweeps executed on idle worker ticks.
const PRUNE_INTERVAL: Duration = Duration::from_secs(300);

/// Result of one bounded `WebhookTriggerWorker::run_once` tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookWorkerTick {
    /// Zero deliveries were claimed.
    Idle,
    /// Deliveries were processed, or a full batch made zero durable progress (avoiding hot-spin).
    Drained,
    /// A full batch was claimed AND at least one delivery made durable forward progress.
    MoreWaiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeliveryOutcome {
    Progressed,
    DeferredOrLost,
}

/// Supervised worker claiming `workflow_webhook_deliveries` under `ExecutionLease`, running pure
/// JSON filtering & projection at $0 LLM cost, and handing off matching events to
/// [`TriggerAdmissionService`].
pub struct WebhookTriggerWorker<Q, A, S, P = LiveCompanyExecutionPolicy> {
    pub queue: Q,
    pub admission: TriggerAdmissionService<A, S, P>,
    pub worker_id: WorkerId,
    pub poll: Duration,
    pub lease_duration: Duration,
    pub batch_limit: i64,
    pub monitoring: Option<Arc<dyn MonitoringService>>,
}

impl<Q, A, S, P> WebhookTriggerWorker<Q, A, S, P>
where
    Q: WebhookDeliveryQueue,
    A: WorkflowAdmitter,
    S: ExternalTriggerAdmissionStore,
    P: CompanyExecutionPolicy,
{
    pub fn new(
        queue: Q,
        admission: TriggerAdmissionService<A, S, P>,
        worker_id: WorkerId,
        poll: Duration,
    ) -> Self {
        Self {
            queue,
            admission,
            worker_id,
            poll,
            lease_duration: WEBHOOK_DELIVERY_LEASE,
            batch_limit: WEBHOOK_DELIVERY_BATCH,
            monitoring: None,
        }
    }

    pub fn with_monitoring(mut self, monitoring: Arc<dyn MonitoringService>) -> Self {
        self.monitoring = Some(monitoring);
        self
    }

    pub fn with_batch_limit(mut self, batch_limit: i64) -> Self {
        self.batch_limit = batch_limit.max(1);
        self
    }

    pub fn with_lease_duration(mut self, lease_duration: Duration) -> Self {
        self.lease_duration = lease_duration;
        self
    }

    /// Run until `shutdown` is cancelled, waking promptly on `wakeup` notifications and pruning
    /// expired terminal deliveries periodically when idle.
    pub async fn run(&self, wakeup: &Notify, shutdown: &CancellationToken) {
        let mut last_prune = Instant::now()
            .checked_sub(PRUNE_INTERVAL)
            .unwrap_or_else(Instant::now);
        loop {
            let tick = tokio::select! { biased;
                _ = shutdown.cancelled() => return,
                tick = self.run_once() => tick,
            };
            match tick {
                Ok(WebhookWorkerTick::MoreWaiting) => continue,
                Ok(WebhookWorkerTick::Idle) => {
                    if last_prune.elapsed() >= PRUNE_INTERVAL {
                        if let Err(error) = self
                            .queue
                            .prune_expired_deliveries(WEBHOOK_PRUNE_BATCH_LIMIT)
                            .await
                        {
                            tracing::warn!(error = %error, "Webhook delivery retention prune failed");
                        }
                        last_prune = Instant::now();
                    }
                }
                Ok(WebhookWorkerTick::Drained) => {}
                Err(error) => {
                    tracing::warn!(error = %error, "Webhook trigger worker tick failed");
                }
            }
            tokio::select! { biased;
                _ = shutdown.cancelled() => return,
                _ = tokio::time::sleep(self.poll) => {},
                _ = wakeup.notified() => {},
            }
        }
    }

    /// Reap expired leases, claim up to `batch_limit` pending/retryable deliveries, and process
    /// each delivery under its `ExecutionLease`.
    pub async fn run_once(&self) -> AppResult<WebhookWorkerTick> {
        let reaped = self.queue.reap_expired_leases(self.batch_limit).await?;
        if reaped > 0 {
            self.inc_counter("webhook_triggers_leases_reaped_total", reaped, &[]);
        }

        let claimed = self
            .queue
            .claim_pending(self.worker_id, self.lease_duration, self.batch_limit)
            .await?;
        if claimed.is_empty() {
            return Ok(WebhookWorkerTick::Idle);
        }

        let full_batch = claimed.len() >= usize::try_from(self.batch_limit).unwrap_or(usize::MAX);
        let mut progressed: usize = 0;

        for delivery in claimed {
            match self.process_delivery(delivery).await {
                Ok(DeliveryOutcome::Progressed) => progressed += 1,
                Ok(DeliveryOutcome::DeferredOrLost) => {}
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        "Webhook delivery processing failed unexpectedly; lease will expire or retry"
                    );
                }
            }
        }

        if full_batch && progressed > 0 {
            Ok(WebhookWorkerTick::MoreWaiting)
        } else {
            Ok(WebhookWorkerTick::Drained)
        }
    }

    async fn process_delivery(
        &self,
        delivery: ClaimedWebhookDelivery,
    ) -> AppResult<DeliveryOutcome> {
        let payload: serde_json::Value = match serde_json::from_slice(&delivery.raw_payload) {
            Ok(value) => value,
            Err(error) => {
                let detail =
                    truncate_error_detail(&format!("Invalid webhook JSON payload: {error}"));
                let updated = self
                    .queue
                    .mark_dead_letter(
                        delivery.company_id,
                        delivery.delivery_id,
                        delivery.lease,
                        WebhookDeliveryErrorClass::InvalidPayload,
                        &detail,
                    )
                    .await?;
                return Ok(if updated {
                    DeliveryOutcome::Progressed
                } else {
                    DeliveryOutcome::DeferredOrLost
                });
            }
        };

        let rules = match parse_filter_rules(&delivery.filter_rules) {
            Ok(rules) => rules,
            Err(error) => {
                let detail =
                    truncate_error_detail(&format!("Invalid trigger filter_rules: {error}"));
                let updated = self
                    .queue
                    .mark_dead_letter(
                        delivery.company_id,
                        delivery.delivery_id,
                        delivery.lease,
                        WebhookDeliveryErrorClass::Internal,
                        &detail,
                    )
                    .await?;
                return Ok(if updated {
                    DeliveryOutcome::Progressed
                } else {
                    DeliveryOutcome::DeferredOrLost
                });
            }
        };

        let matched = match evaluate_filter_rules(&rules, &payload) {
            Ok(matched) => matched,
            Err(error) => {
                let detail = truncate_error_detail(&format!("Filter evaluation failed: {error}"));
                let updated = self
                    .queue
                    .mark_dead_letter(
                        delivery.company_id,
                        delivery.delivery_id,
                        delivery.lease,
                        WebhookDeliveryErrorClass::Internal,
                        &detail,
                    )
                    .await?;
                return Ok(if updated {
                    DeliveryOutcome::Progressed
                } else {
                    DeliveryOutcome::DeferredOrLost
                });
            }
        };

        if !matched {
            let settled = self
                .queue
                .mark_ignored(
                    delivery.company_id,
                    delivery.delivery_id,
                    delivery.lease,
                    WEBHOOK_IGNORE_FILTER_NOT_MATCHED,
                )
                .await?;
            if settled {
                self.inc_counter(
                    "webhook_triggers_filtered_total",
                    1,
                    &[("reason", WEBHOOK_IGNORE_FILTER_NOT_MATCHED)],
                );
                return Ok(DeliveryOutcome::Progressed);
            }
            return Ok(DeliveryOutcome::DeferredOrLost);
        }

        let meta = WebhookDeliveryMeta {
            trigger_slug: delivery.trigger_slug.as_str().to_owned(),
            received_at: delivery.received_at.to_rfc3339(),
            delivery_id: delivery.delivery_id.as_uuid().to_string(),
            idempotency_key: delivery.idempotency_key.clone(),
        };
        let input = match project_webhook_input(&delivery.input_mapping, &payload, &meta) {
            Ok(projected) => projected,
            Err(error) => {
                let detail =
                    truncate_error_detail(&format!("Webhook input projection failed: {error}"));
                let updated = self
                    .queue
                    .mark_dead_letter(
                        delivery.company_id,
                        delivery.delivery_id,
                        delivery.lease,
                        WebhookDeliveryErrorClass::InvalidPayload,
                        &detail,
                    )
                    .await?;
                return Ok(if updated {
                    DeliveryOutcome::Progressed
                } else {
                    DeliveryOutcome::DeferredOrLost
                });
            }
        };

        // Per-trigger deduplication already lives on `workflow_webhook_deliveries(company_id,
        // trigger_id, idempotency_key)` (supporting up to 256 bytes and arbitrary provider
        // tokens). Deriving the workflow admission command key from `delivery_id` guarantees a
        // valid 35-byte token, prevents cross-trigger key collisions on shared provider event IDs,
        // and stays stable across worker retries of the same delivery.
        let idempotency_key =
            IdempotencyKey::parse(format!("wh:{}", delivery.delivery_id.as_uuid().simple()))
                .expect("wh:<simple_uuid> is always a valid workflow IdempotencyKey");

        let fence = WebhookDeliveryFence {
            delivery_id: delivery.delivery_id.as_uuid(),
            execution_id: delivery.lease.execution.as_uuid(),
            owner_worker_id: delivery.lease.owner.as_uuid(),
        };

        let request = ExternalTriggerAdmissionRequest {
            company_id: delivery.company_id,
            trigger_kind: WorkflowTriggerKind::Webhook,
            trigger_row_id: delivery.trigger_id.as_uuid(),
            firing_id: delivery.delivery_id.as_uuid(),
            idempotency_key,
            correlation_id: delivery.correlation_id,
            input,
            delivery_policy: DeliveryPolicy::Deliver,
            company_concurrency_limit: None,
            delivery_lease: Some(fence),
            watcher_lease: None,
        };

        match self.admission.admit_external(request).await {
            Ok(ExternalAdmissionOutcome::Admitted(_run_id)) => {
                // `PostgresPersistence::admit` atomically settled the delivery row to `completed`
                // with `admitted_run_id` inside the admission transaction.
                self.inc_counter("webhook_triggers_admitted_total", 1, &[]);
                Ok(DeliveryOutcome::Progressed)
            }
            Ok(ExternalAdmissionOutcome::RoleRefused(_)) => {
                // `admission_refusal_claims::settle_on` atomically settled the delivery row to
                // `ignored(role_refused)` inside the admission transaction.
                self.inc_counter(
                    "webhook_triggers_filtered_total",
                    1,
                    &[("reason", "role_refused")],
                );
                Ok(DeliveryOutcome::Progressed)
            }
            Ok(ExternalAdmissionOutcome::Refused(reason)) => {
                let settled = self
                    .queue
                    .mark_ignored(
                        delivery.company_id,
                        delivery.delivery_id,
                        delivery.lease,
                        reason.code(),
                    )
                    .await?;
                if settled {
                    self.inc_counter(
                        "webhook_triggers_filtered_total",
                        1,
                        &[("reason", reason.code())],
                    );
                    Ok(DeliveryOutcome::Progressed)
                } else {
                    Ok(DeliveryOutcome::DeferredOrLost)
                }
            }
            Ok(ExternalAdmissionOutcome::LeaseLost) => {
                tracing::warn!(
                    company_id = %delivery.company_id.as_uuid(),
                    delivery_id = %delivery.delivery_id.as_uuid(),
                    "Webhook delivery lease expired before admission commit"
                );
                Ok(DeliveryOutcome::DeferredOrLost)
            }
            Ok(ExternalAdmissionOutcome::Transient) => {
                let retry_after = webhook_retry_backoff(delivery.attempt_count);
                let _ = self
                    .queue
                    .mark_retryable_or_dead_letter(
                        delivery.company_id,
                        delivery.delivery_id,
                        delivery.lease,
                        WebhookDeliveryErrorClass::Transient,
                        "Transient admission failure; scheduled for retry",
                        retry_after,
                    )
                    .await?;
                Ok(DeliveryOutcome::DeferredOrLost)
            }
            Err(error) => {
                let detail =
                    truncate_error_detail(&format!("Admission infrastructure error: {error}"));
                let retry_after = webhook_retry_backoff(delivery.attempt_count);
                let _ = self
                    .queue
                    .mark_retryable_or_dead_letter(
                        delivery.company_id,
                        delivery.delivery_id,
                        delivery.lease,
                        WebhookDeliveryErrorClass::Transient,
                        &detail,
                        retry_after,
                    )
                    .await?;
                Ok(DeliveryOutcome::DeferredOrLost)
            }
        }
    }

    fn inc_counter(&self, name: &str, value: u64, labels: &[(&str, &str)]) {
        if let Some(monitoring) = &self.monitoring {
            monitoring.increment_counter(name, value, labels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::app_error::AppError;
    use crate::application::transport::{ExecutionLease, WorkerId};
    use crate::application::workflow::trigger_admission::{
        ExternalTriggerContext, ExternalTriggerPreflight,
    };
    use crate::application::workflow::{
        AdmissionResult, AdmitWorkflowRequest, RelatedAssociation, WorkflowActor,
    };
    use crate::domain::entities::correlation::CorrelationId;
    use crate::domain::workflow::{
        BindingRevision, CompanyId, TriggerSlug, WebhookDeliveryId, WebhookTriggerId,
        WorkflowBindingId,
    };
    use async_trait::async_trait;
    use chrono::Utc;
    use serde_json::json;
    use std::sync::Mutex;
    use uuid::Uuid;

    struct PoisonQueue {
        batch: Vec<ClaimedWebhookDelivery>,
        retried: Mutex<Vec<(WebhookDeliveryId, WebhookDeliveryErrorClass)>>,
    }

    #[async_trait]
    impl WebhookDeliveryQueue for PoisonQueue {
        async fn reap_expired_leases(&self, _batch_limit: i64) -> AppResult<u64> {
            Ok(0)
        }

        async fn claim_pending(
            &self,
            _worker_id: WorkerId,
            _lease_duration: Duration,
            _batch_limit: i64,
        ) -> AppResult<Vec<ClaimedWebhookDelivery>> {
            Ok(self.batch.clone())
        }

        async fn mark_ignored(
            &self,
            _company_id: CompanyId,
            _delivery_id: WebhookDeliveryId,
            _lease: ExecutionLease<WebhookDeliveryId>,
            _ignore_reason: &'static str,
        ) -> AppResult<bool> {
            Ok(true)
        }

        async fn mark_retryable_or_dead_letter(
            &self,
            _company_id: CompanyId,
            delivery_id: WebhookDeliveryId,
            _lease: ExecutionLease<WebhookDeliveryId>,
            error_class: WebhookDeliveryErrorClass,
            _error_detail: &str,
            _retry_after: Duration,
        ) -> AppResult<bool> {
            self.retried
                .lock()
                .unwrap()
                .push((delivery_id, error_class));
            Ok(true)
        }

        async fn mark_dead_letter(
            &self,
            _company_id: CompanyId,
            _delivery_id: WebhookDeliveryId,
            _lease: ExecutionLease<WebhookDeliveryId>,
            _error_class: WebhookDeliveryErrorClass,
            _error_detail: &str,
        ) -> AppResult<bool> {
            Ok(true)
        }

        async fn prune_expired_deliveries(&self, _batch_limit: i64) -> AppResult<u64> {
            Ok(0)
        }
    }

    struct AlwaysTransientAdmitter;

    #[async_trait]
    impl WorkflowAdmitter for AlwaysTransientAdmitter {
        async fn admit(&self, _request: AdmitWorkflowRequest) -> AppResult<AdmissionResult> {
            Err(AppError::Database("db temporarily unavailable".into()))
        }
    }

    struct ReadyStore;

    #[async_trait]
    impl ExternalTriggerAdmissionStore for ReadyStore {
        async fn inspect_external_trigger(
            &self,
            _company: CompanyId,
            _kind: WorkflowTriggerKind,
            _trigger_row_id: Uuid,
        ) -> AppResult<ExternalTriggerPreflight> {
            Ok(ExternalTriggerPreflight::Ready(ExternalTriggerContext {
                binding_id: WorkflowBindingId::new(Uuid::new_v4()),
                binding_revision: BindingRevision::new(1).unwrap(),
                run_as: WorkflowActor::authenticated(Uuid::new_v4()).unwrap(),
                association: RelatedAssociation::Company,
                max_runs_per_minute: 60,
            }))
        }

        async fn record_external_trigger_refusal(
            &self,
            _company: CompanyId,
            _kind: WorkflowTriggerKind,
            _trigger_row_id: Uuid,
            _refusal_code: &'static str,
        ) -> AppResult<()> {
            Ok(())
        }

        async fn delivery_lease_active(
            &self,
            _company: CompanyId,
            _trigger_row_id: Uuid,
            _lease: WebhookDeliveryFence,
        ) -> AppResult<bool> {
            Ok(true)
        }

        async fn watcher_lease_active(
            &self,
            _company: CompanyId,
            _watcher_id: Uuid,
            _owner_worker_id: Uuid,
            _lease_generation: Uuid,
        ) -> AppResult<bool> {
            Ok(true)
        }
    }

    #[tokio::test]
    async fn webhook_trigger_worker_poison_full_batch_does_not_hot_spin() {
        let worker_id = WorkerId::random();
        let company_id = CompanyId::new(Uuid::new_v4());
        let trigger_id = WebhookTriggerId::new(Uuid::new_v4());
        let make_delivery = |idx: usize| {
            let delivery_id = WebhookDeliveryId::new(Uuid::new_v4());
            ClaimedWebhookDelivery {
                delivery_id,
                company_id,
                trigger_id,
                trigger_slug: TriggerSlug::parse("stripe-billing").unwrap(),
                idempotency_key: format!("evt-{idx}"),
                correlation_id: CorrelationId::new(),
                raw_payload: br#"{"type":"invoice.paid"}"#.to_vec(),
                received_at: Utc::now(),
                attempt_count: 1,
                max_attempts: 5,
                filter_rules: json!([]),
                input_mapping: json!({}),
                lease: ExecutionLease::new(
                    delivery_id,
                    worker_id,
                    Utc::now() + chrono::Duration::seconds(60),
                ),
            }
        };
        let queue = Arc::new(PoisonQueue {
            batch: vec![make_delivery(1), make_delivery(2)],
            retried: Mutex::new(Vec::new()),
        });
        let worker = WebhookTriggerWorker::new(
            queue.clone(),
            TriggerAdmissionService::new(AlwaysTransientAdmitter, ReadyStore),
            worker_id,
            Duration::from_secs(1),
        )
        .with_batch_limit(2);

        // Full batch of 2 items where every item fails transiently MUST return Drained (NOT MoreWaiting).
        let tick = worker.run_once().await.expect("run_once");
        assert_eq!(tick, WebhookWorkerTick::Drained);
        assert_eq!(queue.retried.lock().unwrap().len(), 2);
    }
}
