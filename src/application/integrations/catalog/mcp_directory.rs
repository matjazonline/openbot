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
    time::Duration,
};
use tokio::time::Instant;

pub const MAX_MCP_DIRECTORY_BYTES: usize = 1024 * 1024;
pub const MAX_MCP_DIRECTORY_ENTRIES: usize = 512;
pub const DEFAULT_MCP_DIRECTORY_CACHE_TTL: Duration = Duration::from_secs(300);
/// How long a failed fetch is remembered: a directory that is down costs one fetch per interval
/// rather than one per catalog view (finding 02 #9).
pub const MCP_DIRECTORY_FAILURE_TTL: Duration = Duration::from_secs(60);
/// The longest a directory fetch may hold up a catalog view; past it, the view shows the other
/// sources and the failure is cached.
pub const MCP_DIRECTORY_FETCH_DEADLINE: Duration = Duration::from_secs(5);

/// Entries stay raw JSON here and are decoded one at a time, so an entry of the wrong shape
/// costs that entry rather than the directory (FC-P02-F9).
#[derive(Debug, Clone, Deserialize)]
struct RawMcpDirectoryIndex {
    servers: Vec<serde_json::Value>,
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
    let total = index.servers.len();
    let entries: Vec<CatalogEntry> = index
        .servers
        .into_iter()
        .filter_map(|server| {
            serde_json::from_value::<RawMcpDirectoryServer>(server)
                .map_err(|_| IntegrationError::Invalid)
                .and_then(parse_mcp_directory_entry)
                .ok()
        })
        .collect();
    // One bad entry costs that entry, not the directory (finding 02 #9).
    if entries.len() < total {
        tracing::warn!(
            skipped = total - entries.len(),
            total,
            "MCP directory entries skipped as invalid"
        );
    }
    Ok(entries)
}

fn parse_mcp_directory_entry(server: RawMcpDirectoryServer) -> IntegrationResult<CatalogEntry> {
    if crate::application::integrations::manifests::reserved_google_mcp(&server.endpoint_url) {
        return Err(IntegrationError::Denied);
    }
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
    Ok(entry)
}

#[async_trait]
pub trait McpDirectoryFetcher: Send + Sync {
    async fn fetch_index(&self, index_url: &str) -> IntegrationResult<Vec<u8>>;
}

struct CachedIndex {
    fetched_at: Instant,
    /// A failure is cached too, for [`MCP_DIRECTORY_FAILURE_TTL`].
    entries: IntegrationResult<Vec<CatalogEntry>>,
}

