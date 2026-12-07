//! Public MCP server directory parser, origin validator, and cached catalog source.
//!
//! Air-gapped deployments omit `MCP_DIRECTORY_URL`; [`McpDirectorySource`] returns an empty
//! entry list with zero network traffic and never blocks startup.
use super::{
    CatalogAuthMode, CatalogConnectionKind, CatalogEntry, CatalogInstallPreview, CatalogSource,
    CatalogSourceKind,
};
use crate::domain::integrations::{
    IntegrationError, IntegrationResult, authority::ApprovedDestination,
};
use async_trait::async_trait;
use serde::Deserialize;
use std::{
    net::IpAddr,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

pub const MAX_MCP_DIRECTORY_BYTES: usize = 1024 * 1024;
pub const MAX_MCP_DIRECTORY_ENTRIES: usize = 512;
pub const DEFAULT_MCP_DIRECTORY_CACHE_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Deserialize)]
struct RawMcpDirectoryIndex {
    servers: Vec<RawMcpDirectoryServer>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawMcpDirectoryServer {
    id: String,
    display_name: String,
    description: String,
    #[serde(default = "default_mcp_category")]
    category: String,
    endpoint_url: String,
    #[serde(default)]
    auth_mode: RawMcpAuthMode,
    #[serde(default)]
    capabilities: Vec<String>,
}

fn default_mcp_category() -> String {
    "mcp".to_owned()
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RawMcpAuthMode {
    #[default]
    None,
    Bearer,
}

/// Validates that an origin or endpoint URL is strict public HTTPS (no plaintext HTTP,
/// no credentials/query/fragment, no loopback/RFC1918/link-local/ULA/metadata/internal hosts).
pub fn validate_https_public_origin(raw: &str) -> IntegrationResult<ApprovedDestination> {
    let dest = ApprovedDestination::parse(raw)?;
    let parsed = url::Url::parse(dest.as_str()).map_err(|_| IntegrationError::Invalid)?;
    if parsed.scheme() != "https" {
        return Err(IntegrationError::Denied);
    }
    let host = parsed
        .host_str()
        .ok_or(IntegrationError::Invalid)?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host == "metadata.google.internal"
    {
        return Err(IntegrationError::Denied);
    }
    let stripped = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&host);
    if let Ok(ip) = stripped.parse::<IpAddr>()
        && is_non_public_ip(ip)
    {
        return Err(IntegrationError::Denied);
    }
    Ok(dest)
}

/// Matches `EndpointPolicy::blocked` in `src/adapters/mcp/policy.rs`: blocks all non-global
/// IPv4 special-use ranges (RFC 1918/6598/5737/2544/1122/etc.) and restricts IPv6 to ordinary
/// global unicast excluding transition, documentation, and embedded-IPv4 ranges.
fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let value = u32::from(ip);
            [
                (0x0000_0000, 8),  // 0.0.0.0/8 "this network"
                (0x0a00_0000, 8),  // 10.0.0.0/8 RFC 1918
                (0x6440_0000, 10), // 100.64.0.0/10 RFC 6598 CGNAT
                (0x7f00_0000, 8),  // 127.0.0.0/8 loopback
                (0xa9fe_0000, 16), // 169.254.0.0/16 link-local / cloud metadata
                (0xac10_0000, 12), // 172.16.0.0/12 RFC 1918
                (0xc000_0000, 24), // 192.0.0.0/24 IETF protocol assignments
                (0xc000_0200, 24), // 192.0.2.0/24 TEST-NET-1
                (0xc058_6300, 24), // 192.88.99.0/24 6to4 relay
                (0xc0a8_0000, 16), // 192.168.0.0/16 RFC 1918
                (0xc612_0000, 15), // 198.18.0.0/15 benchmarking
                (0xc633_6400, 24), // 198.51.100.0/24 TEST-NET-2
                (0xcb00_7100, 24), // 203.0.113.0/24 TEST-NET-3
                (0xe000_0000, 4),  // 224.0.0.0/4 multicast
                (0xf000_0000, 4),  // 240.0.0.0/4 reserved / broadcast
            ]
            .iter()
            .any(|(network, bits)| value >> (32 - bits) == network >> (32 - bits))
        }
        IpAddr::V6(ip) => {
            let segments = ip.segments();
            segments[0] & 0xe000 != 0x2000
                || (segments[0] == 0x2001 && (segments[1] < 0x200 || segments[1] == 0xdb8))
                || matches!(segments[0], 0x2002 | 0x3ffe | 0x3fff)
        }
    }
}

