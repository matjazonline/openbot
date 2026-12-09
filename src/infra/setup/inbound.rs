//! The inbox is a route producer; the claiming worker belongs to process supervision.
use super::*;
pub(super) struct Inbound {
    pub(super) worker: Arc<InboundEventWorker>,
    pub(super) inbox: Arc<MonitoredInboundEventInbox>,
    pub(super) wakeups: InboundEventWakeups,
}
pub(super) fn build(
    f: &foundation::Foundation,
    clients: &clients::Clients,
    threads: Arc<ThreadUseCases>,
    workflow: &crate::infra::workflow::WorkflowEngine,
    whatsapp_client: crate::adapters::protocols::whatsapp::WhatsAppCloudClient,
) -> anyhow::Result<Inbound> {
    // Registered for every deployment because a tenant may connect its account after startup.
    let decoders = InboundEventDecoderRegistry::new()
        .register(Arc::new(ResendApiInboundDecoder::new(
            clients.resend.clone(),
            f.config.clone(),
            threads.clone(),
            f.storage.clone(),
            f.scanner.clone(),
        )))
        .map_err(|error| anyhow::anyhow!("Could not register the Resend inbound decoder: {error}"))?
        .register(Arc::new(
            crate::adapters::protocols::slack::SlackInboundDecoder::new(
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                threads.clone(),
            ),
        ))
        .map_err(|error| anyhow::anyhow!("Could not register the Slack inbound decoder: {error}"))?
        .register(Arc::new(
            crate::adapters::protocols::teams::TeamsInboundDecoder::new(
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                threads.clone(),
            ),
        ))
        .map_err(|error| anyhow::anyhow!("Could not register the Teams inbound decoder: {error}"))?
        .register(Arc::new(
            crate::adapters::protocols::whatsapp::WhatsAppInboundDecoder::new(
                whatsapp_client,
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.storage.clone(),
                threads,
            ),
        ))
        .map_err(|error| {
            anyhow::anyhow!("Could not register the WhatsApp inbound decoder: {error}")
        })?;
    let wakeups = InboundEventWakeups::new();
    let interactive_callbacks = Arc::new(
        crate::transport::chat_kit::InteractiveCallbackRouter::new(f.persistence.clone()),
    );
    let worker = Arc::new(
        InboundEventWorker::new(
            f.persistence.clone(),
            f.persistence.clone(),
            Arc::new(decoders),
            wakeups.clone(),
        )
        .with_interactive_callbacks(interactive_callbacks)
        .with_monitoring(f.monitoring.clone())
        .with_intent_wakeups(workflow.intent_wakeups.clone()),
    );
    let inbox = Arc::new(MonitoredInboundEventInbox::new(
        f.persistence.clone(),
        f.monitoring.clone(),
    ));
    Ok(Inbound {
        worker,
        inbox,
        wakeups,
    })
}
