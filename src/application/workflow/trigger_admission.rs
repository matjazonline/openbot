//! Unified Trigger Admission Spine (plan/.archive/07-external-event-triggers 01A).
//!
//! Consolidates admission outcome classification across inbound messages, cron schedules,
//! signed inbound webhooks, and diff-gated change-watchers. Message and schedule workers call the
//! synchronous [`classify_admission_result`] helper directly (adding zero `async` stack frames),
//! while external triggers flow through [`TriggerAdmissionService::admit_external`] for sandbox
//! policy enforcement, typed internal preflight (`binding_paused`, `actor_inactive`,
//! `unit_archived`, `unavailable`), atomic in-transaction burst & company concurrency quotas,
//! and uniform refusal recording without retrying permanently invalid admissions.

use super::change_watch::ChangeWatcherFence;
use super::message_admission::{BindingOutcome, Classified, WorkflowAdmitter};
use super::{
    AdmissionClaim, AdmissionResult, AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey,
    RelatedAssociation, WorkflowActor,
};
use crate::application::app_error::{AppError, AppResult};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::monitoring::MonitoringService;
use crate::domain::workflow::{
    BindingRevision, ChangeWatchPollId, ChangeWatcherId, CompanyId, RunId, TriggerId, TriggerRef,
    TriggerRefusalReason, TriggerSource, WebhookDeliveryId, WebhookTriggerId, WorkflowBindingId,
    WorkflowTriggerKind,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::Notify;
use uuid::Uuid;

/// How long accepted work may be deferred for rate or capacity before it ends unadmitted, counted
/// from its acceptance. A webhook delivery is then dead-lettered as `deferral_expired`.
pub const MAX_ADMISSION_DEFERRAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Shortest wait before deferred work is offered again; the wait is a quarter of the work's age
/// within [`ADMISSION_DEFERRAL_MIN_BACKOFF`, `ADMISSION_DEFERRAL_MAX_BACKOFF`].
pub const ADMISSION_DEFERRAL_MIN_BACKOFF: Duration = Duration::from_secs(15);
/// Longest wait before deferred work is offered again.
pub const ADMISSION_DEFERRAL_MAX_BACKOFF: Duration = Duration::from_secs(5 * 60);

/// Whether work accepted then has been deferred for as long as any may.
pub(crate) fn admission_deferral_over(accepted_at: DateTime<Utc>) -> bool {
    (Utc::now() - accepted_at)
        .to_std()
        .is_ok_and(|waited| waited >= MAX_ADMISSION_DEFERRAL)
}

/// Bounded re-reads when a binding is reconfigured concurrently during admission.
const MAX_STALE_RETRIES: usize = 3;

/// Lease fence binding an inbound webhook delivery's `ExecutionLease` into
/// `PostgresPersistence::admit` so lease verification and delivery settlement commit atomically
/// with `workflow_runs` creation or role-refusal recording (`ET-P02-D4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebhookDeliveryFence {
    pub delivery_id: Uuid,
    pub execution_id: Uuid,
    pub owner_worker_id: Uuid,
}

/// Admission claim payload carried into `PostgresPersistence::admit` for external triggers so
/// trigger locking, burst rate limiting, company concurrency ceiling, delivery/watcher lease
/// fencing, and firing telemetry commit atomically with the run (after idempotent replay
/// resolution).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalTriggerClaim {
    pub company: CompanyId,
    pub trigger_kind: WorkflowTriggerKind,
    pub trigger_row_id: Uuid,
    pub delivery_lease: Option<WebhookDeliveryFence>,
    pub watcher_lease: Option<Box<ChangeWatcherFence>>,
}

/// Active binding context loaded for a ready external trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalTriggerContext {
    pub binding_id: WorkflowBindingId,
    pub binding_revision: BindingRevision,
    pub run_as: WorkflowActor,
    pub association: RelatedAssociation,
    pub max_runs_per_minute: u32,
}

/// Typed internal preflight result for an external webhook or change-watcher trigger.
///
/// Separate from non-disclosing HTTP `WorkflowService::admit` errors so the trigger spine records
/// exact operator-visible refusal reasons (`binding_paused`, `actor_inactive`, `unit_archived`,
/// `unavailable`) without exposing internal details to unauthenticated callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalTriggerPreflight {
    Ready(ExternalTriggerContext),
    TriggerNotFound,
    TriggerPaused,
    BindingPaused,
    UnitArchived,
    ActorInactive,
    BindingUnavailable,
}

