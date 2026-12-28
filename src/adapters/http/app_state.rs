use std::sync::Arc;

use axum::extract::FromRef;
use sqlx::PgPool;

use crate::{
    adapters::{
        http::{auth_admission::AuthAdmission, session::SessionAuthority},
        storage::FileStorage,
    },
    application::{attention::AttentionUseCases, notification::NotificationPersistence},
    domain::monitoring::MonitoringService,
    entities::runtime_metrics::MachineIdentity,
    infra::{config::AppConfig, events::MailboxEvents},
    services::{
        dashboard_snapshot::DashboardSnapshotService,
        database_query_health::DatabaseQueryHealthService,
        inbound_event_worker::InboundEventWakeups, runtime_metrics::RuntimeMetricPersistence,
    },
    transport::{InboundEventInbox, TransportRegistry},
    use_cases::{
        agent::AgentUseCases,
        channel::ChannelUseCases,
        company::CompanyUseCases,
        company_invite::CompanyInviteUseCases,
        company_resend_api::{CompanyResendApiAccounts, CompanyResendApiUseCases},
        delivery::DeliveryReader,
        schedule::ScheduleUseCases,
        skill::SkillUseCases,
        thread::ThreadUseCases,
        user::UserUseCases,
    },
};

#[derive(Clone)]
pub struct AppState {
    pub meetings: Arc<crate::application::meetings::MeetingServices>,
    pub meeting_webhook: super::routes::webhooks::meetings::MeetingWebhookState,
    pub attribution: Option<Arc<super::attribution::Bridge>>,
    pub local_machine_connections:
        Arc<super::routes::local_machine_connection::LocalMachineConnections>,
    pub local_machines: Arc<crate::application::local_agents::LocalMachineUseCases>,
    pub local_agents: Arc<crate::application::local_agents::management::LocalAgentManagement>,
    pub integration_bindings:
        Arc<dyn crate::application::use_cases::integration_binding::IntegrationBindings>,
    pub integrations: Arc<dyn crate::application::integrations::IntegrationGateway>,
    pub integration_catalog: Arc<crate::application::integrations::catalog::CatalogService>,
    pub spec_fetcher: Arc<crate::adapters::integrations::spec_import::GuardedSpecFetcher>,
    pub(crate) mcp_directory_installer:
        Arc<crate::adapters::integrations::catalog::McpDirectoryInstaller>,
    pub mcp_directory_configured: bool,
    pub(crate) external_gateways: Arc<
        std::collections::BTreeMap<
            crate::application::integrations::catalog::ExternalGatewayKind,
            Arc<crate::adapters::integrations::gateways::ExternalConnectorGateway>,
        >,
    >,
    pub google_picker: Option<crate::infra::config::GooglePickerClientConfig>,
    pub knowledge: Arc<crate::application::knowledge::KnowledgeLibrary>,
    pub learning_use_cases: Arc<crate::application::learning::LearningUseCases>,
    pub auth_admission: Arc<AuthAdmission>,
    /// Workflow commands and read models, without worker handlers or spawn capability.
    pub workflow: Arc<crate::infra::workflow::WorkflowServices>,
    pub model_usage: Arc<dyn crate::services::model_usage::ModelUsageStore>,
    pub run_counts: Arc<dyn crate::application::run_counts::RunCountsReader>,
    /// Every company's current work and the workflow job limits, for deployment operators.
    pub operator_companies: Arc<crate::use_cases::operator_companies::OperatorCompanyUseCases>,
    pub thread_activity: Arc<dyn crate::application::thread_activity::ThreadActivityReader>,
    pub message_outcomes: Arc<dyn crate::application::message_outcomes::MessageOutcomeReader>,
    pub db: PgPool,
    pub config: Arc<AppConfig>,
    pub monitoring: Arc<dyn MonitoringService>,
    pub user_use_cases: Arc<UserUseCases>,
    pub mcp_use_cases: Arc<crate::use_cases::mcp::McpUseCases>,
    pub company_use_cases: Arc<CompanyUseCases>,
    pub company_invite_use_cases: Arc<CompanyInviteUseCases>,
    /// One company's Resend account, as its owner configures it.
    pub company_resend_api_use_cases: Arc<CompanyResendApiUseCases>,
    /// The same integrations as the runtime reads them: credentials by company and by webhook
    /// token, with no way back to a write.
    pub company_resend_api_accounts: Arc<dyn CompanyResendApiAccounts>,
    pub channel_use_cases: Arc<ChannelUseCases>,
    pub department_use_cases: Arc<crate::use_cases::department::DepartmentUseCases>,
    pub blueprint_use_cases: Arc<crate::application::blueprint::BlueprintUseCases>,
    /// The Departments workspace's authorized reads.
    pub department_workspace: Arc<crate::application::department_workspace::DepartmentWorkspace>,
    pub schedule_use_cases: Arc<ScheduleUseCases>,
    pub agent_use_cases: Arc<AgentUseCases>,
    pub onboarding_use_cases: Arc<crate::use_cases::onboarding::OnboardingUseCases>,
    pub skill_use_cases: Arc<SkillUseCases>,
    pub thread_use_cases: Arc<ThreadUseCases>,
    /// Producer-only view used by future fast-ack webhook routes.
    pub inbound_event_inbox: Arc<dyn InboundEventInbox>,
    /// A latency hint after durable storage; polling remains authoritative.
    pub inbound_event_wakeups: InboundEventWakeups,
    /// Read-only aggregates behind `/ui/dashboard`, one reading per view per tick for every tab.
    /// Handlers reach the aggregates only through this, so none can bypass the cache.
    pub dashboard_snapshots: Arc<DashboardSnapshotService>,
    /// Derived human work and durable business summaries; source commands remain authoritative.
    pub attention_use_cases: Arc<AttentionUseCases>,
    /// Recipient-facing projection over the same operational sources as `attention`.
    pub notifications: Arc<dyn NotificationPersistence>,
    /// Shared across tabs so the operator query-statistics cache is process-wide.
    pub database_query_health: Arc<DatabaseQueryHealthService>,
    /// Current dashboard streams on this process; the stream guard updates it on disconnect too.
    pub dashboard_sse_connections: Arc<std::sync::atomic::AtomicU64>,
    /// Deployment-wide runtime history; handlers must authorize operators before reading it.
    pub runtime_metrics: Arc<dyn RuntimeMetricPersistence>,
    pub runtime_identity: MachineIdentity,
    /// Issues and verifies sessions; the only thing that decides who a request is.
    pub sessions: Arc<SessionAuthority>,
    /// Where a picked file is stored; `None` when no bucket is configured, which is what the
    /// avatar pickers report instead of failing at upload time.
    pub file_storage: Option<Arc<dyn FileStorage>>,
    /// Which transports this deployment can render for and send through.
    ///
    /// The integrations page reports which transports this deployment has registered.
    pub transports: Arc<TransportRegistry>,
    /// Reads the delivery queue for `/ui/deliveries`.
    pub deliveries: Arc<dyn DeliveryReader>,
    /// Committed messages, for the mailbox's live message stream.
    pub events: MailboxEvents,
    /// Shared transport installation persistence & encrypted credential store for chat webhooks/OAuth.
    pub integration_installations: Arc<dyn crate::use_cases::integration::InstallationPersistence>,
    pub connect_card_sessions:
        Arc<dyn crate::application::ports::connect_card_sessions::ConnectCardSessions>,
    pub integration_credentials:
        Arc<dyn crate::use_cases::integration::InstallationCredentialStore>,
    pub channel_bindings:
        Arc<dyn crate::application::ports::integration::ChannelBindingPersistence>,
    pub participant_access:
        Arc<dyn crate::application::ports::participant::PrincipalAccessPersistence>,
    pub participant_identities:
        Arc<dyn crate::application::ports::participant::ParticipantIdentityLinker>,
    /// Slack App deployment configuration, signed OAuth state codec, and installation service.
    pub slack_config: Arc<crate::adapters::protocols::slack::SlackAppConfig>,
    pub slack_state_codec: Arc<crate::adapters::protocols::slack::SlackOAuthStateCodec>,
    pub slack_service: Arc<crate::adapters::protocols::slack::SlackInstallationService>,
    /// Microsoft Teams deployment configuration, JWT verifier, and installation service.
    pub teams_config: Arc<crate::adapters::protocols::teams::TeamsAppConfig>,
    pub teams_jwt_verifier: crate::adapters::protocols::teams::TeamsJwtVerifier,
    pub teams_service: Arc<crate::adapters::protocols::teams::TeamsInstallationService>,
    /// WhatsApp Business (Meta Cloud API) configuration and installation service.
    pub whatsapp_config: Arc<crate::adapters::protocols::whatsapp::WhatsAppAppConfig>,
    pub whatsapp_service: Arc<crate::adapters::protocols::whatsapp::WhatsAppInstallationService>,
}

