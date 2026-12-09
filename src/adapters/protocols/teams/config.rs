//! Microsoft Teams / Azure Bot Framework deployment configuration and strict `serviceUrl`
//! allowlist validation.
//!
//! Enforces SSRF protection for Teams Bot Connector `serviceUrl` values: in production, only
//! HTTPS URLs whose domain is an exact or subdomain match (on a label boundary) of an allowlisted
//! Microsoft host are permitted. The default list covers the commercial-cloud Teams connector
//! (`smba.trafficmanager.net`, the host Teams actually sends), Bot Framework
//! (`botframework.com`), and the Teams government clouds (`teams.microsoft.com`,
//! `teams.microsoft.us`). Only the exact `smba` profile is listed under `trafficmanager.net`,
//! because anyone can create other `*.trafficmanager.net` profiles. HTTP, IP literals, userinfo,
//! query strings, fragments, and arbitrary/internal domains are refused.

use std::time::Duration;

use secrecy::SecretString;
use url::{Host, Url};

use crate::application::workflow::http::{HttpOrigin, HttpPath};

pub const DEFAULT_TEAMS_OPENID_CONFIG_URL: &str =
    "https://login.botframework.com/v1/.well-known/openidconfiguration";
pub const DEFAULT_TEAMS_TOKEN_URL_TEMPLATE: &str =
    "https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token";
/// Where the tenant goes in `TEAMS_TOKEN_URL`.
pub const TENANT_PLACEHOLDER: &str = "{tenant_id}";
pub const DEFAULT_TEAMS_OAUTH_SCOPE: &str = "https://api.botframework.com/.default";
pub const DEFAULT_TEAMS_JWKS_CACHE_TTL: Duration = Duration::from_secs(12 * 60 * 60);
pub const DEFAULT_TEAMS_JWKS_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
pub const DEFAULT_TEAMS_ADMIN_CONSENT_BASE_URL: &str = "https://login.microsoftonline.com";

pub const DEFAULT_TEAMS_ALLOWED_SERVICE_HOSTS: &[&str] = &[
    "smba.trafficmanager.net",
    "botframework.com",
    "teams.microsoft.com",
    "teams.microsoft.us",
];

pub const DEFAULT_TEAMS_ALLOWED_ISSUERS: &[&str] = &[
    "https://api.botframework.com",
    "https://sts.windows.net/d6d49420-f39b-4df7-a1dc-d59a935871db/",
    "https://login.microsoftonline.com/d6d49420-f39b-4df7-a1dc-d59a935871db/v2.0",
];

#[derive(Debug, Clone)]
pub struct TeamsAppConfig {
    pub app_id: Option<String>,
    pub client_secret: Option<SecretString>,
    pub openid_config_url: String,
    pub token_url_template: String,
    pub oauth_scope: String,
    pub admin_consent_base_url: String,
    pub allowed_service_hosts: Vec<String>,
    pub allowed_issuers: Vec<String>,
    pub jwks_cache_ttl: Duration,
    pub jwks_refresh_cooldown: Duration,
    pub redirect_uri: Option<String>,
    /// Never enabled from environment variables in production. Only test constructors may allow
    /// loopback HTTP `serviceUrl` values for local axum test doubles.
    allow_insecure_http_for_tests: bool,
}

