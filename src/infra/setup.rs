use crate::{
    adapters::{
        http::{app_state::AppState, session::SessionAuthority},
        monitoring::{CompositeMonitor, InMemoryMonitor, TracingMonitor},
        protocols::email::{EmailRenderer, EmailSender, MailTransport, SmtpConfirmationSender},
        resend_api::{
            CompanyResendApiClients, ResendApiCompanyTransports, ResendApiInboundDecoder,
        },
        smtp::LettreMailTransport,
        storage::{FileStorage, gcs::GcsFileStorage},
    },
    domain::monitoring::MonitoringService,
    entities::runtime_metrics::MachineIdentity,
    infra::{
        argon2_password_hasher,
        config::{
            AppConfig, allow_unverified_email_without_smtp_from_env,
            smtp_allow_plaintext_local_from_env,
        },
        events::MailboxEvents,
        postgres_persistence,
    },
    services::{
        dashboard_snapshot::DashboardSnapshotService,
        database_query_health::DatabaseQueryHealthService,
        harness::TextClassifier,
        inbound_event_worker::{InboundEventWakeups, InboundEventWorker},
        notification_worker::NotificationWorker,
    },
    transport::{
        DeliveryComposer, InboundEventDecoderRegistry, MonitoredInboundEventInbox,
        TransportRegistry, TransportRenderers,
    },
    use_cases::{
        agent::AgentUseCases,
        builtin_agent_library::install_builtin_agent_library,
        channel::ChannelUseCases,
        company::CompanyUseCases,
        company_invite::CompanyInviteUseCases,
        company_resend_api::CompanyResendApiUseCases,
        schedule::ScheduleUseCases,
        skill::SkillUseCases,
        thread::{InboundIngestPorts, ThreadStores, ThreadUseCases},
        user::{EmailConfirmation, UserUseCases},
    },
};
use std::sync::Arc;
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

mod accounts;
mod clients;
mod foundation;
mod inbound;
mod mail;
mod workers;
#[cfg(test)]
pub(crate) use accounts::user_use_cases;
pub use workers::ApplicationWorkers;

pub struct Application {
    pub http: AppState,
    pub workers: ApplicationWorkers,
}

pub async fn init_app_state() -> anyhow::Result<Application> {
    let foundation = foundation::build(Arc::new(AppConfig::from_env())).await?;
    let memory = memory_service_startup(&foundation).await?;
    let clients = clients::build(&foundation, memory.as_ref())?;
    let mail = mail::build(&foundation)?;
    let delivery_wakeups = Arc::new(tokio::sync::Notify::new());
    let workflow = mail::workflow(
        &foundation,
        &clients,
        &mail,
        memory.as_ref(),
        delivery_wakeups.clone(),
    )?;
    let threads = mail::threads(&foundation, &mail, &workflow);
    let slack_config = Arc::new(crate::adapters::protocols::slack::SlackAppConfig::from_env(
        &foundation.config.app_domain_name,
    ));
    let chat_http_policy = match memory.as_ref() {
        Some(config) => crate::adapters::guarded_http::HttpDestinationPolicy::default()
            .reserving(&config.base_url)?,
        None => crate::adapters::guarded_http::HttpDestinationPolicy::default(),
    };
    let chat_http = crate::adapters::protocols::chat_kit::ChatHttpClient::new(chat_http_policy);
    let slack_api = crate::adapters::protocols::slack::SlackApiClient::new(
        chat_http.clone(),
        slack_config.api_origin.clone(),
    );
    let slack_state_codec = Arc::new(
        crate::adapters::protocols::slack::SlackOAuthStateCodec::new(&foundation.config.jwt_secret),
    );
    let slack_service = Arc::new(
        crate::adapters::protocols::slack::SlackInstallationService::new(
            slack_config.clone(),
            slack_api.clone(),
            (*slack_state_codec).clone(),
            foundation.persistence.clone(),
            foundation.persistence.clone(),
            foundation.persistence.clone(),
            foundation.persistence.clone(),
        ),
    );
    let teams_config = Arc::new(crate::adapters::protocols::teams::TeamsAppConfig::from_env(
        &foundation.config.app_domain_name,
    ));
    let teams_jwt_verifier = crate::adapters::protocols::teams::TeamsJwtVerifier::new(
        chat_http.clone(),
        teams_config.clone(),
    );
    let teams_client = crate::adapters::protocols::teams::TeamsBotConnectorClient::new(
        chat_http.clone(),
        teams_config.clone(),
    );
    let teams_state_codec = crate::adapters::protocols::teams::TeamsConsentStateCodec::new(
        &foundation.config.jwt_secret,
    );
    let teams_service = Arc::new(
        crate::adapters::protocols::teams::TeamsInstallationService::new(
            teams_config.clone(),
            teams_client.clone(),
            teams_state_codec,
            foundation.persistence.clone(),
            foundation.persistence.clone(),
            foundation.persistence.clone(),
        ),
    );
    let whatsapp_config =
        Arc::new(crate::adapters::protocols::whatsapp::WhatsAppAppConfig::from_env());
    let whatsapp_client = crate::adapters::protocols::whatsapp::WhatsAppCloudClient::new(
        chat_http,
        whatsapp_config.clone(),
    );
    let whatsapp_service = Arc::new(
        crate::adapters::protocols::whatsapp::WhatsAppInstallationService::new(
            whatsapp_config.clone(),
            whatsapp_client.clone(),
            foundation.persistence.clone(),
            foundation.persistence.clone(),
            foundation.persistence.clone(),
        ),
    );
    let mail::Transports {
        registry: transports,
        probers: reconcile_probers,
    } = mail::transports(
        &foundation,
        &clients,
        &mail,
        threads.clone(),
        slack_api.clone(),
        teams_client,
        whatsapp_client.clone(),
    )?;
    let inbound = inbound::build(
        &foundation,
        &clients,
        threads.clone(),
        &workflow,
        inbound::ChatInboundDeps {
            slack_config: slack_config.clone(),
            slack_api,
            whatsapp_client,
            delivery_wakeups: delivery_wakeups.clone(),
        },
    )?;
    let cases = accounts::build(&foundation, &workflow.services())?;
    let workers = workers::build(
        &foundation,
        workers::Components {
            workflow: workflow.clone(),
            threads: threads.clone(),
            composer: mail.composer,
            transports: transports.clone(),
            inbound: inbound.worker,
            reconcile_probers,
            delivery_wakeups,
        },
    )?;
    let http = http_state(
        foundation,
        HttpComponents {
            clients,
            cases,
            threads,
            workflow: workflow.services(),
            transports,
            inbox: inbound.inbox,
            wakeups: inbound.wakeups,
            slack_config,
            slack_state_codec,
            slack_service,
            teams_config,
            teams_jwt_verifier,
            teams_service,
            whatsapp_config,
            whatsapp_service,
        },
    )?;
    Ok(Application { http, workers })
}