impl FromRef<AppState> for Arc<crate::application::meetings::MeetingServices> {
    fn from_ref(state: &AppState) -> Self {
        state.meetings.clone()
    }
}

impl FromRef<AppState> for Arc<crate::application::local_agents::management::LocalAgentManagement> {
    fn from_ref(state: &AppState) -> Self {
        state.local_agents.clone()
    }
}

impl FromRef<AppState> for Arc<crate::application::local_agents::LocalMachineUseCases> {
    fn from_ref(state: &AppState) -> Self {
        state.local_machines.clone()
    }
}

impl FromRef<AppState> for Arc<super::routes::local_machine_connection::LocalMachineConnections> {
    fn from_ref(state: &AppState) -> Self {
        state.local_machine_connections.clone()
    }
}

impl FromRef<AppState> for PgPool {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.db.clone()
    }
}

impl FromRef<AppState> for Arc<AppConfig> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.config.clone()
    }
}

impl FromRef<AppState> for Option<crate::infra::config::GooglePickerClientConfig> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.google_picker.clone()
    }
}

impl FromRef<AppState> for Arc<crate::infra::workflow::WorkflowServices> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.workflow.clone()
    }
}

/// "Create assistant channel" (p08 D2.4), over the workflow engine's provisioning.
impl FromRef<AppState> for Arc<dyn crate::application::workflow::provisioning::AssistantChannels> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.workflow.assistant_channels()
    }
}

