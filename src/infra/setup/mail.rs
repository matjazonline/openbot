//! Renderer-first construction keeps thread ingress and the internal sender relay acyclic.
use super::*;
pub(super) struct Mail {
    pub(super) email: Arc<EmailRenderer>,
    pub(super) slack: Arc<crate::adapters::protocols::slack::SlackRenderer>,
    pub(super) teams: Arc<crate::adapters::protocols::teams::TeamsRenderer>,
    pub(super) whatsapp: Arc<crate::adapters::protocols::whatsapp::WhatsAppRenderer>,
    pub(super) renderers: Arc<TransportRenderers>,
    pub(super) composer: DeliveryComposer,
}
pub(super) fn build(f: &foundation::Foundation) -> anyhow::Result<Mail> {
    let email = Arc::new(EmailRenderer::new(&f.config.app_domain_name));
    // Card links are paths on this application, joined with its public origin (finding 02 #3).
    let slack = Arc::new(
        crate::adapters::protocols::slack::SlackRenderer::new()
            .with_public_origin(f.config.public_base_url()),
    );
    let teams = Arc::new(
        crate::adapters::protocols::teams::TeamsRenderer::new()
            .with_public_origin(f.config.public_base_url()),
    );
    let whatsapp = Arc::new(crate::adapters::protocols::whatsapp::WhatsAppRenderer::new());
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(email.clone())
            .map_err(|error| anyhow::anyhow!("Could not register the email renderer: {error}"))?
            .register(slack.clone())
            .map_err(|error| anyhow::anyhow!("Could not register the slack renderer: {error}"))?
            .register(teams.clone())
            .map_err(|error| anyhow::anyhow!("Could not register the teams renderer: {error}"))?
            .register(whatsapp.clone())
            .map_err(|error| {
                anyhow::anyhow!("Could not register the whatsapp renderer: {error}")
            })?,
    );
    let composer = DeliveryComposer::new(renderers.clone(), f.persistence.clone());
    Ok(Mail {
        email,
        slack,
        teams,
        whatsapp,
        renderers,
        composer,
    })
}
pub(super) fn workflow(
    f: &foundation::Foundation,
    clients: &clients::Clients,
    mail: &Mail,
    memory: Option<&crate::infra::memory_config::MemoryServiceConfig>,
    delivery_wakeups: Arc<tokio::sync::Notify>,
) -> anyhow::Result<Arc<crate::infra::workflow::WorkflowEngine>> {
    let engine = crate::infra::workflow::WorkflowEngine::new(
        (*f.persistence).clone(),
        crate::infra::workflow::WorkflowEngineSetup {
            meeting_storage: f.storage.clone().map(|storage| {
                Arc::new(crate::adapters::meetings::PrivateMeetingStorage(storage)) as _
            }),
            integrations: clients.integrations.clone(),
            config: &f.config,
            composer: mail.composer.clone(),
            mcp_client: clients.mcp.clone(),
            monitoring: f.monitoring.clone(),
            slots: crate::infra::workflow::worker_slots(
                std::env::var("WORKFLOW_WORKER_SLOTS").ok().as_deref(),
                crate::infra::db::max_connections(),
            )?,
            knowledge: f.knowledge.clone(),
            // No company HTTP connection may reach the memory service (phase 05 E5).
            http_destinations: match memory {
                Some(config) => crate::adapters::workflow_http::HttpDestinationPolicy::default()
                    .reserving(&config.base_url)?,
                None => crate::adapters::workflow_http::HttpDestinationPolicy::default(),
            },
            delivery_wakeups: Some(delivery_wakeups),
            card_app_catalog: Some(clients.card_app_catalog.clone()),
        },
    )?
    .with_jev_assets(Arc::new(
        crate::adapters::workflow_jev::JevAssetReader::new(
            (*f.persistence).clone(),
            f.storage.clone(),
        ),
    ));
    let engine = match memory {
        Some(config) => {
            let service = Arc::new(
                crate::adapters::memory_service::MemoryServiceHttp::new(config)?
                    .with_limits(f.persistence.clone()),
            );
            engine.with_memory(
                service.clone(),
                service,
                config.provisioner.credential_id(),
                config.background_in_flight,
            )
        }
        None => engine,
    };
    Ok(Arc::new(engine))
}
pub(super) fn threads(
    f: &foundation::Foundation,
    mail: &Mail,
    workflow: &crate::infra::workflow::WorkflowEngine,
) -> Arc<ThreadUseCases> {
    let p = &f.persistence;
    Arc::new(
        ThreadUseCases::new(
            ThreadStores {
                threads: p.clone(),
                channels: p.clone(),
                companies: p.clone(),
                participants: p.clone(),
            },
            InboundIngestPorts {
                committer: p.clone(),
                correlation: p.clone(),
                bindings: p.clone(),
                standalone_deliveries: p.clone(),
            },
            mail.renderers.clone(),
            f.config.thread_settings(),
        )
        .with_monitoring(f.monitoring.clone())
        .with_intent_wakeups(workflow.intent_wakeups.clone()),
    )
}
/// The delivery registry, and the chat engines the reconcile sweep probes with.
pub(super) struct Transports {
    pub registry: Arc<TransportRegistry>,
    pub probers: Vec<Arc<dyn crate::transport::chat_kit::UnknownPartProber>>,
}

