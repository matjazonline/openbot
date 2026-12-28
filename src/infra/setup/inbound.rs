//! The inbox is a route producer; the claiming worker belongs to process supervision.
use super::*;
pub(super) struct Inbound {
    pub(super) worker: Arc<InboundEventWorker>,
    pub(super) inbox: Arc<MonitoredInboundEventInbox>,
    pub(super) wakeups: InboundEventWakeups,
}
pub(super) struct ChatInboundDeps {
    pub(super) slack_config: Arc<crate::adapters::protocols::slack::SlackAppConfig>,
    pub(super) slack_api: crate::adapters::protocols::slack::SlackApiClient,
    pub(super) whatsapp_client: crate::adapters::protocols::whatsapp::WhatsAppCloudClient,
    pub(super) delivery_wakeups: Arc<tokio::sync::Notify>,
    pub(super) meeting_readiness: crate::application::meetings::dispatch::MeetingReadiness,
}

pub(super) fn build(
    f: &foundation::Foundation,
    clients: &clients::Clients,
    threads: Arc<ThreadUseCases>,
    workflow: &crate::infra::workflow::WorkflowEngine,
    chat: ChatInboundDeps,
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
                chat.slack_api.clone(),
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
                threads.clone(),
            ),
        ))
        .map_err(|error| anyhow::anyhow!("Could not register the Teams inbound decoder: {error}"))?
        .register(Arc::new(
            crate::adapters::protocols::whatsapp::WhatsAppInboundDecoder::new(
                chat.whatsapp_client,
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.persistence.clone(),
                f.storage.clone(),
                threads,
            )
            .with_window_store(f.persistence.clone()),
        ))
        .map_err(|error| {
            anyhow::anyhow!("Could not register the WhatsApp inbound decoder: {error}")
        })?;
    let wakeups = InboundEventWakeups::new();
    let interactive_callbacks = Arc::new(
        crate::transport::chat_kit::InteractiveCallbackRouter::new(f.persistence.clone()),
    );
    let hint_responder = Arc::new(
        crate::adapters::protocols::chat_kit::ChatInteractiveHintResponder::new(
            chat.slack_config,
            chat.slack_api,
            f.persistence.clone(),
        )
        .with_delivery_wakeups(chat.delivery_wakeups.clone()),
    );
    let worker = Arc::new(
        InboundEventWorker::new(
            f.persistence.clone(),
            f.persistence.clone(),
            Arc::new(decoders),
            wakeups.clone(),
        )
        .with_meeting_commands(Arc::new(
            crate::adapters::persistence::meetings::PostgresMeetingChat {
                persistence: f.persistence.as_ref().clone(),
                public_origin: url::Url::parse(&f.config.public_base_url())?,
                readiness: chat.meeting_readiness,
            },
        ))
        .with_interactive_callbacks(interactive_callbacks)
        .with_interactive_hint_responder(hint_responder)
        .with_delivery_wakeups(chat.delivery_wakeups)
        .with_monitoring(f.monitoring.clone())
        .with_limits(f.persistence.clone())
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