/// Reads the memory-service keys (E1). Without a URL memory is unavailable; any unfinished remote
/// lifecycle is then named in a warning instead of being stranded silently. Nothing here contacts
/// the service.
async fn memory_service_startup(
    foundation: &foundation::Foundation,
) -> anyhow::Result<Option<crate::infra::memory_config::MemoryServiceConfig>> {
    let config =
        crate::infra::memory_config::MemoryServiceConfig::from_env().map_err(anyhow::Error::msg)?;
    let pool = foundation.persistence.pool();
    match &config {
        Some(config) => {
            tracing::info!(
                provisioner_credential_id = %config.provisioner.credential_id(),
                interactive_in_flight = config.interactive_in_flight,
                background_in_flight = config.background_in_flight,
                "Memory service configured; not contacted at startup"
            );
            // Failed lifecycles need an operator (docs/deploy.md, "Memory service").
            let (failed, more) =
                crate::adapters::persistence::memory::pending_lifecycles(pool, &["failed"], 20)
                    .await?;
            if !failed.is_empty() {
                tracing::warn!(
                    lifecycles = ?failed,
                    more,
                    "Memory lifecycles failed (not retried until re-driven) or stuck in an outage"
                );
            }
        }
        None => {
            let (pending, more) = crate::adapters::persistence::memory::pending_lifecycles(
                pool,
                &["pending", "claimed", "failed"],
                20,
            )
            .await?;
            if !pending.is_empty() {
                tracing::warn!(
                    lifecycles = ?pending,
                    more,
                    "MEMORY_SERVICE_URL is unset while memory lifecycles are unfinished; their \
                     remote tenants and namespaces will not be reconciled"
                );
            }
        }
    }
    Ok(config)
}

