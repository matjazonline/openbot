//! Fully constructed workers; main retains and joins every spawned loop.
use super::*;
pub struct ApplicationWorkers {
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
    Ok(ApplicationWorkers {
        attribution: f.attribution.clone(),
        workflow: c.workflow,
        inbound_events: c.inbound,
        notifications,
        deliveries,
        reconcile,
        smtp,
    })
}
