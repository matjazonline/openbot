//! Supervised worker for authenticated provider events.
//!
//! Claims are global, execution is bounded, and scheduling caps both company and installation
//! concurrency. Decode and canonical commit run inside the lease supervisor as the real future,
//! so lease loss or shutdown drops that future before this task returns.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    sync::Arc,
    time::{Duration, Instant as StdInstant},
};

use chrono::Utc;
use tokio::{
    sync::broadcast,
    task::JoinSet,
    time::{Instant, sleep_until},
};
use tracing::{info, warn};

use crate::{
    app_error::AppError,
    application::meetings::dispatch::{MeetingChatCommander, MeetingChatDisposition},
    application::workflow::work_limits::{WorkLimitReader, WorkLimits},
    domain::monitoring::MonitoringService,
    entities::transport::{
        InboundEventErrorClass, InboundEventId, InboundEventIgnoreReason, InboundEventStatus,
        InstallationId,
    },
    transport::{
        ClaimedInboundEvent, ExecutionLease, INBOUND_EVENT_CLAIM_BATCH,
        INBOUND_EVENT_LEASE_SECONDS, InboundEventDecodeOutcome, InboundEventDecoderRegistry,
        InboundEventFailure, InboundEventQueue, InboundEventRecord, InboundEventTransition,
        InboundFailureDetail, InboundMessageCommitter, InboundRetentionPolicy, WorkerId,
        chat_kit::{
            InteractiveCallbackExecution, InteractiveCallbackRouter, InteractiveHintResponder,
        },
    },
};

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const ERROR_BACKOFF: Duration = Duration::from_secs(5);
const RECONCILE_INTERVAL: Duration = Duration::from_secs(30);
const RETENTION_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Events one process handles at once. A company gets at most
/// [`WorkLimit::InboundEvents`](crate::application::workflow::work_limits::WorkLimit) of them.
pub const WORKER_CONCURRENCY: usize = 4;
const EVENT_LEASE: Duration = Duration::from_secs(INBOUND_EVENT_LEASE_SECONDS as u64);
const EVENT_DEADLINE: Duration = Duration::from_secs(90);
const _: () = assert!(EVENT_DEADLINE.as_secs() < EVENT_LEASE.as_secs());

/// A local latency hint for a producer. Correctness never depends on it: every worker polls and
/// reconciles durable rows at startup and on a timer.
#[derive(Clone)]
pub struct InboundEventWakeups {
    sender: broadcast::Sender<()>,
}

impl InboundEventWakeups {
    pub fn new() -> Self {
        Self {
            sender: broadcast::channel(64).0,
        }
    }

    pub fn notify(&self) {
        let _ = self.sender.send(());
    }

    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.sender.subscribe()
    }
}

impl Default for InboundEventWakeups {
    fn default() -> Self {
        Self::new()
    }
}

pub struct InboundEventWorker {
    queue: Arc<dyn InboundEventQueue>,
    committer: Arc<dyn InboundMessageCommitter>,
    decoders: Arc<InboundEventDecoderRegistry>,
    meeting_commands: Option<Arc<dyn MeetingChatCommander>>,
    interactive_callbacks: Option<Arc<InteractiveCallbackRouter>>,
    interactive_hint_responder: Option<Arc<dyn InteractiveHintResponder>>,
    monitoring: Option<Arc<dyn MonitoringService>>,
    wakeups: InboundEventWakeups,
    /// Woken after a commit wrote workflow admission intents (p08 D1.4.8) or settled a decision.
    intent_wakeups: Option<Arc<tokio::sync::Notify>>,
    /// Woken after an interactive callback enqueued card-refresh deliveries.
    delivery_wakeups: Option<Arc<tokio::sync::Notify>>,
    limits: Arc<dyn WorkLimitReader>,
    worker_id: WorkerId,
}