/// Request to admit one workflow run from a signed webhook delivery or change-watcher poll.
#[derive(Debug, Clone)]
pub struct ExternalTriggerAdmissionRequest {
    pub company_id: CompanyId,
    pub trigger_kind: WorkflowTriggerKind,
    pub trigger_row_id: Uuid,
    pub firing_id: Uuid,
    pub idempotency_key: IdempotencyKey,
    pub correlation_id: CorrelationId,
    pub input: Value,
    pub delivery_policy: DeliveryPolicy,
    /// Optional webhook delivery lease fence verified and settled atomically inside admission.
    pub delivery_lease: Option<WebhookDeliveryFence>,
    /// Optional change-watcher lease fence and atomic state delta settled inside admission.
    pub watcher_lease: Option<Box<ChangeWatcherFence>>,
}

/// Outcome of admitting one external trigger firing through [`TriggerAdmissionService`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalAdmissionOutcome {
    Admitted(RunId),
    /// Deterministic refusal recorded on the trigger; callers must not retry.
    Refused(TriggerRefusalReason),
    /// A rate or capacity limit refused admission for now (`RateLimited`, `BudgetExceeded` or
    /// `QueueFull`),
    /// recorded on the trigger like a refusal. The caller retries later without spending an
    /// attempt: a delivery acknowledged with 202 is never dropped for capacity (finding 03 #3).
    Deferred(TriggerRefusalReason),
    /// Typed role-admission refusal recorded on the trigger; callers must not retry.
    RoleRefused(crate::entities::department::RoleAdmissionRefusal),
    /// The caller's delivery lease expired or was reclaimed before commit; caller must stop.
    LeaseLost,
    /// Transient infrastructure error or repeated concurrent reconfiguration; safe to retry.
    Transient,
}

/// Internal persistence port for external trigger preflight inspection and refusal telemetry.
/// No default methods: every production adapter and test double states its behavior explicitly.
#[async_trait]
pub trait ExternalTriggerAdmissionStore: Send + Sync {
    async fn inspect_external_trigger(
        &self,
        company: CompanyId,
        kind: WorkflowTriggerKind,
        trigger_row_id: Uuid,
    ) -> AppResult<ExternalTriggerPreflight>;

    async fn record_external_trigger_refusal(
        &self,
        company: CompanyId,
        kind: WorkflowTriggerKind,
        trigger_row_id: Uuid,
        refusal_code: &'static str,
    ) -> AppResult<()>;

    async fn delivery_lease_active(
        &self,
        company: CompanyId,
        trigger_row_id: Uuid,
        lease: WebhookDeliveryFence,
    ) -> AppResult<bool>;

    async fn watcher_lease_active(
        &self,
        company: CompanyId,
        watcher_id: Uuid,
        owner_worker_id: Uuid,
        lease_generation: Uuid,
    ) -> AppResult<bool>;
}

#[async_trait]
impl<T: ExternalTriggerAdmissionStore + ?Sized> ExternalTriggerAdmissionStore for Arc<T> {
    async fn inspect_external_trigger(
        &self,
        company: CompanyId,
        kind: WorkflowTriggerKind,
        trigger_row_id: Uuid,
    ) -> AppResult<ExternalTriggerPreflight> {
        (**self)
            .inspect_external_trigger(company, kind, trigger_row_id)
            .await
    }

    async fn record_external_trigger_refusal(
        &self,
        company: CompanyId,
        kind: WorkflowTriggerKind,
        trigger_row_id: Uuid,
        refusal_code: &'static str,
    ) -> AppResult<()> {
        (**self)
            .record_external_trigger_refusal(company, kind, trigger_row_id, refusal_code)
            .await
    }

    async fn delivery_lease_active(
        &self,
        company: CompanyId,
        trigger_row_id: Uuid,
        lease: WebhookDeliveryFence,
    ) -> AppResult<bool> {
        (**self)
            .delivery_lease_active(company, trigger_row_id, lease)
            .await
    }

    async fn watcher_lease_active(
        &self,
        company: CompanyId,
        watcher_id: Uuid,
        owner_worker_id: Uuid,
        lease_generation: Uuid,
    ) -> AppResult<bool> {
        (**self)
            .watcher_lease_active(company, watcher_id, owner_worker_id, lease_generation)
            .await
    }
}