impl TeamsAppConfig {
    /// Loads optional Microsoft Teams / Bot Framework configuration from environment variables.
    /// Absent credentials leave Teams disabled without failing server startup.
    pub fn from_env(app_domain_name: &str) -> Self {
        let app_id = non_empty_env("TEAMS_APP_ID");
        let client_secret = non_empty_env("TEAMS_CLIENT_SECRET").map(SecretString::from);
        let openid_config_url = non_empty_env("TEAMS_OPENID_CONFIG_URL")
            .unwrap_or_else(|| DEFAULT_TEAMS_OPENID_CONFIG_URL.to_string());
        let token_url_template = non_empty_env("TEAMS_TOKEN_URL")
            .unwrap_or_else(|| DEFAULT_TEAMS_TOKEN_URL_TEMPLATE.to_string());
        // A fixed-authority token URL would let any valid app secret pass the tenant proof that
        // connecting an installation relies on (finding 01 #3).
        assert!(
            token_url_template.contains(TENANT_PLACEHOLDER),
            "TEAMS_TOKEN_URL must contain {TENANT_PLACEHOLDER}"
        );
        let oauth_scope = non_empty_env("TEAMS_OAUTH_SCOPE")
            .unwrap_or_else(|| DEFAULT_TEAMS_OAUTH_SCOPE.to_string());
        let allowed_service_hosts = non_empty_env("TEAMS_ALLOWED_SERVICE_HOSTS")
            .map(|raw| {
                raw.split(',')
                    .map(|part| part.trim().trim_end_matches('.').to_ascii_lowercase())
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
            })
            .filter(|hosts| !hosts.is_empty())
            .unwrap_or_else(|| {
                DEFAULT_TEAMS_ALLOWED_SERVICE_HOSTS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            });

        let redirect_uri = non_empty_env("TEAMS_REDIRECT_URI").or_else(|| {
            let trimmed = app_domain_name.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                None
            } else {
                let host = trimmed
                    .strip_prefix("https://")
                    .or_else(|| trimmed.strip_prefix("http://"))
                    .unwrap_or(trimmed);
                Some(format!("https://{host}/api/integrations/teams/callback"))
            }
        });

        Self {
            app_id,
            client_secret,
            openid_config_url,
            token_url_template,
            oauth_scope,
            admin_consent_base_url: DEFAULT_TEAMS_ADMIN_CONSENT_BASE_URL.to_string(),
            allowed_service_hosts,
            allowed_issuers: DEFAULT_TEAMS_ALLOWED_ISSUERS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            jwks_cache_ttl: DEFAULT_TEAMS_JWKS_CACHE_TTL,
            jwks_refresh_cooldown: DEFAULT_TEAMS_JWKS_REFRESH_COOLDOWN,
            redirect_uri,
            allow_insecure_http_for_tests: false,
        }
    }

    pub fn is_configured(&self) -> bool {
        self.app_id.is_some()
    }

    /// Validates a Teams Bot Connector `serviceUrl` against this configuration's strict host
    /// allowlist and HTTPS rules, returning a normalized base URL without trailing slash.
    pub fn validate_service_url(&self, raw: &str) -> Result<String, String> {
        validate_teams_service_url(
            raw,
            &self.allowed_service_hosts,
            self.allow_insecure_http_for_tests,
        )
    }

    /// Resolves the Entra OAuth token URL for one tenant after strictly validating `tenant_id`
    /// as a canonical Entra UUID so no path/query injection can occur.
    /// The token endpoint of `tenant_id`. A template without `{tenant_id}` is refused: a token
    /// from a fixed authority would not prove anything about the tenant an installation claims.
    pub fn token_url_for_tenant(&self, tenant_id: &str) -> Result<String, String> {
        if !self.token_url_template.contains(TENANT_PLACEHOLDER) {
            return Err(format!(
                "TEAMS_TOKEN_URL must contain {TENANT_PLACEHOLDER} so tokens come from the tenant's own authority."
            ));
        }
        let canonical = canonical_teams_tenant_id(tenant_id)?;
        Ok(self
            .token_url_template
            .replace(TENANT_PLACEHOLDER, &canonical))
    }

    /// Validates an OpenID-discovered `jwks_uri` so a compromised metadata payload cannot redirect
    /// JWKS fetches to arbitrary or insecure origins.
    pub fn validate_jwks_uri(&self, raw: &str) -> Result<String, String> {
        validate_teams_jwks_uri(
            raw,
            &self.openid_config_url,
            self.allow_insecure_http_for_tests,
        )
    }

    /// Test-only constructor pointing OpenID/JWKS, OAuth token, and allowed `serviceUrl` hosts at
    /// a local mock server.
    #[cfg(test)]
    pub fn for_test(
        app_id: Option<String>,
        client_secret: Option<String>,
        openid_config_url: String,
        token_url_template: String,
        allowed_service_hosts: Vec<String>,
        allowed_issuers: Vec<String>,
        allow_insecure_http: bool,
    ) -> Self {
        Self {
            app_id,
            client_secret: client_secret.map(SecretString::from),
            openid_config_url,
            token_url_template,
            oauth_scope: DEFAULT_TEAMS_OAUTH_SCOPE.to_string(),
            admin_consent_base_url: DEFAULT_TEAMS_ADMIN_CONSENT_BASE_URL.to_string(),
            allowed_service_hosts,
            allowed_issuers,
            jwks_cache_ttl: Duration::from_secs(60),
            jwks_refresh_cooldown: Duration::from_secs(1),
            redirect_uri: Some("https://example.test/api/integrations/teams/callback".into()),
            allow_insecure_http_for_tests: allow_insecure_http,
        }
    }
}