impl InboundEventWorker {
    pub fn new(
        queue: Arc<dyn InboundEventQueue>,
        committer: Arc<dyn InboundMessageCommitter>,
        decoders: Arc<InboundEventDecoderRegistry>,
        wakeups: InboundEventWakeups,
    ) -> Self {
        Self {
            queue,
            committer,
            decoders,
            meeting_commands: None,
            interactive_callbacks: None,
            interactive_hint_responder: None,
            monitoring: None,
            wakeups,
            intent_wakeups: None,
            delivery_wakeups: None,
            limits: Arc::new(WorkLimits::default()),
            worker_id: WorkerId::random(),
        }
    }

    /// Apply each company's own limit instead of the defaults.
    pub fn with_limits(mut self, limits: Arc<dyn WorkLimitReader>) -> Self {
        self.limits = limits;
        self
    }

    pub fn with_meeting_commands(mut self, commands: Arc<dyn MeetingChatCommander>) -> Self {
        self.meeting_commands = Some(commands);
        self
    }

    pub fn with_interactive_callbacks(mut self, router: Arc<InteractiveCallbackRouter>) -> Self {
        self.interactive_callbacks = Some(router);
        self
    }

    pub fn with_interactive_hint_responder(
        mut self,
        responder: Arc<dyn InteractiveHintResponder>,
    ) -> Self {
        self.interactive_hint_responder = Some(responder);
        self
    }

    pub fn with_monitoring(mut self, monitoring: Arc<dyn MonitoringService>) -> Self {
        self.monitoring = Some(monitoring);
        self
    }

    pub fn with_intent_wakeups(mut self, wakeups: Arc<tokio::sync::Notify>) -> Self {
        self.intent_wakeups = Some(wakeups);
        self
    }

    pub fn with_delivery_wakeups(mut self, wakeups: Arc<tokio::sync::Notify>) -> Self {
        self.delivery_wakeups = Some(wakeups);
        self
    }

    pub const fn worker_id(&self) -> WorkerId {
        self.worker_id
    }