/// Pluggable execution policy seam for Plan 01 (`01-eval-sandbox-companies`): sandbox companies
/// never admit live external webhook/watcher runs.
#[async_trait]
pub trait CompanyExecutionPolicy: Send + Sync {
    async fn allows_external_triggers(&self, company: CompanyId) -> AppResult<bool>;
}

/// Default production execution policy allowing live companies until Plan 01 lands.
#[derive(Debug, Clone, Copy, Default)]
pub struct LiveCompanyExecutionPolicy;

#[async_trait]
impl CompanyExecutionPolicy for LiveCompanyExecutionPolicy {
    async fn allows_external_triggers(&self, _company: CompanyId) -> AppResult<bool> {
        Ok(true)
    }
}

/// Synchronous, authoritative admission error classifier shared by `MessageAdmissions`,
/// `ScheduleMaterializer`, and `TriggerAdmissionService`.
///
/// Keeping this synchronous guarantees zero added `async` poll-frame stack overhead on the
/// message and schedule hot paths.
pub(crate) fn classify_admission_result(result: AppResult<AdmissionResult>) -> Classified {
    match result {
        Err(AppError::WorkflowRole(refusal)) => {
            Classified::Settled(BindingOutcome::RoleRefused(refusal))
        }
        Ok(AdmissionResult::Created(run) | AdmissionResult::Replayed(run)) => {
            Classified::Settled(BindingOutcome::Admitted(run))
        }
        Ok(AdmissionResult::Stale) => Classified::Stale,
        Ok(AdmissionResult::Conflict) => {
            tracing::error!("A workflow admission key collided with a different admission");
            Classified::Settled(BindingOutcome::Failed("key_conflict"))
        }
        Err(AppError::TriggerRateLimited) => {
            Classified::Settled(BindingOutcome::Refused("rate_limited"))
        }
        Err(AppError::TriggerConcurrencyLimit) => {
            Classified::Settled(BindingOutcome::Refused("budget_exceeded"))
        }
        Err(AppError::RunQueueFull) => Classified::QueueFull,
        // Inactive or archived binding, run-as no longer owner/admin or not visible, unready
        // resources: all non-disclosing NotFound.
        Err(AppError::NotFound(_)) => Classified::Settled(BindingOutcome::Refused("unavailable")),
        Err(AppError::BadRequest(_)) => {
            Classified::Settled(BindingOutcome::Refused("input_rejected"))
        }
        Err(AppError::ResourceOutsideUnit(refusal)) => {
            tracing::warn!(code = refusal.code(), "Workflow admission refused");
            Classified::Settled(BindingOutcome::Refused(refusal.code()))
        }
        Err(AppError::BudgetExhausted(refusal)) => {
            tracing::warn!(code = refusal.code(), "Workflow admission refused");
            Classified::Settled(BindingOutcome::Refused(refusal.code()))
        }
        // Reported the way a disabled desk is: a definite refusal naming why (Plan08 02B.2).
        Err(AppError::UnitArchived) => {
            Classified::Settled(BindingOutcome::Refused(AppError::UNIT_ARCHIVED))
        }
        Err(AppError::RoomStepUnsupported) => {
            Classified::Settled(BindingOutcome::Refused(AppError::ROOM_STEP_UNSUPPORTED))
        }
        Err(AppError::KnowledgeTrigger { content, ceiling }) => {
            tracing::warn!(
                content_level = content.as_i16(),
                knowledge_ceiling = ceiling.as_i16(),
                code = crate::app_error::KNOWLEDGE_TRIGGER_ABOVE_CEILING,
                "Workflow trigger admission refused"
            );
            Classified::Settled(BindingOutcome::Refused(
                crate::app_error::KNOWLEDGE_TRIGGER_ABOVE_CEILING,
            ))
        }
        Err(AppError::RequestAboveLevel { content, limit }) => {
            tracing::warn!(
                content_level = content.as_i16(),
                request_limit = limit.as_i16(),
                code = crate::app_error::REQUEST_ABOVE_LEVEL,
                "Workflow trigger admission refused"
            );
            Classified::Settled(BindingOutcome::Refused(
                crate::app_error::REQUEST_ABOVE_LEVEL,
            ))
        }
        Err(_) => Classified::Transient,
    }
}