/// Strictly validates a Teams `serviceUrl` to prevent SSRF against internal or arbitrary hosts.
///
/// Rules:
/// - Must parse as a valid absolute URL.
/// - Scheme must be `https` (unless `allow_insecure_http` is enabled exclusively in tests).
/// - Must carry no username, password, query string, or fragment.
/// - Host must be an exact or strict subdomain match of `allowed_hosts` (never matching
///   `evilbotframework.com` against `botframework.com`).
/// - When `allow_insecure_http == false`, IP literals (IPv4/IPv6) are unconditionally refused.
pub fn validate_teams_service_url(
    raw: &str,
    allowed_hosts: &[String],
    allow_insecure_http: bool,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return Err("Teams serviceUrl must be a non-empty URL under 512 bytes.".into());
    }
    let lower_raw = trimmed.to_ascii_lowercase();
    if lower_raw.contains("..")
        || lower_raw.contains("%2e")
        || lower_raw.contains("%2f")
        || lower_raw.contains("%5c")
        || trimmed.contains('\\')
    {
        return Err("Teams serviceUrl path must not contain traversal segments.".into());
    }
    let parsed =
        Url::parse(trimmed).map_err(|_| "Teams serviceUrl is not a valid URL.".to_string())?;
    let scheme = parsed.scheme();
    if scheme != "https" && !(allow_insecure_http && scheme == "http") {
        return Err("Teams serviceUrl must use HTTPS.".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Teams serviceUrl must not embed credentials.".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("Teams serviceUrl must not include query parameters or fragments.".into());
    }

    let host_str = match parsed.host() {
        Some(Host::Domain(domain)) => {
            if domain.starts_with('.') {
                return Err("Teams serviceUrl host must not start with a dot.".into());
            }
            domain.trim_end_matches('.').to_ascii_lowercase()
        }
        Some(Host::Ipv4(ip)) if allow_insecure_http => ip.to_string(),
        Some(Host::Ipv6(ip)) if allow_insecure_http => ip.to_string(),
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => {
            return Err("Teams serviceUrl must not target an IP literal.".into());
        }
        None => return Err("Teams serviceUrl must specify a host.".into()),
    };

    if host_str.is_empty() {
        return Err("Teams serviceUrl must specify a non-empty host.".into());
    }

    if !allow_insecure_http {
        if let Some(port) = parsed.port()
            && port != 443
        {
            return Err("Teams serviceUrl must use standard HTTPS port 443.".into());
        }
        if is_reserved_or_internal_host(&host_str) {
            return Err("Teams serviceUrl cannot target localhost or internal hostnames.".into());
        }
    }

    let allowed = allowed_hosts.iter().any(|allowed_host| {
        let pattern = allowed_host
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if pattern.is_empty() {
            return false;
        }
        host_str == pattern || host_str.ends_with(&format!(".{pattern}"))
    });
    if !allowed {
        return Err(format!(
            "Teams serviceUrl host '{host_str}' is not on the Bot Framework allowlist."
        ));
    }

    let path = parsed.path().trim_end_matches('/');
    let lower_path = path.to_ascii_lowercase();
    if path.contains("..") || lower_path.contains("%2e") || lower_path.contains("%2f") {
        return Err("Teams serviceUrl path must not contain traversal segments.".into());
    }

    let formatted_host = match parsed.host() {
        Some(Host::Ipv6(_)) => format!("[{host_str}]"),
        _ => host_str,
    };
    let mut normalized = format!("{scheme}://{formatted_host}");
    if let Some(port) = parsed.port() {
        normalized.push(':');
        normalized.push_str(&port.to_string());
    }
    if !path.is_empty() && path != "/" {
        normalized.push_str(path);
    }
    Ok(normalized)
}

