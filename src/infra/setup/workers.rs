//! Fully constructed workers; main retains and joins every spawned loop.
use super::*;
use crate::application::meetings::{MeetingRuntime, webhook::MeetingWebhookWorker};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub struct ApplicationWorkers {
    pub meeting_runtime: Option<Arc<MeetingRuntime>>,
    pub meetings: Arc<MeetingWebhookWorker>,
    pub meeting_operations: MeetingOperationsMonitor,
    pub attribution: Option<Arc<crate::adapters::http::attribution::Bridge>>,
    pub workflow: Arc<crate::infra::workflow::WorkflowEngine>,
    pub inbound_events: Arc<InboundEventWorker>,
    pub notifications: Arc<NotificationWorker>,
    pub deliveries: Arc<crate::services::delivery_worker::DeliveryWorker>,
    /// Settles chat parts left in `outcome_unknown` (finding 01 #6).
    pub reconcile: Arc<crate::transport::chat_kit::ChatReconcileWorker>,
    pub smtp: Arc<crate::adapters::smtp::SmtpServer>,
}
pub(super) struct Components {
    pub(super) meetings: Arc<crate::application::meetings::MeetingServices>,
    pub(super) workflow: Arc<crate::infra::workflow::WorkflowEngine>,
    pub(super) threads: Arc<ThreadUseCases>,
    pub(super) composer: DeliveryComposer,
    pub(super) transports: Arc<TransportRegistry>,
    pub(super) inbound: Arc<InboundEventWorker>,
    pub(super) reconcile_probers: Vec<Arc<dyn crate::transport::chat_kit::UnknownPartProber>>,
    pub(super) delivery_wakeups: Arc<tokio::sync::Notify>,
}
pub(super) fn build(
    f: &foundation::Foundation,
    c: Components,
) -> anyhow::Result<ApplicationWorkers> {
    let notifications = Arc::new(NotificationWorker::new(
        f.persistence.clone(),
        c.composer,
        f.config.notification_settings(),
        f.monitoring.clone(),
    ));
    let deliveries = Arc::new(
        crate::services::delivery_worker::DeliveryWorker::new(f.persistence.clone(), c.transports)
            .with_wakeups(c.delivery_wakeups)
            .with_monitoring(f.monitoring.clone()),
    );
    let reconcile = Arc::new(crate::transport::chat_kit::ChatReconcileWorker::new(
        f.persistence.clone(),
        f.persistence.clone(),
        c.reconcile_probers,
    ));
    let smtp = Arc::new(
        crate::adapters::smtp::SmtpServer::new(c.threads, f.config.clone(), f.scanner.clone())
            .with_file_storage(f.storage.clone())
            .with_monitoring(f.monitoring.clone()),
    );
    let meetings = compose_meeting_worker(f.persistence.clone(), &c.meetings);
    Ok(ApplicationWorkers {
        meeting_runtime: c.meetings.runtime.clone(),
        meetings,
        meeting_operations: MeetingOperationsMonitor::new(
            f.persistence.clone(),
            f.monitoring.clone(),
        ),
        attribution: f.attribution.clone(),
        workflow: c.workflow,
        inbound_events: c.inbound,
        notifications,
        deliveries,
        reconcile,
        smtp,
    })
}

pub fn spawn_meeting_workers(
    lifecycle: Arc<MeetingWebhookWorker>,
    runtime: Option<Arc<MeetingRuntime>>,
    operations: MeetingOperationsMonitor,
    stop: &CancellationToken,
) -> Vec<(&'static str, JoinHandle<()>)> {
    let mut workers = vec![
        (
            "meeting lifecycle",
            tokio::spawn(lifecycle.run(stop.clone())),
        ),
        (
            "meeting operations",
            tokio::spawn(operations.run(stop.clone())),
        ),
    ];
    let Some(meetings) = runtime else {
        return workers;
    };
    let erasure = meetings.erasure.clone();
    let erasure_stop = stop.clone();
    workers.push((
        "meeting erasure",
        tokio::spawn(async move { erasure.run(erasure_stop).await }),
    ));
    if let Some(publication) = meetings.publication.clone() {
        let stop = stop.clone();
        workers.push((
            "meeting publication",
            tokio::spawn(async move { publication.run(stop).await }),
        ));
    }
    if let Some(media) = meetings.media.clone() {
        let stop = stop.clone();
        workers.push((
            "meeting media",
            tokio::spawn(async move { media.run(stop).await }),
        ));
    }
    if let Some(cleanup) = meetings.export_cleanup.clone() {
        let stop = stop.clone();
        workers.push((
            "meeting export cleanup",
            tokio::spawn(async move { cleanup.run(stop).await }),
        ));
    }
    workers.extend([
        (
            "meeting dispatch",
            tokio::spawn(meetings.dispatch.clone().run(stop.clone())),
        ),
        (
            "meeting calendars",
            tokio::spawn(meetings.calendar.clone().run(stop.clone())),
        ),
        (
            "meeting recordings",
            tokio::spawn(meetings.recordings.clone().run(stop.clone())),
        ),
    ]);
    workers
}