/// Unified Trigger Admission Spine for external event triggers (webhooks & change-watchers) and
/// shared classification for message and schedule workers.
pub struct TriggerAdmissionService<A, S, P = LiveCompanyExecutionPolicy> {
    admitter: A,
    store: S,
    policy: P,
    monitoring: Option<Arc<dyn MonitoringService>>,
    admitted: Option<Arc<Notify>>,
}

impl<A, S> TriggerAdmissionService<A, S, LiveCompanyExecutionPolicy>
where
    A: WorkflowAdmitter,
    S: ExternalTriggerAdmissionStore,
{
    pub fn new(admitter: A, store: S) -> Self {
        Self {
            admitter,
            store,
            policy: LiveCompanyExecutionPolicy,
            monitoring: None,
            admitted: None,
        }
    }
}

impl<A, S, P> TriggerAdmissionService<A, S, P>
where
    A: WorkflowAdmitter,
    S: ExternalTriggerAdmissionStore,
    P: CompanyExecutionPolicy,
{
    pub fn with_policy<P2: CompanyExecutionPolicy>(
        self,
        policy: P2,
    ) -> TriggerAdmissionService<A, S, P2> {
        TriggerAdmissionService {
            admitter: self.admitter,
            store: self.store,
            policy,
            monitoring: self.monitoring,
            admitted: self.admitted,
        }
    }

    pub fn with_monitoring(mut self, monitoring: Arc<dyn MonitoringService>) -> Self {
        self.monitoring = Some(monitoring);
        self
    }

    pub fn with_admitted(mut self, admitted: Arc<Notify>) -> Self {
        self.admitted = Some(admitted);
        self
    }

    /// Admit one run for an external webhook or change-watcher trigger with uniform policy,
    /// preflight, atomic quota/concurrency enforcement, and refusal recording.
    pub async fn admit_external(
        &self,
        request: ExternalTriggerAdmissionRequest,
    ) -> AppResult<ExternalAdmissionOutcome> {
        if !request.trigger_kind.is_external() {
            return Err(AppError::BadRequest(
                "External trigger admission requires webhook or change_watch trigger kind".into(),
            ));
        }
        if !self
            .policy
            .allows_external_triggers(request.company_id)
            .await?
        {
            return self
                .record_refusal(&request, TriggerRefusalReason::SandboxBlocked)
                .await;
        }

        for _ in 0..MAX_STALE_RETRIES {
            let context = match self
                .store
                .inspect_external_trigger(
                    request.company_id,
                    request.trigger_kind,
                    request.trigger_row_id,
                )
                .await?
            {
                ExternalTriggerPreflight::Ready(context) => context,
                other => {
                    let reason = preflight_refusal_reason(other);
                    return self.record_refusal(&request, reason).await;
                }
            };

            let admit_request = build_admit_request(&request, context)?;
            let result = self.admitter.admit(admit_request).await;
            match classify_external_result(result) {
                ExternalClassified::Admitted(run) => {
                    if let Some(admitted) = &self.admitted {
                        admitted.notify_waiters();
                    }
                    return Ok(ExternalAdmissionOutcome::Admitted(run));
                }
                ExternalClassified::Stale => {
                    if let Some(fence) = request.delivery_lease
                        && !self
                            .store
                            .delivery_lease_active(
                                request.company_id,
                                request.trigger_row_id,
                                fence,
                            )
                            .await?
                    {
                        return Ok(ExternalAdmissionOutcome::LeaseLost);
                    }
                    if let Some(fence) = request.watcher_lease.as_deref()
                        && !self
                            .store
                            .watcher_lease_active(
                                request.company_id,
                                fence.watcher_id,
                                fence.owner_worker_id,
                                fence.lease_generation,
                            )
                            .await?
                    {
                        return Ok(ExternalAdmissionOutcome::LeaseLost);
                    }
                    continue;
                }
                ExternalClassified::NotFound => {
                    // Re-inspect once to distinguish race-time pause/deactivation from missing.
                    let reason = match self
                        .store
                        .inspect_external_trigger(
                            request.company_id,
                            request.trigger_kind,
                            request.trigger_row_id,
                        )
                        .await?
                    {
                        ExternalTriggerPreflight::Ready(_) => TriggerRefusalReason::Unavailable,
                        other => preflight_refusal_reason(other),
                    };
                    return self.record_refusal(&request, reason).await;
                }
                ExternalClassified::Refused(reason) => {
                    return self.record_refusal(&request, reason).await;
                }
                ExternalClassified::Deferred(reason) => {
                    self.note_refusal(&request, reason).await?;
                    return Ok(ExternalAdmissionOutcome::Deferred(reason));
                }
                ExternalClassified::RoleRefused(refusal) => {
                    self.record_metric(request.trigger_kind, refusal.kind.code());
                    if request.watcher_lease.is_none() {
                        self.store
                            .record_external_trigger_refusal(
                                request.company_id,
                                request.trigger_kind,
                                request.trigger_row_id,
                                refusal.kind.code(),
                            )
                            .await?;
                    }
                    return Ok(ExternalAdmissionOutcome::RoleRefused(refusal));
                }
                ExternalClassified::Transient => return Ok(ExternalAdmissionOutcome::Transient),
            }
        }
        Ok(ExternalAdmissionOutcome::Transient)
    }

    async fn record_refusal(
        &self,
        request: &ExternalTriggerAdmissionRequest,
        reason: TriggerRefusalReason,
    ) -> AppResult<ExternalAdmissionOutcome> {
        self.note_refusal(request, reason).await?;
        Ok(ExternalAdmissionOutcome::Refused(reason))
    }

    /// Logs, counts and records on the trigger a refusal or deferral.
    async fn note_refusal(
        &self,
        request: &ExternalTriggerAdmissionRequest,
        reason: TriggerRefusalReason,
    ) -> AppResult<()> {
        tracing::warn!(
            company_id = %request.company_id.as_uuid(),
            trigger_kind = request.trigger_kind.as_str(),
            trigger_id = %request.trigger_row_id,
            reason = reason.code(),
            "External trigger admission refused"
        );
        self.record_metric(request.trigger_kind, reason.code());
        if request.watcher_lease.is_none() {
            self.store
                .record_external_trigger_refusal(
                    request.company_id,
                    request.trigger_kind,
                    request.trigger_row_id,
                    reason.code(),
                )
                .await?;
        }
        Ok(())
    }

    fn record_metric(&self, kind: WorkflowTriggerKind, reason: &'static str) {
        if let Some(monitoring) = &self.monitoring {
            monitoring.increment_counter(
                "workflow_external_trigger_admission_refusals_total",
                1,
                &[("trigger_kind", kind.as_str()), ("reason", reason)],
            );
        }
    }
}