/// Public MCP directory [`CatalogSource`] with TTL cache and offline empty fallback.
pub struct McpDirectorySource {
    index_url: Option<String>,
    fetcher: Arc<dyn McpDirectoryFetcher>,
    cache_ttl: Duration,
    cache: RwLock<Option<CachedIndex>>,
    /// Held while a fetch runs, so concurrent cache misses wait for that one fetch instead of
    /// each making their own.
    refresh: tokio::sync::Mutex<()>,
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
            refresh: tokio::sync::Mutex::new(()),
        }
    }

    fn fresh(&self) -> Option<IntegrationResult<Vec<CatalogEntry>>> {
        let guard = self.cache.read().ok()?;
        let cached = guard.as_ref()?;
        let ttl = match cached.entries {
            Ok(_) => self.cache_ttl,
            Err(_) => MCP_DIRECTORY_FAILURE_TTL,
        };
        (cached.fetched_at.elapsed() < ttl).then(|| cached.entries.clone())
    }

    async fn fetch(&self, url: &str) -> IntegrationResult<Vec<CatalogEntry>> {
        match tokio::time::timeout(MCP_DIRECTORY_FETCH_DEADLINE, self.fetcher.fetch_index(url))
            .await
        {
            Ok(Ok(bytes)) => parse_mcp_directory_index(&bytes),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(IntegrationError::Unavailable),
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
        if let Some(cached) = self.fresh() {
            return cached;
        }
        let _refresh = self.refresh.lock().await;
        // Another caller may have refreshed while this one waited.
        if let Some(cached) = self.fresh() {
            return cached;
        }
        let entries = self.fetch(url).await;
        if let Ok(mut guard) = self.cache.write() {
            *guard = Some(CachedIndex {
                fetched_at: Instant::now(),
                entries: entries.clone(),
            });
        }
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ScriptedDirectory {
        calls: AtomicUsize,
        delay: Duration,
        reply: IntegrationResult<Vec<u8>>,
    }

    #[async_trait]
    impl McpDirectoryFetcher for ScriptedDirectory {
        async fn fetch_index(&self, _index_url: &str) -> IntegrationResult<Vec<u8>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            self.reply.clone()
        }
    }

    fn index(endpoints: &[&str]) -> Vec<u8> {
        let servers: Vec<_> = endpoints
            .iter()
            .enumerate()
            .map(|(i, endpoint)| {
                serde_json::json!({
                    "id": format!("srv-{i}"),
                    "display_name": format!("Server {i}"),
                    "description": "A server",
                    "endpoint_url": endpoint
                })
            })
            .collect();
        serde_json::json!({ "servers": servers })
            .to_string()
            .into_bytes()
    }

    fn source(
        delay: Duration,
        reply: IntegrationResult<Vec<u8>>,
    ) -> (Arc<McpDirectorySource>, Arc<ScriptedDirectory>) {
        let fetcher = Arc::new(ScriptedDirectory {
            calls: AtomicUsize::new(0),
            delay,
            reply,
        });
        let source = Arc::new(McpDirectorySource::new(
            Some("https://directory.example.com/index.json".into()),
            fetcher.clone(),
            DEFAULT_MCP_DIRECTORY_CACHE_TTL,
        ));
        (source, fetcher)
    }

    impl ScriptedDirectory {
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    /// Finding 02 #9: concurrent catalog views on a cold cache share one fetch.
    #[tokio::test(start_paused = true)]
    async fn concurrent_cache_misses_share_one_fetch() {
        let (source, fetcher) = source(
            Duration::from_millis(500),
            Ok(index(&["https://mcp.example.com/sse"])),
        );
        let views: Vec<_> = (0..8)
            .map(|_| {
                let source = source.clone();
                tokio::spawn(async move { source.list_entries().await })
            })
            .collect();
        for view in views {
            assert_eq!(view.await.unwrap().unwrap().len(), 1);
        }
        assert_eq!(fetcher.calls(), 1);
    }

    /// Finding 02 #9: a failure is cached for a short while, and a fetch that outlasts its
    /// deadline fails instead of holding the view up.
    #[tokio::test(start_paused = true)]
    async fn failures_and_overdue_fetches_are_cached_briefly() {
        let (down, down_fetcher) = source(Duration::ZERO, Err(IntegrationError::Unavailable));
        for _ in 0..3 {
            assert_eq!(
                down.list_entries().await.unwrap_err(),
                IntegrationError::Unavailable
            );
        }
        assert_eq!(down_fetcher.calls(), 1, "one fetch per failure interval");
        tokio::time::advance(MCP_DIRECTORY_FAILURE_TTL).await;
        assert!(down.list_entries().await.is_err());
        assert_eq!(
            down_fetcher.calls(),
            2,
            "retried once the failure has expired"
        );

        let (blackholed, blackholed_fetcher) = source(
            MCP_DIRECTORY_FETCH_DEADLINE * 10,
            Ok(index(&["https://mcp.example.com/sse"])),
        );
        let started = tokio::time::Instant::now();
        assert_eq!(
            blackholed.list_entries().await.unwrap_err(),
            IntegrationError::Unavailable
        );
        assert_eq!(started.elapsed(), MCP_DIRECTORY_FETCH_DEADLINE);
        assert!(blackholed.list_entries().await.is_err());
        assert_eq!(blackholed_fetcher.calls(), 1);
    }

    /// Finding 02 #9: one bad entry costs that entry, not the directory.
    #[test]
    fn invalid_entries_are_skipped() {
        let mut raw: serde_json::Value = serde_json::from_slice(&index(&[
            "https://mcp.example.com/sse",
            "https://127.0.0.1/mcp",
            "http://plain.example.com/mcp",
        ]))
        .unwrap();
        let servers = raw["servers"].as_array_mut().unwrap();
        // Entries of the wrong shape: a missing field, an unknown auth mode, not an object.
        servers.push(
            serde_json::json!({"id": "no-endpoint", "display_name": "X", "description": "X"}),
        );
        servers.push(serde_json::json!({
            "id": "odd-auth", "display_name": "X", "description": "X",
            "endpoint_url": "https://mcp.example.com/other", "auth_mode": "kerberos"
        }));
        servers.push(serde_json::json!("not an entry"));
        let entries = parse_mcp_directory_index(raw.to_string().as_bytes()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_id, "srv-0");
    }
}