    pub async fn run(self: Arc<Self>, mut shutdown: broadcast::Receiver<()>) {
        info!(
            worker_id = %self.worker_id,
            transports = ?self.decoders.registered().collect::<Vec<_>>(),
            "Starting the inbound event worker"
        );
        let mut wakeups = self.wakeups.subscribe();
        let mut next_reconcile = Instant::now();
        let mut next_retention = Instant::now();

        loop {
            if Instant::now() >= next_reconcile {
                self.reconcile().await;
                next_reconcile = Instant::now() + RECONCILE_INTERVAL;
            }
            if Instant::now() >= next_retention {
                self.retain().await;
                next_retention = Instant::now() + RETENTION_INTERVAL;
            }

            let claimed = match self.claim().await {
                Ok(claimed) => claimed,
                Err(_) => {
                    warn!("The inbound event loop could not claim work");
                    if wait_for_next(ERROR_BACKOFF, &mut wakeups, &mut shutdown).await {
                        return;
                    }
                    continue;
                }
            };
            if claimed.is_empty() {
                if wait_for_next(POLL_INTERVAL, &mut wakeups, &mut shutdown).await {
                    return;
                }
                continue;
            }
            if self.process_batch(claimed, shutdown.resubscribe()).await {
                return;
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn drain_once(
        self: &Arc<Self>,
        shutdown: broadcast::Receiver<()>,
    ) -> Result<usize, AppError> {
        let claimed = self.claim().await?;
        let count = claimed.len();
        if count > 0 {
            let _ = self.process_batch(claimed, shutdown).await;
        }
        Ok(count)
    }

    async fn claim(&self) -> Result<Vec<ClaimedInboundEvent>, AppError> {
        let claimed = self
            .queue
            .claim_inbound_events(self.worker_id, EVENT_LEASE, INBOUND_EVENT_CLAIM_BATCH)
            .await?;
        if !claimed.is_empty()
            && let Some(monitoring) = self.monitoring.as_ref()
        {
            monitoring.increment_counter("inbound_events_claimed_total", claimed.len() as u64, &[]);
        }
        Ok(fair_order(claimed))
    }

    /// How many of its events each company in the batch may have active. A failed read never
    /// stops the batch, whose events are already claimed: it gives every company one.
    async fn company_shares(&self, claimed: &[ClaimedInboundEvent]) -> CompanyShares {
        let mut companies: Vec<_> = claimed
            .iter()
            .map(|event| event.record.company_id)
            .collect();
        companies.sort_unstable();
        companies.dedup();
        match self.limits.work_limits(&companies).await {
            Ok(limits) => CompanyShares(
                limits
                    .into_iter()
                    .map(|(company, limits)| (company, usize::from(limits.inbound_events)))
                    .collect(),
            ),
            Err(_) => {
                warn!("Could not read the inbound event limits; each company gets one at a time");
                CompanyShares::default()
            }
        }
    }

    /// Run a batch with one active event per installation and each company within its share.
    async fn process_batch(
        self: &Arc<Self>,
        claimed: Vec<ClaimedInboundEvent>,
        mut shutdown: broadcast::Receiver<()>,
    ) -> bool {
        let shares = self.company_shares(&claimed).await;
        let mut waiting: VecDeque<_> = claimed.into();
        let mut running = JoinSet::new();
        let mut active_scopes = HashSet::new();
        let mut active_companies = HashMap::<uuid::Uuid, usize>::new();

        loop {
            while running.len() < WORKER_CONCURRENCY {
                let Some(event) =
                    next_schedulable(&mut waiting, &active_scopes, &active_companies, &shares)
                else {
                    break;
                };
                let scope = event_scope(&event);
                active_scopes.insert(scope);
                *active_companies.entry(scope.0).or_default() += 1;
                let worker = Arc::clone(self);
                let event_shutdown = shutdown.resubscribe();
                running.spawn(async move {
                    worker.process_claimed(event, event_shutdown).await;
                    scope
                });
            }

            if running.is_empty() {
                return false;
            }
            tokio::select! {
                _ = shutdown.recv() => {
                    // Every child also observes this broadcast. `shutdown` is the bounded join:
                    // it aborts any child that has not yet returned and awaits its cancellation.
                    running.shutdown().await;
                    return true;
                }
                joined = running.join_next() => {
                    if let Some(Ok(scope)) = joined {
                        active_scopes.remove(&scope);
                        if let Some(count) = active_companies.get_mut(&scope.0) {
                            *count -= 1;
                            if *count == 0 {
                                active_companies.remove(&scope.0);
                            }
                        }
                    }
                }
            }
        }
    }

    async fn process_claimed(
        &self,
        claimed: ClaimedInboundEvent,
        mut shutdown: broadcast::Receiver<()>,
    ) {
        let started = StdInstant::now();
        let mut lease = claimed.lease;
        let work = self.decode_and_commit(&claimed.record, lease);
        let outcome = supervise_event_lease(&mut lease, self.queue.as_ref(), work, async move {
            let _ = shutdown.recv().await;
        })
        .await;

        match outcome {
            SupervisedEvent::Completed(result) => self.settle(&claimed, result).await,
            SupervisedEvent::Deadline => {
                self.fail_retryable(
                    &claimed,
                    lease,
                    InboundEventErrorClass::Deadline,
                    "Inbound event processing exceeded its deadline",
                )
                .await;
            }
            SupervisedEvent::LeaseLost => self.record_lease_lost(&claimed, "renewal_refused"),
            SupervisedEvent::RenewalFailed => warn!(
                event_id = %claimed.record.id,
                installation_id = ?claimed.record.installation_id,
                correlation_id = %claimed.record.correlation_id,
                "Could not renew an inbound event lease; its reaper owns recovery"
            ),
            SupervisedEvent::Shutdown => info!(
                event_id = %claimed.record.id,
                "Cancelled inbound event work during shutdown; its short lease will recover it"
            ),
        }
        if let Some(monitoring) = self.monitoring.as_ref() {
            monitoring.record_histogram(
                "inbound_event_processing_duration_ms",
                started.elapsed().as_secs_f64() * 1_000.0,
                &[("transport", claimed.record.transport.as_str())],
            );
        }
    }

    async fn decode_and_commit(
        &self,
        event: &InboundEventRecord,
        fence: ExecutionLease<InboundEventId>,
    ) -> WorkResult {
        let Some(decoder) = self.decoders.get(event.transport) else {
            return WorkResult::Terminal(
                InboundEventErrorClass::UnsupportedTransport,
                "No decoder is registered for this transport".into(),
            );
        };
        match decoder.decode(event).await {
            InboundEventDecodeOutcome::Ignore(reason) => WorkResult::Ignore(reason),
            InboundEventDecodeOutcome::Retry { class, detail } => {
                WorkResult::Retry(class, detail.into_string())
            }
            InboundEventDecodeOutcome::Terminal { class, detail } => {
                WorkResult::Terminal(class, detail.into_string())
            }
            InboundEventDecodeOutcome::InteractiveCallback(callback) => {
                if let Err(detail) = validate_interactive_callback(event, &callback) {
                    return WorkResult::Terminal(InboundEventErrorClass::InvalidPayload, detail);
                }
                let Some(router) = &self.interactive_callbacks else {
                    return WorkResult::Terminal(
                        InboundEventErrorClass::UnsupportedTransport,
                        "No interactive callback router is configured for this worker".into(),
                    );
                };
                match router
                    .process_claimed(&callback, event.installation_id, &fence)
                    .await
                {
                    Ok(InteractiveCallbackExecution::Completed(outcome)) => {
                        if let Some(notice) = outcome.clicker_notice()
                            && let Some(responder) = &self.interactive_hint_responder
                            && let Err(error) = responder
                                .send_clicker_notice(event, &callback, notice)
                                .await
                        {
                            warn!(
                                event_id = %event.id,
                                transport = event.transport.as_str(),
                                error = %error,
                                "Failed to deliver the notice to the person who clicked"
                            );
                        }
                        if outcome.wakes_workflow()
                            && let Some(wakeups) = &self.intent_wakeups
                        {
                            wakeups.notify_one();
                        }
                        if outcome.refresh_enqueued() > 0
                            && let Some(wakeups) = &self.delivery_wakeups
                        {
                            wakeups.notify_one();
                        }
                        WorkResult::Committed
                    }
                    Ok(InteractiveCallbackExecution::LeaseLost) => WorkResult::LeaseLost,
                    Ok(InteractiveCallbackExecution::Retryable { class, detail }) => {
                        WorkResult::Retry(class, detail)
                    }
                    Err(error) => {
                        let (class, terminal) = classify_commit_error(&error);
                        if terminal {
                            WorkResult::Terminal(class, error.to_string())
                        } else {
                            WorkResult::Retry(class, error.to_string())
                        }
                    }
                }
            }
            InboundEventDecodeOutcome::MeetingCommand(command) => {
                let Some(handler) = &self.meeting_commands else {
                    return WorkResult::Ignore(InboundEventIgnoreReason::MeetingCommandRefused);
                };
                if command.binding.company_id != event.company_id
                    || command.binding.installation_id != event.installation_id
                    || command.binding.transport != event.transport
                    || command.author.transport() != event.transport
                {
                    return WorkResult::Ignore(InboundEventIgnoreReason::MeetingCommandRefused);
                }
                match handler.process(event, fence, *command).await {
                    Ok(MeetingChatDisposition::Replied) => {
                        if let Some(wakeups) = &self.delivery_wakeups {
                            wakeups.notify_one();
                        }
                        WorkResult::Committed
                    }
                    Ok(MeetingChatDisposition::Refused) => WorkResult::CommandRefused,
                    Ok(MeetingChatDisposition::LeaseLost) => WorkResult::LeaseLost,
                    Err(error) => {
                        let (class, _) = classify_commit_error(&error);
                        WorkResult::Retry(
                            class,
                            "Meeting command settlement could not complete.".into(),
                        )
                    }
                }
            }
            InboundEventDecodeOutcome::Message(request) => {
                let mut request = *request;
                if let Err(detail) = validate_commit_request(event, &request) {
                    return WorkResult::Terminal(InboundEventErrorClass::InvalidPayload, detail);
                }
                request.claimed_event = Some(fence);
                match self.committer.commit_inbound(request).await {
                    Ok(outcome) => {
                        if !outcome.disposition.is_duplicate()
                            && !outcome.intent_ids.is_empty()
                            && let Some(wakeups) = &self.intent_wakeups
                        {
                            wakeups.notify_one();
                        }
                        WorkResult::Committed
                    }
                    Err(error) => {
                        let (class, terminal) = classify_commit_error(&error);
                        if terminal {
                            WorkResult::Terminal(class, error.to_string())
                        } else {
                            WorkResult::Retry(class, error.to_string())
                        }
                    }
                }
            }
        }
    }

    async fn settle(&self, claimed: &ClaimedInboundEvent, result: WorkResult) {
        let transition = match result {
            // Canonical commit completed the event inside its own transaction. A second queue
            // completion here would create the crash window this inbox exists to remove.
            WorkResult::Committed => {
                self.record_transition(claimed, InboundEventStatus::Completed, None);
                return;
            }
            WorkResult::CommandRefused => {
                self.record_transition(claimed, InboundEventStatus::Ignored, None);
                return;
            }
            WorkResult::LeaseLost => {
                self.record_lease_lost(claimed, "callback_settlement_refused");
                return;
            }
            WorkResult::Ignore(reason) => {
                let outcome = self
                    .queue
                    .ignore_inbound_event(&claimed.lease, reason)
                    .await;
                if let Some(monitoring) = self.monitoring.as_ref() {
                    monitoring.increment_counter(
                        "inbound_events_ignored_total",
                        1,
                        &[
                            ("transport", claimed.record.transport.as_str()),
                            ("reason", reason.as_str()),
                        ],
                    );
                }
                outcome
            }
            WorkResult::Retry(class, detail) => {
                self.failure_transition(claimed, class, &detail, false)
                    .await
            }
            WorkResult::Terminal(class, detail) => {
                self.failure_transition(claimed, class, &detail, true).await
            }
        };
        match transition {
            Ok(InboundEventTransition::Applied(status)) => {
                self.record_transition(claimed, status, None)
            }
            Ok(InboundEventTransition::LeaseLost) => {
                self.record_lease_lost(claimed, "settlement_refused")
            }
            Err(_) => warn!(
                event_id = %claimed.record.id,
                correlation_id = %claimed.record.correlation_id,
                "Could not settle an inbound event; its lease reaper owns recovery"
            ),
        }
    }

    async fn fail_retryable(
        &self,
        claimed: &ClaimedInboundEvent,
        fence: ExecutionLease<InboundEventId>,
        class: InboundEventErrorClass,
        detail: &str,
    ) {
        let bounded = bounded_detail(detail);
        let transition = self
            .queue
            .retry_inbound_event(InboundEventFailure {
                fence: &fence,
                class,
                detail: bounded,
            })
            .await;
        match transition {
            Ok(InboundEventTransition::Applied(status)) => {
                self.record_transition(claimed, status, Some(class))
            }
            Ok(InboundEventTransition::LeaseLost) => {
                self.record_lease_lost(claimed, "deadline_settlement_refused")
            }
            Err(_) => {
                warn!(event_id = %claimed.record.id, "Could not retry an inbound event")
            }
        }
    }

    async fn failure_transition(
        &self,
        claimed: &ClaimedInboundEvent,
        class: InboundEventErrorClass,
        detail: &str,
        terminal: bool,
    ) -> Result<InboundEventTransition, AppError> {
        let failure = InboundEventFailure {
            fence: &claimed.lease,
            class,
            detail: bounded_detail(detail),
        };
        if terminal {
            self.queue.dead_letter_inbound_event(failure).await
        } else {
            self.queue.retry_inbound_event(failure).await
        }
    }

    fn record_transition(
        &self,
        claimed: &ClaimedInboundEvent,
        status: InboundEventStatus,
        class: Option<InboundEventErrorClass>,
    ) {
        let level_needs_attention = status == InboundEventStatus::DeadLetter;
        if level_needs_attention {
            warn!(
                event_id = %claimed.record.id,
                installation_id = ?claimed.record.installation_id,
                correlation_id = %claimed.record.correlation_id,
                transport = %claimed.record.transport,
                status = %status,
                error_class = ?class,
                "An inbound event needs operator attention"
            );
        }
        if let Some(monitoring) = self.monitoring.as_ref() {
            monitoring.increment_counter(
                "inbound_event_transitions_total",
                1,
                &[
                    ("transport", claimed.record.transport.as_str()),
                    ("status", status.as_str()),
                ],
            );
        }
    }

    fn record_lease_lost(&self, claimed: &ClaimedInboundEvent, phase: &'static str) {
        warn!(
            event_id = %claimed.record.id,
            installation_id = ?claimed.record.installation_id,
            correlation_id = %claimed.record.correlation_id,
            execution_id = %claimed.lease.execution,
            phase,
            "Lost an inbound event lease; active work was cancelled"
        );
        if let Some(monitoring) = self.monitoring.as_ref() {
            monitoring.increment_counter(
                "inbound_event_lease_lost_total",
                1,
                &[
                    ("transport", claimed.record.transport.as_str()),
                    ("phase", phase),
                ],
            );
        }
    }

    async fn reconcile(&self) {
        match self.queue.reap_expired_inbound_events().await {
            Ok(reaping) if reaping.leases_expired > 0 => warn!(
                leases_expired = reaping.leases_expired,
                "Recovered expired inbound event leases"
            ),
            Ok(_) => {}
            Err(_) => warn!("Could not reap expired inbound event leases"),
        }
        match self.queue.inbound_event_census().await {
            Ok(census) => {
                if let Some(monitoring) = self.monitoring.as_ref() {
                    monitoring.record_gauge(
                        "inbound_events_dead_letter",
                        census.dead_letter as f64,
                        &[],
                    );
                    monitoring.record_gauge(
                        "inbound_events_oldest_ready_age_seconds",
                        census.oldest_ready_age.map_or(0.0, |age| age.as_secs_f64()),
                        &[],
                    );
                }
            }
            Err(_) => warn!("Could not census the inbound event queue"),
        }
    }

    async fn retain(&self) {
        match self
            .queue
            .purge_inbound_events(InboundRetentionPolicy::default())
            .await
        {
            Ok(deleted)
                if deleted.completed_deleted > 0
                    || deleted.ignored_deleted > 0
                    || deleted.dead_letters_deleted > 0 =>
            {
                info!(
                    completed = deleted.completed_deleted,
                    ignored = deleted.ignored_deleted,
                    dead_letters = deleted.dead_letters_deleted,
                    "Purged retained inbound event payloads"
                );
            }
            Ok(_) => {}
            Err(_) => warn!("Could not purge retained inbound event payloads"),
        }
    }
}

#[derive(Debug)]
enum WorkResult {
    Committed,
    CommandRefused,
    LeaseLost,
    Ignore(InboundEventIgnoreReason),
    Retry(InboundEventErrorClass, String),
    Terminal(InboundEventErrorClass, String),
}

enum SupervisedEvent<T> {
    Completed(T),
    Deadline,
    Shutdown,
    LeaseLost,
    RenewalFailed,
}

async fn supervise_event_lease<T, Work, Shutdown>(
    lease: &mut ExecutionLease<InboundEventId>,
    queue: &dyn InboundEventQueue,
    work: Work,
    shutdown: Shutdown,
) -> SupervisedEvent<T>
where
    Work: Future<Output = T>,
    Shutdown: Future<Output = ()>,
{
    let heartbeat = (EVENT_LEASE / 3) * 4 / 5;
    let deadline = Instant::now() + EVENT_DEADLINE;
    let mut next_heartbeat = Instant::now() + heartbeat;
    tokio::pin!(work);
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => return SupervisedEvent::Shutdown,
            _ = sleep_until(deadline) => return SupervisedEvent::Deadline,
            result = &mut work => return SupervisedEvent::Completed(result),
            _ = sleep_until(next_heartbeat) => {}
        }

        let renewed_until =
            Utc::now() + chrono::Duration::from_std(EVENT_LEASE).expect("event lease fits chrono");
        let renewed = {
            let renewal = queue.renew_inbound_event_lease(lease, renewed_until);
            tokio::pin!(renewal);
            tokio::select! {
                biased;
                _ = &mut shutdown => return SupervisedEvent::Shutdown,
                _ = sleep_until(deadline) => return SupervisedEvent::Deadline,
                result = &mut work => return SupervisedEvent::Completed(result),
                result = &mut renewal => result,
            }
        };
        match renewed {
            Ok(true) => *lease = (*lease).renewed_until(renewed_until),
            Ok(false) => return SupervisedEvent::LeaseLost,
            Err(_) => return SupervisedEvent::RenewalFailed,
        }
        next_heartbeat = Instant::now() + heartbeat;
    }
}

async fn wait_for_next(
    pause: Duration,
    wakeups: &mut broadcast::Receiver<()>,
    shutdown: &mut broadcast::Receiver<()>,
) -> bool {
    tokio::select! {
        _ = shutdown.recv() => true,
        _ = wakeups.recv() => false,
        _ = tokio::time::sleep(pause) => false,
    }
}

type EventScope = (uuid::Uuid, Option<InstallationId>);

fn event_scope(event: &ClaimedInboundEvent) -> EventScope {
    (event.record.company_id, event.record.installation_id)
}

/// The events each company may have active at once in this process.
#[derive(Default)]
struct CompanyShares(HashMap<uuid::Uuid, usize>);

impl CompanyShares {
    /// Never every slot, whatever is stored, so another company's events always have one.
    fn of(&self, company: uuid::Uuid) -> usize {
        self.0
            .get(&company)
            .map_or(1, |share| (*share).clamp(1, WORKER_CONCURRENCY - 1))
    }
}

fn fair_order(claimed: Vec<ClaimedInboundEvent>) -> Vec<ClaimedInboundEvent> {
    let mut groups: Vec<(EventScope, VecDeque<ClaimedInboundEvent>)> = Vec::new();
    let mut positions: HashMap<EventScope, usize> = HashMap::new();
    for event in claimed {
        let scope = event_scope(&event);
        if let Some(position) = positions.get(&scope).copied() {
            groups[position].1.push_back(event);
        } else {
            positions.insert(scope, groups.len());
            groups.push((scope, VecDeque::from([event])));
        }
    }
    let mut ordered = Vec::new();
    loop {
        let before = ordered.len();
        for (_, group) in &mut groups {
            if let Some(event) = group.pop_front() {
                ordered.push(event);
            }
        }
        if ordered.len() == before {
            return ordered;
        }
    }
}

fn next_schedulable(
    waiting: &mut VecDeque<ClaimedInboundEvent>,
    active_scopes: &HashSet<EventScope>,
    active_companies: &HashMap<uuid::Uuid, usize>,
    shares: &CompanyShares,
) -> Option<ClaimedInboundEvent> {
    let position = waiting.iter().position(|event| {
        let scope = event_scope(event);
        !active_scopes.contains(&scope)
            && active_companies.get(&scope.0).copied().unwrap_or(0) < shares.of(scope.0)
    })?;
    waiting.remove(position)
}

fn validate_interactive_callback(
    event: &InboundEventRecord,
    callback: &crate::entities::transport::InteractiveCallback,
) -> Result<(), String> {
    if callback.company_id != event.company_id {
        return Err("The decoded callback belongs to a different company than its event".into());
    }
    if callback.actor_identity.transport() != event.transport {
        return Err("The decoded callback transport does not match its event".into());
    }
    if callback.installation_id != event.installation_id {
        return Err("The decoded callback installation does not match its event".into());
    }
    if event.transport.requires_installation() {
        if event.installation_id.is_none() {
            return Err(
                "An installed-transport callback event must carry an installation id".into(),
            );
        }
        if callback
            .actor_identity
            .namespace()
            .as_str()
            .trim()
            .is_empty()
        {
            return Err("An installed-transport callback actor must carry a namespace".into());
        }
    }
    Ok(())
}

fn validate_commit_request(
    event: &InboundEventRecord,
    request: &crate::transport::InboundCommitRequest,
) -> Result<(), String> {
    if request.claimed_event.is_some() {
        return Err("A decoder attempted to choose its own inbound event fence".into());
    }
    if request.company_id != event.company_id {
        return Err("The decoded message belongs to a different company than its event".into());
    }
    if request.envelope.correlation_id != event.correlation_id {
        return Err("The decoded message replaced its event correlation id".into());
    }
    if request.envelope.source.event_key.as_ref() != Some(&event.external_event_key) {
        return Err("The decoded message does not carry its event delivery key".into());
    }
    Ok(())
}

fn classify_commit_error(error: &AppError) -> (InboundEventErrorClass, bool) {
    match error {
        AppError::WorkflowRole(_)
        | AppError::ResourceOutsideUnit(_)
        | AppError::BudgetExhausted(_)
        | AppError::TriggerRateLimited
        | AppError::TriggerConcurrencyLimit
        | AppError::RunQueueFull
        | AppError::UnitArchived
        | AppError::UnitArchiveOpenWork { .. }
        | AppError::InteractiveUnsupported
        | AppError::RoomStepUnsupported
        | AppError::KnowledgeTrigger { .. }
        | AppError::KnowledgeRelease { .. }
        | AppError::RequestAboveLevel { .. }
        | AppError::Execution(_)
        | AppError::McpAuthentication
        | AppError::McpInteractionRequired
        | AppError::McpQuotaExceeded
        | AppError::BadRequest(_)
        | AppError::NativeMcpNotAdmitted
        | AppError::NotFound(_)
        | AppError::Forbidden(_)
        | AppError::Conflict(_) => (InboundEventErrorClass::Routing, true),
        AppError::Timeout(_) => (InboundEventErrorClass::Deadline, false),
        // Decoding again routes it again, against the settings that replaced the old ones.
        AppError::Superseded(_) => (InboundEventErrorClass::Superseded, false),
        AppError::Database(_)
        | AppError::WorkflowGuard(_)
        | AppError::DatabaseTimeout(_)
        | AppError::McpPreparationDeferred(_)
        | AppError::ProtectedAuthorityDeferred(_)
        | AppError::ServiceUnavailable(_)
        | AppError::Internal(_)
        | AppError::InvalidCredentials => (InboundEventErrorClass::Internal, false),
    }
}

fn bounded_detail(message: &str) -> InboundFailureDetail {
    let mut detail = message.to_string();
    while InboundFailureDetail::parse(detail.clone()).is_err() {
        let mut end = detail
            .len()
            .min(crate::transport::inbox::MAX_INBOUND_ERROR_DETAIL_BYTES);
        while !detail.is_char_boundary(end) {
            end -= 1;
        }
        detail.truncate(end);
        if detail.is_empty() {
            detail.push_str("Unclassified inbound event failure");
        }
    }
    InboundFailureDetail::parse(detail).expect("detail was bounded above")
}

#[cfg(test)]
#[path = "inbound_event_worker_tests.rs"]
mod tests;