enum ExternalClassified {
    Admitted(RunId),
    Stale,
    NotFound,
    Refused(TriggerRefusalReason),
    Deferred(TriggerRefusalReason),
    RoleRefused(crate::entities::department::RoleAdmissionRefusal),
    Transient,
}

fn classify_external_result(result: AppResult<AdmissionResult>) -> ExternalClassified {
    match result {
        Ok(AdmissionResult::Created(run) | AdmissionResult::Replayed(run)) => {
            ExternalClassified::Admitted(run)
        }
        Ok(AdmissionResult::Stale) => ExternalClassified::Stale,
        Ok(AdmissionResult::Conflict) => {
            tracing::error!("External trigger admission key collided with a different admission");
            ExternalClassified::Refused(TriggerRefusalReason::KeyConflict)
        }
        Err(AppError::TriggerRateLimited) => {
            ExternalClassified::Deferred(TriggerRefusalReason::RateLimited)
        }
        Err(AppError::TriggerConcurrencyLimit | AppError::BudgetExhausted(_)) => {
            ExternalClassified::Deferred(TriggerRefusalReason::BudgetExceeded)
        }
        Err(AppError::RunQueueFull) => {
            ExternalClassified::Deferred(TriggerRefusalReason::QueueFull)
        }
        Err(AppError::BadRequest(_)) => {
            ExternalClassified::Refused(TriggerRefusalReason::SchemaMismatch)
        }
        Err(AppError::UnitArchived) => {
            ExternalClassified::Refused(TriggerRefusalReason::UnitArchived)
        }
        Err(AppError::RoomStepUnsupported) => {
            ExternalClassified::Refused(TriggerRefusalReason::RoomStepUnsupported)
        }
        Err(AppError::KnowledgeTrigger { .. }) => {
            ExternalClassified::Refused(TriggerRefusalReason::KnowledgeAboveCeiling)
        }
        Err(AppError::RequestAboveLevel { .. }) => {
            ExternalClassified::Refused(TriggerRefusalReason::RequestAboveLevel)
        }
        Err(AppError::ResourceOutsideUnit(refusal)) => {
            ExternalClassified::Refused(TriggerRefusalReason::ResourceOutsideUnit(refusal.code()))
        }
        Err(AppError::WorkflowRole(refusal)) => ExternalClassified::RoleRefused(refusal),
        Err(AppError::NotFound(_)) => ExternalClassified::NotFound,
        Err(_) => ExternalClassified::Transient,
    }
}