/// Parses and strictly validates a bounded JSON MCP server directory payload.
///
/// Any server entry declaring a non-HTTPS or private/loopback/metadata endpoint is refused.
pub fn parse_mcp_directory_index(bytes: &[u8]) -> IntegrationResult<Vec<CatalogEntry>> {
    if bytes.len() > MAX_MCP_DIRECTORY_BYTES {
        return Err(IntegrationError::Limit);
    }
    let index: RawMcpDirectoryIndex =
        serde_json::from_slice(bytes).map_err(|_| IntegrationError::Invalid)?;
    if index.servers.len() > MAX_MCP_DIRECTORY_ENTRIES {
        return Err(IntegrationError::Limit);
    }
    let mut entries = Vec::with_capacity(index.servers.len());
    for server in index.servers {
        let validated_endpoint = validate_https_public_origin(&server.endpoint_url)?;
        let parsed =
            url::Url::parse(validated_endpoint.as_str()).map_err(|_| IntegrationError::Invalid)?;
        let origin = parsed.origin().ascii_serialization();
        let auth_mode = match server.auth_mode {
            RawMcpAuthMode::None => CatalogAuthMode::McpNone,
            RawMcpAuthMode::Bearer => CatalogAuthMode::McpBearer,
        };
        let entry = CatalogEntry {
            source_kind: CatalogSourceKind::McpDirectory,
            entry_id: server.id.trim().to_owned(),
            display_name: server.display_name.trim().to_owned(),
            description: server.description.trim().to_owned(),
            category: server.category.trim().to_ascii_lowercase(),
            auth_modes: vec![auth_mode],
            capabilities: server.capabilities,
            verified_origin: origin,
            install_preview: CatalogInstallPreview {
                connection_kind: CatalogConnectionKind::Mcp,
                pinned_origins: vec![validated_endpoint.as_str().to_owned()],
                requires_tool_review: true,
                default_enabled: false,
                operations: Vec::new(),
            },
        };
        entry.validate()?;
        entries.push(entry);
    }
    Ok(entries)
}

#[async_trait]
pub trait McpDirectoryFetcher: Send + Sync {
    async fn fetch_index(&self, index_url: &str) -> IntegrationResult<Vec<u8>>;
}

struct CachedIndex {
    fetched_at: Instant,
    entries: Vec<CatalogEntry>,
}

/// Public MCP directory [`CatalogSource`] with TTL cache and offline empty fallback.
pub struct McpDirectorySource {
    index_url: Option<String>,
    fetcher: Arc<dyn McpDirectoryFetcher>,
    cache_ttl: Duration,
    cache: RwLock<Option<CachedIndex>>,
}

impl McpDirectorySource {
    pub fn new(
        index_url: Option<String>,
        fetcher: Arc<dyn McpDirectoryFetcher>,
        cache_ttl: Duration,
    ) -> Self {
        let normalized = index_url
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        Self {
            index_url: normalized,
            fetcher,
            cache_ttl,
            cache: RwLock::new(None),
        }
    }

    pub fn offline(fetcher: Arc<dyn McpDirectoryFetcher>) -> Self {
        Self::new(None, fetcher, DEFAULT_MCP_DIRECTORY_CACHE_TTL)
    }

    pub fn invalidate_cache(&self) {
        if let Ok(mut guard) = self.cache.write() {
            *guard = None;
        }
    }
}

#[async_trait]
impl CatalogSource for McpDirectorySource {
    fn source_kind(&self) -> CatalogSourceKind {
        CatalogSourceKind::McpDirectory
    }

    async fn list_entries(&self) -> IntegrationResult<Vec<CatalogEntry>> {
        let Some(url) = self.index_url.as_deref() else {
            return Ok(Vec::new());
        };
        if let Ok(guard) = self.cache.read()
            && let Some(cached) = guard.as_ref()
            && cached.fetched_at.elapsed() < self.cache_ttl
        {
            return Ok(cached.entries.clone());
        }
        let bytes = self.fetcher.fetch_index(url).await?;
        let entries = parse_mcp_directory_index(&bytes)?;
        if let Ok(mut guard) = self.cache.write() {
            *guard = Some(CachedIndex {
                fetched_at: Instant::now(),
                entries: entries.clone(),
            });
        }
        Ok(entries)
    }
}
