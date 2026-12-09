//! Guarded HTTP MCP directory fetcher and company-scoped MCP directory installer.
use crate::{
    adapters::guarded_http::{self, HttpDestinationPolicy},
    app_error::{AppError, AppResult},
    application::{
        integrations::catalog::{
            CatalogAuthMode, CatalogEntry, CatalogSourceKind,
            mcp_directory::{
                MAX_MCP_DIRECTORY_BYTES, McpDirectoryFetcher, validate_https_public_origin,
            },
        },
        use_cases::mcp::{McpConnectionWrite, McpPersistence},
        workflow::http::HttpOrigin,
    },
    domain::{
        entities::{
            mcp::{CompanyMcpConnection, McpAuth, McpDiscoveredTool, McpEndpoint, McpToolName},
            value_objects::McpConnectionSlug,
        },
        integrations::{IntegrationError, IntegrationResult},
    },
};
use async_trait::async_trait;
use std::sync::Arc;
use uuid::Uuid;

/// Fetches a configured public MCP directory index through [`guarded_http::client`].
#[derive(Clone)]
pub(crate) struct GuardedMcpDirectoryFetcher {
    policy: HttpDestinationPolicy,
    #[cfg(test)]
    scripted_loopback: bool,
}

impl GuardedMcpDirectoryFetcher {
    pub(crate) fn new(policy: HttpDestinationPolicy) -> Self {
        Self {
            policy,
            #[cfg(test)]
            scripted_loopback: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_loopback_test(origin: String) -> Self {
        Self {
            policy: HttpDestinationPolicy::new([origin]).expect("loopback policy"),
            scripted_loopback: true,
        }
    }
}

#[async_trait]
impl McpDirectoryFetcher for GuardedMcpDirectoryFetcher {
    async fn fetch_index(&self, index_url: &str) -> IntegrationResult<Vec<u8>> {
        let parsed = url::Url::parse(index_url).map_err(|_| IntegrationError::Invalid)?;
        #[cfg(test)]
        let allow_loopback = self.scripted_loopback
            && parsed.scheme() == "http"
            && parsed.host_str() == Some("127.0.0.1");
        #[cfg(not(test))]
        let allow_loopback = false;

        if !allow_loopback {
            validate_https_public_origin(index_url)?;
        }
        let origin = HttpOrigin::parse(&parsed.origin().ascii_serialization())
            .map_err(|_| IntegrationError::Invalid)?;
        let client = guarded_http::client(&self.policy, &origin)
            .await
            .map_err(|_| IntegrationError::Unavailable)?;
        let mut response = client
            .get(index_url)
            .map_err(|_| IntegrationError::Denied)?
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "OpenBots/1.0")
            .send()
            .await
            .map_err(|_| IntegrationError::Unavailable)?;
        if !response.status().is_success() {
            return Err(IntegrationError::Unavailable);
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_MCP_DIRECTORY_BYTES as u64)
        {
            return Err(IntegrationError::Limit);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| IntegrationError::Unavailable)?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_MCP_DIRECTORY_BYTES {
                return Err(IntegrationError::Limit);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

/// Installs an entry from `McpDirectorySource` into a company's `company_mcp_connections`,
/// pinning its HTTPS endpoint and keeping it disabled with zero tool grants until an admin
/// explicitly reviews and approves discovered tools.
pub(crate) struct McpDirectoryInstaller {
    persistence: Arc<dyn McpPersistence>,
}

impl McpDirectoryInstaller {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Wired into /ui/integrations catalog install handler in Phase 04"
        )
    )]
    pub(crate) fn new(persistence: Arc<dyn McpPersistence>) -> Self {
        Self { persistence }
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Wired into /ui/integrations catalog install handler in Phase 04"
        )
    )]
    pub(crate) async fn install_pending_review(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        slug: McpConnectionSlug,
        entry: &CatalogEntry,
        discovered_tools: Vec<McpDiscoveredTool>,
    ) -> AppResult<CompanyMcpConnection> {
        if entry.source_kind != CatalogSourceKind::McpDirectory {
            return Err(AppError::BadRequest(
                "Catalog entry is not an MCP server directory entry".into(),
            ));
        }
        entry.validate().map_err(|_| {
            AppError::BadRequest("MCP directory entry failed metadata/origin validation".into())
        })?;
        let raw_endpoint = entry
            .install_preview
            .pinned_origins
            .first()
            .ok_or_else(|| {
                AppError::BadRequest("MCP directory entry has no pinned endpoint".into())
            })?;
        let validated = validate_https_public_origin(raw_endpoint).map_err(|_| {
            AppError::BadRequest("MCP endpoint must be a public HTTPS origin".into())
        })?;
        let parsed_endpoint = url::Url::parse(validated.as_str())
            .map_err(|_| AppError::BadRequest("Invalid MCP endpoint URL".into()))?;
        let verified_origin = url::Url::parse(&entry.verified_origin)
            .map_err(|_| AppError::BadRequest("Invalid MCP verified origin".into()))?;
        if parsed_endpoint.origin().ascii_serialization()
            != verified_origin.origin().ascii_serialization()
        {
            return Err(AppError::BadRequest(
                "MCP pinned endpoint origin does not match verified catalog origin".into(),
            ));
        }
        let endpoint =
            McpEndpoint::try_from(validated.as_str().to_owned()).map_err(AppError::BadRequest)?;
        let auth = if entry
            .auth_modes
            .iter()
            .any(|m| matches!(m, CatalogAuthMode::McpBearer))
        {
            McpAuth::Bearer
        } else {
            McpAuth::None
        };
        // Security invariant: newly installed MCP directory servers remain disabled with ZERO
        // tool grants until an administrator explicitly reviews discovered tools.
        let write = McpConnectionWrite {
            slug,
            endpoint,
            enabled: false,
            auth,
            discovered_tools,
            tool_grants: Vec::new(),
        };
        self.persistence
            .create_mcp_connection(company_id, unit_id, write)
            .await
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Wired into /ui/integrations tool approval handler in Phase 04"
        )
    )]
    pub(crate) async fn approve_reviewed_tools(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        current: &CompanyMcpConnection,
        approved_tools: Vec<McpToolName>,
        enable: bool,
    ) -> AppResult<CompanyMcpConnection> {
        let write = McpConnectionWrite {
            slug: current.slug.clone(),
            endpoint: current.endpoint.clone(),
            enabled: enable,
            auth: current.auth.clone(),
            discovered_tools: current.discovered_tools.clone(),
            tool_grants: approved_tools,
        };
        self.persistence
            .update_mcp_connection(company_id, unit_id, current.id, current.revision, write)
            .await
    }
}