fn preflight_refusal_reason(preflight: ExternalTriggerPreflight) -> TriggerRefusalReason {
    match preflight {
        ExternalTriggerPreflight::Ready(_) => TriggerRefusalReason::Unavailable,
        ExternalTriggerPreflight::TriggerNotFound
        | ExternalTriggerPreflight::BindingUnavailable => TriggerRefusalReason::Unavailable,
        ExternalTriggerPreflight::TriggerPaused | ExternalTriggerPreflight::BindingPaused => {
            TriggerRefusalReason::BindingPaused
        }
        ExternalTriggerPreflight::UnitArchived => TriggerRefusalReason::UnitArchived,
        ExternalTriggerPreflight::ActorInactive => TriggerRefusalReason::ActorInactive,
    }
}

fn build_admit_request(
    request: &ExternalTriggerAdmissionRequest,
    context: ExternalTriggerContext,
) -> AppResult<AdmitWorkflowRequest> {
    let source = match request.trigger_kind {
        WorkflowTriggerKind::Webhook => TriggerSource::Webhook {
            trigger_id: WebhookTriggerId::new(request.trigger_row_id),
            delivery_id: WebhookDeliveryId::new(request.firing_id),
        },
        WorkflowTriggerKind::ChangeWatch => TriggerSource::ChangeWatch {
            watcher_id: ChangeWatcherId::new(request.trigger_row_id),
            poll_id: ChangeWatchPollId::new(request.firing_id),
        },
        WorkflowTriggerKind::Message
        | WorkflowTriggerKind::Schedule
        | WorkflowTriggerKind::MeetingCompleted => {
            return Err(AppError::BadRequest(
                "External trigger admission requires webhook or change_watch trigger kind".into(),
            ));
        }
    };
    let trigger = TriggerRef::new(
        request.company_id,
        TriggerId::new(request.firing_id),
        source,
    )
    .map_err(|error| AppError::BadRequest(error.to_string()))?;
    Ok(AdmitWorkflowRequest {
        selection: None,
        history_session: None,
        company_id: request.company_id,
        actor: context.run_as,
        association: context.association,
        trigger,
        correlation_id: request.correlation_id,
        binding_id: context.binding_id,
        idempotency_key: request.idempotency_key.clone(),
        input: request.input.clone(),
        rerun_of: None,
        delivery_policy: request.delivery_policy,
        expected_binding_revision: Some(context.binding_revision),
        admission_claim: Some(AdmissionClaim::ExternalTrigger(ExternalTriggerClaim {
            company: request.company_id,
            trigger_kind: request.trigger_kind,
            trigger_row_id: request.trigger_row_id,
            delivery_lease: request.delivery_lease,
            watcher_lease: request.watcher_lease.clone(),
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct StubAdmitter {
        responses: Mutex<Vec<AppResult<AdmissionResult>>>,
    }

    impl StubAdmitter {
        fn new(responses: Vec<AppResult<AdmissionResult>>) -> Self {
            Self {
                responses: Mutex::new(responses),
            }
        }
    }

    #[async_trait]
    impl WorkflowAdmitter for StubAdmitter {
        async fn admit(&self, _request: AdmitWorkflowRequest) -> AppResult<AdmissionResult> {
            self.responses.lock().unwrap().remove(0)
        }
    }

    struct StubStore {
        preflights: Mutex<Vec<AppResult<ExternalTriggerPreflight>>>,
        refusals: Mutex<Vec<(WorkflowTriggerKind, Uuid, &'static str)>>,
    }

    impl StubStore {
        fn new(preflights: Vec<AppResult<ExternalTriggerPreflight>>) -> Self {
            Self {
                preflights: Mutex::new(preflights),
                refusals: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl ExternalTriggerAdmissionStore for StubStore {
        async fn inspect_external_trigger(
            &self,
            _company: CompanyId,
            _kind: WorkflowTriggerKind,
            _trigger_row_id: Uuid,
        ) -> AppResult<ExternalTriggerPreflight> {
            self.preflights.lock().unwrap().remove(0)
        }

        async fn record_external_trigger_refusal(
            &self,
            _company: CompanyId,
            kind: WorkflowTriggerKind,
            trigger_row_id: Uuid,
            refusal_code: &'static str,
        ) -> AppResult<()> {
            self.refusals
                .lock()
                .unwrap()
                .push((kind, trigger_row_id, refusal_code));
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

    struct SandboxBlockedPolicy;

    #[async_trait]
    impl CompanyExecutionPolicy for SandboxBlockedPolicy {
        async fn allows_external_triggers(&self, _company: CompanyId) -> AppResult<bool> {
            Ok(false)
        }
    }

    fn sample_request(kind: WorkflowTriggerKind) -> ExternalTriggerAdmissionRequest {
        ExternalTriggerAdmissionRequest {
            company_id: CompanyId::new(Uuid::new_v4()),
            trigger_kind: kind,
            trigger_row_id: Uuid::new_v4(),
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse("evt-1").unwrap(),
            correlation_id: CorrelationId::new(),
            input: serde_json::json!({"ok": true}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        }
    }

    fn ready_context() -> ExternalTriggerContext {
        ExternalTriggerContext {
            binding_id: WorkflowBindingId::new(Uuid::new_v4()),
            binding_revision: BindingRevision::new(1).unwrap(),
            run_as: WorkflowActor::authenticated(Uuid::new_v4()).unwrap(),
            association: RelatedAssociation::Company,
            max_runs_per_minute: 60,
        }
    }

    #[tokio::test]
    async fn trigger_admission_spine_unit_sandbox_policy_blocks_before_preflight() {
        let store = Arc::new(StubStore::new(vec![]));
        let service = TriggerAdmissionService::new(StubAdmitter::new(vec![]), store.clone())
            .with_policy(SandboxBlockedPolicy);
        let req = sample_request(WorkflowTriggerKind::Webhook);
        let row_id = req.trigger_row_id;
        let outcome = service.admit_external(req).await.unwrap();
        assert_eq!(
            outcome,
            ExternalAdmissionOutcome::Refused(TriggerRefusalReason::SandboxBlocked)
        );
        assert_eq!(
            store.refusals.lock().unwrap().as_slice(),
            &[(WorkflowTriggerKind::Webhook, row_id, "sandbox_blocked")]
        );
    }

    #[tokio::test]
    async fn trigger_admission_spine_unit_propagates_db_errors_without_collapsing() {
        let store = StubStore::new(vec![Err(AppError::Database("connection lost".into()))]);
        let service = TriggerAdmissionService::new(StubAdmitter::new(vec![]), store);
        let err = service
            .admit_external(sample_request(WorkflowTriggerKind::ChangeWatch))
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Database(_)));
    }

    #[tokio::test]
    async fn trigger_admission_spine_unit_maps_rate_limit_concurrency_schema_and_race_refusals() {
        for (admit_res, reinspect, expected_reason, expected_code) in [
            (
                Err(AppError::TriggerRateLimited),
                None,
                TriggerRefusalReason::RateLimited,
                "rate_limited",
            ),
            (
                Err(AppError::TriggerConcurrencyLimit),
                None,
                TriggerRefusalReason::BudgetExceeded,
                "budget_exceeded",
            ),
            (
                Err(AppError::RunQueueFull),
                None,
                TriggerRefusalReason::QueueFull,
                "queue_full",
            ),
            (
                Err(AppError::BadRequest("schema failed".into())),
                None,
                TriggerRefusalReason::SchemaMismatch,
                "schema_mismatch",
            ),
            (
                Err(AppError::NotFound("gone".into())),
                Some(ExternalTriggerPreflight::ActorInactive),
                TriggerRefusalReason::ActorInactive,
                "actor_inactive",
            ),
            (
                Err(AppError::NotFound("paused".into())),
                Some(ExternalTriggerPreflight::BindingPaused),
                TriggerRefusalReason::BindingPaused,
                "binding_paused",
            ),
        ] {
            let mut preflights = vec![Ok(ExternalTriggerPreflight::Ready(ready_context()))];
            if let Some(second) = reinspect {
                preflights.push(Ok(second));
            }
            let store = Arc::new(StubStore::new(preflights));
            let service =
                TriggerAdmissionService::new(StubAdmitter::new(vec![admit_res]), store.clone());
            let req = sample_request(WorkflowTriggerKind::Webhook);
            let row_id = req.trigger_row_id;
            let outcome = service.admit_external(req).await.unwrap();
            // Finding 03 #3: rate and capacity limits defer; everything else refuses.
            let expected = match expected_reason {
                TriggerRefusalReason::RateLimited
                | TriggerRefusalReason::BudgetExceeded
                | TriggerRefusalReason::QueueFull => {
                    ExternalAdmissionOutcome::Deferred(expected_reason)
                }
                _ => ExternalAdmissionOutcome::Refused(expected_reason),
            };
            assert_eq!(outcome, expected);
            assert_eq!(
                store.refusals.lock().unwrap().as_slice(),
                &[(WorkflowTriggerKind::Webhook, row_id, expected_code)]
            );
        }
    }
}

#[async_trait]
impl<A, S, P> crate::application::meetings::publication::MeetingWorkflowAdmission
    for TriggerAdmissionService<A, S, P>
where
    A: WorkflowAdmitter,
    S: ExternalTriggerAdmissionStore,
    P: CompanyExecutionPolicy,
{
    async fn admit_meeting_selection(
        &self,
        selection: &crate::application::meetings::publication::BindingSelection,
        policy: &dyn crate::application::meetings::ports::MeetingEgressPolicy,
    ) -> AppResult<crate::application::meetings::publication::BindingOutcome> {
        self.admit_meeting(selection, policy).await
    }
}

impl<A, S, P> TriggerAdmissionService<A, S, P>
where
    A: WorkflowAdmitter,
    S: ExternalTriggerAdmissionStore,
    P: CompanyExecutionPolicy,
{
    pub async fn admit_meeting(
        &self,
        selection: &crate::application::meetings::publication::BindingSelection,
        policy: &dyn crate::application::meetings::ports::MeetingEgressPolicy,
    ) -> AppResult<crate::application::meetings::publication::BindingOutcome> {
        use crate::{
            application::meetings::{ports::MeetingEffect, publication::BindingOutcome},
            entities::{address::AddressTarget, message::CanonicalMessageId},
        };
        let company = selection.claim.meeting.company;
        let meeting = selection.claim.meeting.session;
        let generation = selection.claim.generation;
        let trigger = TriggerRef::new(
            company,
            TriggerId::new(selection.message),
            TriggerSource::MeetingCompleted {
                meeting_id: meeting,
                generation,
                message_id: CanonicalMessageId::new(selection.message),
            },
        )
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let request = AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: company,
            actor: WorkflowActor::authenticated(selection.run_as)?,
            association: RelatedAssociation::Thread {
                target: AddressTarget::Desk(selection.channel),
                thread_id: super::RelatedThreadId::new(selection.thread),
            },
            trigger,
            correlation_id: CorrelationId::new(),
            binding_id: selection.binding,
            idempotency_key: IdempotencyKey::parse(format!(
                "meeting.completed:{}:{}",
                meeting.as_uuid(),
                selection.binding.as_uuid()
            ))?,
            input: serde_json::json!({"meeting_session_id":meeting.as_uuid(),"publication_generation":generation}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: Some(selection.revision),
            admission_claim: Some(AdmissionClaim::Meeting(Box::new(selection.clone()))),
        };
        match policy.allows(company, MeetingEffect::PublishWorkflow).await {
            Ok(true) => {}
            Ok(false) => return Ok(BindingOutcome::Refused("meeting_policy_denied")),
            Err(_) => return Ok(BindingOutcome::Retry("meeting_policy_unavailable")),
        }
        Ok(
            match classify_external_result(self.admitter.admit(request).await) {
                ExternalClassified::Admitted(run) => {
                    if let Some(admitted) = &self.admitted {
                        admitted.notify_waiters();
                    }
                    BindingOutcome::Admitted(run)
                }
                ExternalClassified::Stale | ExternalClassified::NotFound => {
                    BindingOutcome::Refused("meeting_binding_stale")
                }
                ExternalClassified::Refused(reason) => BindingOutcome::Refused(reason.code()),
                ExternalClassified::RoleRefused(reason) => {
                    BindingOutcome::Refused(reason.kind.code())
                }
                ExternalClassified::Deferred(reason) => BindingOutcome::Retry(reason.code()),
                ExternalClassified::Transient => BindingOutcome::Retry("meeting_admission_retry"),
            },
        )
    }
}