impl FromRef<AppState> for Arc<dyn MonitoringService> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.monitoring.clone()
    }
}

impl FromRef<AppState> for Arc<dyn InboundEventInbox> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.inbound_event_inbox.clone()
    }
}

impl FromRef<AppState> for InboundEventWakeups {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.inbound_event_wakeups.clone()
    }
}

impl FromRef<AppState> for Arc<AttentionUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.attention_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<UserUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.user_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<CompanyUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.company_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<CompanyInviteUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.company_invite_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<ChannelUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.channel_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<crate::use_cases::department::DepartmentUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.department_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<crate::application::blueprint::BlueprintUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.blueprint_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<ScheduleUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.schedule_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<AgentUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.agent_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<SkillUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.skill_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<crate::application::learning::LearningUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.learning_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<ThreadUseCases> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.thread_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<dyn crate::application::thread_activity::ThreadActivityReader> {
    fn from_ref(state: &AppState) -> Self {
        state.thread_activity.clone()
    }
}

impl FromRef<AppState> for Arc<dyn crate::application::message_outcomes::MessageOutcomeReader> {
    fn from_ref(state: &AppState) -> Self {
        state.message_outcomes.clone()
    }
}

impl FromRef<AppState> for Arc<dyn NotificationPersistence> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.notifications.clone()
    }
}

impl FromRef<AppState> for Arc<SessionAuthority> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.sessions.clone()
    }
}

impl FromRef<AppState> for Option<Arc<dyn FileStorage>> {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.file_storage.clone()
    }
}

impl FromRef<AppState> for MailboxEvents {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.events.clone()
    }
}

impl axum::extract::FromRef<AppState> for Arc<crate::use_cases::mcp::McpUseCases> {
    fn from_ref(state: &AppState) -> Self {
        state.mcp_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<dyn crate::services::model_usage::ModelUsageStore> {
    fn from_ref(state: &AppState) -> Self {
        state.model_usage.clone()
    }
}

impl FromRef<AppState> for Arc<crate::use_cases::operator_companies::OperatorCompanyUseCases> {
    fn from_ref(state: &AppState) -> Self {
        state.operator_companies.clone()
    }
}

impl FromRef<AppState> for Arc<crate::use_cases::onboarding::OnboardingUseCases> {
    fn from_ref(state: &AppState) -> Self {
        state.onboarding_use_cases.clone()
    }
}

impl FromRef<AppState> for Arc<dyn crate::application::integrations::IntegrationGateway> {
    fn from_ref(state: &AppState) -> Self {
        state.integrations.clone()
    }
}

impl FromRef<AppState>
    for Arc<dyn crate::application::use_cases::integration_binding::IntegrationBindings>
{
    fn from_ref(state: &AppState) -> Self {
        state.integration_bindings.clone()
    }
}

impl FromRef<AppState> for Arc<crate::application::integrations::catalog::CatalogService> {
    fn from_ref(state: &AppState) -> Self {
        state.integration_catalog.clone()
    }
}

impl FromRef<AppState> for Arc<crate::adapters::integrations::spec_import::GuardedSpecFetcher> {
    fn from_ref(state: &AppState) -> Self {
        state.spec_fetcher.clone()
    }
}

impl FromRef<AppState> for Option<Arc<super::attribution::Bridge>> {
    fn from_ref(state: &AppState) -> Self {
        state.attribution.clone()
    }
}
