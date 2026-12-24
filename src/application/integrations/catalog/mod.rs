//! Pluggable SaaS & MCP integration catalog contracts.
//!
//! Pure application layer: zero host/database/transport imports and zero secret fields,
//! keeping `scripts/integration-boundary.py` and `dependency_tests` strictly green.
pub mod mcp_directory;

use crate::{
    application::integrations::manifests::{
        ConnectorAuthKind, ConnectorManifest, builtin_manifests,
    },
    domain::integrations::{IntegrationError, IntegrationResult, authority::ApprovedDestination},
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

pub const DEFAULT_CATALOG_LIMIT: usize = 50;
pub const MAX_CATALOG_LIMIT: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalGatewayKind {
    Composio,
    Pipedream,
    ActionGateway,
}
impl ExternalGatewayKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Composio => "composio",
            Self::Pipedream => "pipedream",
            Self::ActionGateway => "action_gateway",
        }
    }
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Composio => "Composio",
            Self::Pipedream => "Pipedream Connect",
            Self::ActionGateway => "Action Gateway",
        }
    }
    pub fn default_origin(self) -> Option<&'static str> {
        match self {
            Self::Composio => Some("https://backend.composio.dev"),
            Self::Pipedream => Some("https://api.pipedream.com"),
            Self::ActionGateway => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CatalogSourceKind {
    FirstPartyManifest,
    McpDirectory,
    ExternalGateway { gateway: ExternalGatewayKind },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CatalogAuthMode {
    OAuth2Pkce,
    ApiKeyHeader { header: String },
    BearerToken,
    BasicAuth,
    McpNone,
    McpBearer,
    GatewayManaged { gateway: ExternalGatewayKind },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogConnectionKind {
    Http,
    Mcp,
    ExternalGateway,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogCapabilityPreview {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub method: Option<String>,
    pub read_only: bool,
    pub requires_approval_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogInstallPreview {
    pub connection_kind: CatalogConnectionKind,
    pub pinned_origins: Vec<String>,
    /// True when discovered tools/actions must be explicitly reviewed by an admin before enabling.
    pub requires_tool_review: bool,
    pub default_enabled: bool,
    #[serde(default)]
    pub operations: Vec<CatalogCapabilityPreview>,
}

/// Normalized catalog entry surfaced across first-party manifests, public MCP directories,
/// and optional external connector gateways.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub source_kind: CatalogSourceKind,
    pub entry_id: String,
    pub display_name: String,
    pub description: String,
    pub category: String,
    pub auth_modes: Vec<CatalogAuthMode>,
    pub capabilities: Vec<String>,
    pub verified_origin: String,
    pub install_preview: CatalogInstallPreview,
}

impl CatalogEntry {
    pub fn validate(&self) -> IntegrationResult<()> {
        if self.entry_id.trim().is_empty()
            || self.entry_id.len() > 128
            || self.display_name.trim().is_empty()
            || self.display_name.len() > 160
            || self.category.trim().is_empty()
            || self.auth_modes.is_empty()
            || self.install_preview.pinned_origins.is_empty()
        {
            return Err(IntegrationError::Invalid);
        }
        mcp_directory::validate_https_public_origin(&self.verified_origin)?;
        for origin in &self.install_preview.pinned_origins {
            mcp_directory::validate_https_public_origin(origin)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CatalogQuery {
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub source_kind: Option<CatalogSourceKind>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[async_trait]
pub trait CatalogSource: Send + Sync {
    fn source_kind(&self) -> CatalogSourceKind;
    async fn list_entries(&self) -> IntegrationResult<Vec<CatalogEntry>>;
}

/// Catalog source exposing the compiled first-party manifests from Phase 01.
#[derive(Clone, Default)]
pub struct FirstPartyManifestSource {
    custom_manifests: Option<Vec<ConnectorManifest>>,
}

impl FirstPartyManifestSource {
    pub fn builtin() -> Self {
        Self {
            custom_manifests: None,
        }
    }

    pub fn from_manifests(manifests: Vec<ConnectorManifest>) -> IntegrationResult<Self> {
        for manifest in &manifests {
            manifest.validate()?;
        }
        Ok(Self {
            custom_manifests: Some(manifests),
        })
    }

    fn entry_from_manifest(manifest: &ConnectorManifest) -> IntegrationResult<CatalogEntry> {
        let mcp = manifest.mcp.as_ref();
        let pinned = if let Some(mcp) = mcp {
            vec![mcp.endpoint()?.as_str().to_owned()]
        } else {
            manifest.allowed_origins.clone()
        };
        let verified_origin =
            ApprovedDestination::parse(pinned.first().ok_or(IntegrationError::Invalid)?)?
                .as_str()
                .trim_end_matches('/')
                .to_owned();
        let auth_mode = match &manifest.auth_kind {
            ConnectorAuthKind::OAuth2Pkce => CatalogAuthMode::OAuth2Pkce,
            ConnectorAuthKind::ApiKeyHeader { header } => CatalogAuthMode::ApiKeyHeader {
                header: header.clone(),
            },
            ConnectorAuthKind::BearerToken => CatalogAuthMode::BearerToken,
            ConnectorAuthKind::BasicAuth => CatalogAuthMode::BasicAuth,
        };
        let operations = manifest
            .presets
            .iter()
            .map(|preset| CatalogCapabilityPreview {
                name: preset.name.clone(),
                description: preset.description.clone(),
                method: Some(preset.method.as_str().to_owned()),
                read_only: preset.read_only_operation || !preset.method.is_mutating(),
                requires_approval_default: preset.requires_approval_default,
            })
            .collect();
        let entry = CatalogEntry {
            source_kind: CatalogSourceKind::FirstPartyManifest,
            entry_id: manifest.id.clone(),
            display_name: manifest.display_name.clone(),
            description: manifest.description.clone(),
            category: manifest
                .category
                .label()
                .to_ascii_lowercase()
                .replace(' ', "_"),
            auth_modes: vec![auth_mode],
            capabilities: manifest.capabilities.clone(),
            verified_origin,
            install_preview: CatalogInstallPreview {
                connection_kind: if mcp.is_some() {
                    CatalogConnectionKind::Mcp
                } else {
                    CatalogConnectionKind::Http
                },
                pinned_origins: pinned,
                requires_tool_review: mcp.is_some(),
                default_enabled: mcp.is_none(),
                operations,
            },
        };
        entry.validate()?;
        Ok(entry)
    }
}

#[async_trait]
impl CatalogSource for FirstPartyManifestSource {
    fn source_kind(&self) -> CatalogSourceKind {
        CatalogSourceKind::FirstPartyManifest
    }

    async fn list_entries(&self) -> IntegrationResult<Vec<CatalogEntry>> {
        let slice: &[ConnectorManifest] = match &self.custom_manifests {
            Some(list) => list.as_slice(),
            None => builtin_manifests()?,
        };
        // Each capability bundle is its own connectable app (finding 02 #4).
        let mut entries = Vec::new();
        for manifest in slice {
            for app in manifest.apps()? {
                entries.push(Self::entry_from_manifest(&app)?);
            }
        }
        Ok(entries)
    }
}

/// Aggregates one or more [`CatalogSource`] implementations into a searchable, filterable catalog.
#[derive(Clone, Default)]
pub struct CatalogService {
    sources: Vec<Arc<dyn CatalogSource>>,
}

impl CatalogService {
    pub fn new(sources: Vec<Arc<dyn CatalogSource>>) -> Self {
        Self { sources }
    }

    pub fn with_first_party_only() -> Self {
        Self::new(vec![Arc::new(FirstPartyManifestSource::builtin())])
    }

    pub async fn search(&self, query: &CatalogQuery) -> IntegrationResult<Vec<CatalogEntry>> {
        let needle = query
            .search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let category = query
            .category
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let limit = query
            .limit
            .unwrap_or(DEFAULT_CATALOG_LIMIT)
            .clamp(1, MAX_CATALOG_LIMIT);

        let mut dedup: BTreeMap<(CatalogSourceKind, String), CatalogEntry> = BTreeMap::new();
        for source in &self.sources {
            let declared_kind = source.source_kind();
            if query
                .source_kind
                .is_some_and(|wanted| wanted != declared_kind)
            {
                continue;
            }
            let entries = match source.list_entries().await {
                Ok(entries) => entries,
                Err(error) => {
                    if declared_kind == CatalogSourceKind::FirstPartyManifest {
                        return Err(error);
                    }
                    tracing::warn!(
                        source_kind = ?declared_kind,
                        error = %error,
                        "Optional remote catalog source unavailable; continuing with remaining sources"
                    );
                    continue;
                }
            };
            for entry in entries {
                if entry.source_kind != declared_kind || entry.validate().is_err() {
                    continue;
                }
                if let Some(cat) = &category
                    && entry.category.to_ascii_lowercase() != *cat
                {
                    continue;
                }
                if let Some(q) = &needle {
                    let matched = entry.entry_id.to_ascii_lowercase().contains(q)
                        || entry.display_name.to_ascii_lowercase().contains(q)
                        || entry.description.to_ascii_lowercase().contains(q)
                        || entry.category.to_ascii_lowercase().contains(q)
                        || entry
                            .capabilities
                            .iter()
                            .any(|c| c.to_ascii_lowercase().contains(q));
                    if !matched {
                        continue;
                    }
                }
                dedup
                    .entry((entry.source_kind, entry.entry_id.clone()))
                    .or_insert(entry);
            }
        }
        Ok(dedup.into_values().take(limit).collect())
    }

    pub async fn get(
        &self,
        source_kind: CatalogSourceKind,
        entry_id: &str,
    ) -> IntegrationResult<CatalogEntry> {
        for source in &self.sources {
            if source.source_kind() != source_kind {
                continue;
            }
            let entries = match source.list_entries().await {
                Ok(entries) => entries,
                Err(error) => {
                    if source_kind == CatalogSourceKind::FirstPartyManifest {
                        return Err(error);
                    }
                    tracing::warn!(
                        source_kind = ?source_kind,
                        error = %error,
                        "Optional remote catalog source unavailable during lookup"
                    );
                    continue;
                }
            };
            if let Some(entry) = entries.into_iter().find(|entry| {
                entry.source_kind == source_kind
                    && entry.entry_id == entry_id
                    && entry.validate().is_ok()
            }) {
                return Ok(entry);
            }
        }
        Err(IntegrationError::NotFound)
    }
}