struct HttpComponents {
    clients: clients::Clients,
    cases: accounts::UseCases,
    threads: Arc<ThreadUseCases>,
    workflow: Arc<crate::infra::workflow::WorkflowServices>,
    transports: Arc<TransportRegistry>,
    inbox: Arc<MonitoredInboundEventInbox>,
    wakeups: InboundEventWakeups,
    slack_config: Arc<crate::adapters::protocols::slack::SlackAppConfig>,
    slack_state_codec: Arc<crate::adapters::protocols::slack::SlackOAuthStateCodec>,
    slack_service: Arc<crate::adapters::protocols::slack::SlackInstallationService>,
    teams_config: Arc<crate::adapters::protocols::teams::TeamsAppConfig>,
    teams_jwt_verifier: crate::adapters::protocols::teams::TeamsJwtVerifier,
    teams_service: Arc<crate::adapters::protocols::teams::TeamsInstallationService>,
    whatsapp_config: Arc<crate::adapters::protocols::whatsapp::WhatsAppAppConfig>,
    whatsapp_service: Arc<crate::adapters::protocols::whatsapp::WhatsAppInstallationService>,
}
fn http_state(f: foundation::Foundation, c: HttpComponents) -> anyhow::Result<AppState> {
    let p = f.persistence;
    let blueprint_apply = c.workflow.blueprint_apply();
    let spam_scanning = f.config.spam_scanning();
    let blueprint_deployment = c.workflow.blueprint_deployment();
    let sandbox_setup = c.workflow.sandbox_setup(spam_scanning);
    let department_workspace = Arc::new(
        crate::application::department_workspace::DepartmentWorkspace::new(
            c.cases.department.clone(),
            c.workflow.departments(),
            c.cases.attention.clone(),
            p.clone(),
            p.clone(),
            c.cases.company.clone(),
            p.clone(),
        ),
    );
    Ok(AppState {
        attribution: f.attribution,
        local_machine_connections: Arc::new(
            crate::adapters::http::routes::local_machine_connection::LocalMachineConnections::new(
                p.clone(),
            ),
        ),
        local_machines: Arc::new(crate::application::local_agents::LocalMachineUseCases::new(
            p.clone(),
            p.clone(),
            f.config.auth_attempt_secret.clone(),
        )),
        local_agents: Arc::new(
            crate::application::local_agents::management::LocalAgentManagement::new(
                p.clone(),
                p.clone(),
            ),
        ),
        integrations: c.clients.integrations,
        integration_bindings: c.clients.integration_bindings,
        integration_catalog: c.clients.integration_catalog,
        spec_fetcher: c.clients.spec_fetcher,
        mcp_directory_installer: c.clients.mcp_directory_installer,
        mcp_directory_configured: c.clients.mcp_directory_configured,
        external_gateways: c.clients.external_gateways,
        google_picker: c.clients.google_picker,
        knowledge: f.knowledge,
        learning_use_cases: Arc::new(crate::application::learning::LearningUseCases::new(
            p.clone(),
        )),
        auth_admission: Arc::new(crate::adapters::http::auth_admission::AuthAdmission::from_env()?),
        workflow: c.workflow,
        model_usage: p.clone(),
        run_counts: p.clone(),
        operator_companies: Arc::new(
            crate::use_cases::operator_companies::OperatorCompanyUseCases::new(
                p.clone(),
                p.clone(),
            ),
        ),
        thread_activity: p.clone(),
        message_outcomes: p.clone(),
        db: p.pool().clone(),
        config: f.config,
        monitoring: f.monitoring,
        user_use_cases: c.cases.user,
        mcp_use_cases: c.clients.mcp_use_cases,
        company_use_cases: c.cases.company,
        company_invite_use_cases: c.cases.invites,
        company_resend_api_use_cases: c.cases.resend,
        company_resend_api_accounts: p.clone(),
        channel_use_cases: c.cases.channel,
        department_workspace,
        department_use_cases: c.cases.department,
        blueprint_use_cases: Arc::new(
            crate::application::blueprint::BlueprintUseCases::new(
                p.clone(),
                p.clone(),
                blueprint_apply,
                spam_scanning,
                blueprint_deployment,
            )
            .with_sandbox_setup(sandbox_setup),
        ),
        schedule_use_cases: c.cases.schedules,
        agent_use_cases: c.cases.agent,
        onboarding_use_cases: c.cases.onboarding,
        skill_use_cases: c.cases.skill,
        thread_use_cases: c.threads,
        inbound_event_inbox: c.inbox,
        inbound_event_wakeups: c.wakeups,
        dashboard_snapshots: Arc::new(DashboardSnapshotService::new(p.clone())),
        attention_use_cases: c.cases.attention,
        notifications: p.clone(),
        database_query_health: Arc::new(DatabaseQueryHealthService::new(p.clone())),
        dashboard_sse_connections: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        runtime_metrics: p.clone(),
        runtime_identity: MachineIdentity::process().clone(),
        sessions: f.sessions,
        file_storage: f.storage,
        transports: c.transports,
        deliveries: p.clone(),
        events: MailboxEvents::new(),
        integration_installations: p.clone(),
        connect_card_sessions: p.clone(),
        integration_credentials: p.clone(),
        channel_bindings: p.clone(),
        participant_access: p.clone(),
        participant_identities: p,
        slack_config: c.slack_config,
        slack_state_codec: c.slack_state_codec,
        slack_service: c.slack_service,
        teams_config: c.teams_config,
        teams_jwt_verifier: c.teams_jwt_verifier,
        teams_service: c.teams_service,
        whatsapp_config: c.whatsapp_config,
        whatsapp_service: c.whatsapp_service,
    })
}

const DEFAULT_LOG_FILTER: &str =
    "open_bots=info,tower_http=info,monitoring::counter=info,monitoring::gauge=info";

pub fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| DEFAULT_LOG_FILTER.into());

    // Console (pretty logs)
    let console_layer = fmt::layer()
        .with_target(false) // don’t show target (module path)
        .with_level(true) // show log level
        .pretty(); // human-friendly, with colors

    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::filter::filter_fn(permitted_log_target))
        .with(console_layer)
        .try_init()
        .ok();
}

/// rmcp logs untrusted peer information and protocol messages with Debug. Those fields
/// can echo credentials before application redaction. Reject its events independently
/// of RUST_LOG (including more-specific directives); our bounded adapter observations remain.
pub(crate) fn permitted_log_target(metadata: &tracing::Metadata<'_>) -> bool {
    metadata.target() != "rmcp" && !metadata.target().starts_with("rmcp::")
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