/// Parses and canonicalizes a Microsoft Entra tenant ID as a lowercase hyphenated UUID.
pub fn canonical_teams_tenant_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    uuid::Uuid::parse_str(trimmed)
        .map(|u| u.to_string())
        .map_err(|_| "Microsoft 365 tenant_id must be a valid Entra tenant UUID.".into())
}

const ALLOWED_JWKS_HOSTS: &[&str] = &[
    "login.botframework.com",
    "login.microsoftonline.com",
    "login.windows.net",
];

/// Validates the `jwks_uri` discovered from OpenID metadata against scheme, userinfo, and host
/// pinning rules (either same host as `openid_config_url` or an allowlisted Microsoft identity
/// host).
pub fn validate_teams_jwks_uri(
    raw: &str,
    openid_config_url: &str,
    allow_insecure_http: bool,
) -> Result<String, String> {
    let parsed = Url::parse(raw.trim()).map_err(|_| "Invalid Teams jwks_uri URL.".to_string())?;
    if parsed.scheme() != "https" && !(allow_insecure_http && parsed.scheme() == "http") {
        return Err("Teams jwks_uri must use HTTPS.".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Teams jwks_uri must not embed credentials.".into());
    }
    if parsed.fragment().is_some() {
        return Err("Teams jwks_uri must not include fragments.".into());
    }
    let jwks_host = match parsed.host() {
        Some(Host::Domain(d)) if !d.starts_with('.') => {
            d.trim_end_matches('.').to_ascii_lowercase()
        }
        Some(Host::Ipv4(ip)) if allow_insecure_http => ip.to_string(),
        Some(Host::Ipv6(ip)) if allow_insecure_http => ip.to_string(),
        _ => return Err("Teams jwks_uri host is invalid.".into()),
    };
    let openid_host = Url::parse(openid_config_url)
        .ok()
        .and_then(|u| match u.host() {
            Some(Host::Domain(d)) => Some(d.trim_end_matches('.').to_ascii_lowercase()),
            Some(Host::Ipv4(ip)) if allow_insecure_http => Some(ip.to_string()),
            Some(Host::Ipv6(ip)) if allow_insecure_http => Some(ip.to_string()),
            _ => None,
        });
    let host_ok = openid_host.as_deref() == Some(jwks_host.as_str())
        || ALLOWED_JWKS_HOSTS
            .iter()
            .any(|allowed| jwks_host == *allowed || jwks_host.ends_with(&format!(".{allowed}")));
    if !host_ok {
        return Err(format!(
            "Teams jwks_uri host '{jwks_host}' is not pinned to OpenID origin or Microsoft login hosts."
        ));
    }
    Ok(parsed.to_string())
}

/// Splits an absolute URL into `(HttpOrigin, HttpPath)` for [`crate::adapters::protocols::chat_kit::ChatHttpClient`].
pub fn split_url_origin_and_path(raw: &str) -> Result<(HttpOrigin, HttpPath), String> {
    let parsed = Url::parse(raw).map_err(|_| "Invalid absolute URL".to_string())?;
    let scheme = parsed.scheme();
    let host = parsed
        .host_str()
        .ok_or_else(|| "URL missing host".to_string())?;
    let mut origin_str = format!("{scheme}://{host}");
    if let Some(port) = parsed.port() {
        origin_str.push(':');
        origin_str.push_str(&port.to_string());
    }
    let origin = HttpOrigin::parse(&origin_str).map_err(|err| err.to_string())?;

    let mut path_str = parsed.path().to_string();
    if path_str.is_empty() {
        path_str.push('/');
    }
    if let Some(query) = parsed.query() {
        path_str.push('?');
        path_str.push_str(query);
    }
    let path = HttpPath::parse(&path_str).map_err(|err| err.to_string())?;
    Ok((origin, path))
}

fn is_reserved_or_internal_host(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || !host.contains('.')
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding 01 #3: the credential proof must ask the claimed tenant's own authority, so a
    /// template without `{tenant_id}` is refused rather than silently asking a fixed one.
    #[test]
    fn teams_token_url_requires_the_tenant_placeholder() {
        let mut config = TeamsAppConfig::for_test(
            Some("app".into()),
            None,
            "https://login.botframework.com/v1/.well-known/openidconfiguration".into(),
            "https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token".into(),
            vec![],
            vec![],
            false,
        );
        assert_eq!(
            config
                .token_url_for_tenant("AAAAAAAA-1111-2222-3333-BBBBBBBBBBBB")
                .unwrap(),
            "https://login.microsoftonline.com/aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb/oauth2/v2.0/token"
        );
        config.token_url_template =
            "https://login.microsoftonline.com/botframework.com/oauth2/v2.0/token".into();
        assert!(
            config
                .token_url_for_tenant("aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb")
                .is_err()
        );
    }

    #[test]
    fn teams_service_url_allowlist_accepts_microsoft_subdomains_and_refuses_ssrf_targets() {
        let allowed: Vec<String> = DEFAULT_TEAMS_ALLOWED_SERVICE_HOSTS
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        // The commercial-cloud Teams connector host is accepted by default (finding 01 #5)...
        assert_eq!(
            validate_teams_service_url("https://smba.trafficmanager.net/amer/", &allowed, false)
                .unwrap(),
            "https://smba.trafficmanager.net/amer"
        );
        assert_eq!(
            validate_teams_service_url(
                "https://smba.infra.gov.teams.microsoft.us/teams/",
                &allowed,
                false
            )
            .unwrap(),
            "https://smba.infra.gov.teams.microsoft.us/teams"
        );
        // ...but other Traffic Manager profiles, which anyone can create, are not.
        assert!(
            validate_teams_service_url("https://evil.trafficmanager.net/amer/", &allowed, false)
                .is_err()
        );
        assert!(
            validate_teams_service_url("https://xsmba.trafficmanager.net/amer/", &allowed, false)
                .is_err()
        );
        assert_eq!(
            validate_teams_service_url("https://smba.botframework.com/amer/", &allowed, false)
                .unwrap(),
            "https://smba.botframework.com/amer"
        );
        assert_eq!(
            validate_teams_service_url("https://api.teams.microsoft.com/", &allowed, false)
                .unwrap(),
            "https://api.teams.microsoft.com"
        );
        // Suffix-spoofing attack must fail.
        assert!(
            validate_teams_service_url("https://evilbotframework.com/", &allowed, false).is_err()
        );
        // Plain HTTP must fail in production mode.
        assert!(
            validate_teams_service_url("http://smba.botframework.com/", &allowed, false).is_err()
        );
        // IP literals and metadata endpoints must fail.
        assert!(validate_teams_service_url("https://169.254.169.254/", &allowed, false).is_err());
        assert!(validate_teams_service_url("https://127.0.0.1/", &allowed, false).is_err());
        assert!(validate_teams_service_url("https://localhost/", &allowed, false).is_err());
        // Embedded credentials or query strings must fail.
        assert!(
            validate_teams_service_url("https://user:pass@smba.botframework.com/", &allowed, false)
                .is_err()
        );
        assert!(
            validate_teams_service_url("https://smba.botframework.com/?x=1", &allowed, false)
                .is_err()
        );
        // Leading dot, percent-encoded traversal, and non-443 ports must fail in production.
        assert!(validate_teams_service_url("https://.botframework.com/", &allowed, false).is_err());
        assert!(
            validate_teams_service_url(
                "https://smba.botframework.com/%2e%2e/secret",
                &allowed,
                false
            )
            .is_err()
        );
        assert!(
            validate_teams_service_url("https://smba.botframework.com:8443/", &allowed, false)
                .is_err()
        );

        // OpenID jwks_uri host/scheme pinning (WM-P03-B1-R1-F5).
        assert!(
            validate_teams_jwks_uri(
                "https://login.botframework.com/v1/.well-known/keys",
                DEFAULT_TEAMS_OPENID_CONFIG_URL,
                false
            )
            .is_ok()
        );
        assert!(
            validate_teams_jwks_uri(
                "https://evil.example.com/keys.json",
                DEFAULT_TEAMS_OPENID_CONFIG_URL,
                false
            )
            .is_err()
        );
        assert!(
            validate_teams_jwks_uri(
                "http://login.botframework.com/v1/.well-known/keys",
                DEFAULT_TEAMS_OPENID_CONFIG_URL,
                false
            )
            .is_err()
        );
        assert!(canonical_teams_tenant_id("abc/../../evil?x=1").is_err());
        assert_eq!(
            canonical_teams_tenant_id("AAAAAAAA-1111-2222-3333-BBBBBBBBBBBB").unwrap(),
            "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb"
        );
    }
}