pub(super) fn transports(
    f: &foundation::Foundation,
    clients: &clients::Clients,
    mail: &Mail,
    threads: Arc<ThreadUseCases>,
    slack_api: crate::adapters::protocols::slack::SlackApiClient,
    teams_client: crate::adapters::protocols::teams::TeamsBotConnectorClient,
    whatsapp_client: crate::adapters::protocols::whatsapp::WhatsAppCloudClient,
) -> anyhow::Result<Transports> {
    let rate_limiter = Arc::new(crate::transport::chat_kit::ChatRateLimiter::default());
    let slack_sender = Arc::new(crate::transport::chat_kit::ChatDeliveryEngine::new(
        crate::adapters::protocols::slack::SlackEgressClient::new(
            slack_api,
            f.persistence.clone(),
            f.persistence.clone(),
        ),
        rate_limiter.clone(),
    ));
    let teams_sender = Arc::new(crate::transport::chat_kit::ChatDeliveryEngine::new(
        crate::adapters::protocols::teams::TeamsEgressClient::new(
            teams_client,
            f.persistence.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
        ),
        rate_limiter.clone(),
    ));
    let whatsapp_sender = Arc::new(crate::transport::chat_kit::ChatDeliveryEngine::new(
        crate::adapters::protocols::whatsapp::WhatsAppEgressClient::new(
            whatsapp_client,
            f.persistence.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
        ),
        rate_limiter,
    ));
    // The reconcile sweep asks the same engines whether a part left `outcome_unknown` landed.
    let probers: Vec<Arc<dyn crate::transport::chat_kit::UnknownPartProber>> = vec![
        slack_sender.clone(),
        teams_sender.clone(),
        whatsapp_sender.clone(),
    ];
    let registry = Arc::new(
        TransportRegistry::new()
            .register(
                mail.email.clone(),
                Arc::new(EmailSender::new(
                    Arc::new(ResendApiCompanyTransports::new(
                        clients.resend.clone(),
                        f.mail_transport.clone(),
                    )),
                    threads,
                )),
            )
            .map_err(|error| anyhow::anyhow!("Could not register the email transport: {error}"))?
            .register(mail.slack.clone(), slack_sender)
            .map_err(|error| anyhow::anyhow!("Could not register the slack transport: {error}"))?
            .register(mail.teams.clone(), teams_sender)
            .map_err(|error| anyhow::anyhow!("Could not register the teams transport: {error}"))?
            .register(mail.whatsapp.clone(), whatsapp_sender)
            .map_err(|error| {
                anyhow::anyhow!("Could not register the whatsapp transport: {error}")
            })?,
    );
    Ok(Transports { registry, probers })
}
