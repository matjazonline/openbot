//! One deployment instance of each provider client.
use super::*;
pub(super) struct Clients {
    pub(super) integrations: Arc<dyn crate::application::integrations::IntegrationGateway>,
    pub(super) integration_bindings:
        Arc<dyn crate::application::use_cases::integration_binding::IntegrationBindings>,
    pub(super) integration_catalog: Arc<crate::application::integrations::catalog::CatalogService>,
    pub(super) spec_fetcher: Arc<crate::adapters::integrations::spec_import::GuardedSpecFetcher>,
    pub(super) mcp_directory_installer:
        Arc<crate::adapters::integrations::catalog::McpDirectoryInstaller>,
    pub(super) mcp_directory_configured: bool,
    pub(super) external_gateways: Arc<
        std::collections::BTreeMap<
            crate::application::integrations::catalog::ExternalGatewayKind,
            Arc<crate::adapters::integrations::gateways::ExternalConnectorGateway>,
        >,
    >,
    pub(super) card_app_catalog:
        Arc<dyn crate::application::workflow::decisions::IntegrationCardAppCatalog>,
    pub(super) google_picker: Option<crate::infra::config::GooglePickerClientConfig>,
    pub(super) mcp: Arc<dyn crate::services::mcp_client::McpClient>,
    pub(super) mcp_use_cases: Arc<crate::use_cases::mcp::McpUseCases>,
    pub(super) resend: Arc<CompanyResendApiClients>,
}
pub(super) fn build(
    f: &foundation::Foundation,
    memory: Option<&crate::infra::memory_config::MemoryServiceConfig>,
) -> anyhow::Result<Clients> {
    let mut policy = crate::adapters::mcp::policy::EndpointPolicy::new(
        std::env::var("MCP_INTERNAL_ENDPOINTS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
    )?;
    // No company MCP connection may reach the memory service (phase 05 E5).
    if let Some(memory) = memory {
        policy = policy.reserving(&memory.base_url)?;
    }
    let mcp = Arc::new(crate::adapters::mcp::HttpMcpClient::new(policy));
    let p = &f.persistence;
    p.set_meta_financial_client(mcp.clone())?;
    let services = crate::infra::integrations::gateway(
        p,
        &f.config,
        mcp.clone(),
        memory.map(|memory| memory.base_url.as_str()),
    )?;
    let mcp_use_cases = Arc::new(crate::use_cases::mcp::McpUseCases::new(
        p.clone(),
        p.clone(),
        p.clone(),
        mcp.clone(),
        services.discovery,
    ));
    let resend = Arc::new(CompanyResendApiClients::new(
        p.clone(),
        f.config.resend_api.clone(),
    )?);
    Ok(Clients {
        integrations: services.gateway,
        integration_bindings: services.bindings,
        integration_catalog: services.catalog,
        spec_fetcher: services.spec_fetcher,
        mcp_directory_installer: services.mcp_directory_installer,
        mcp_directory_configured: services.mcp_directory_configured,
        external_gateways: services.external_gateways,
        card_app_catalog: services.card_app_catalog,
        google_picker: services.google_picker,
        mcp,
        mcp_use_cases,
        resend,
    })
}
