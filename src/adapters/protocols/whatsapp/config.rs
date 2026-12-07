//! WhatsApp Business (Meta Cloud API) configuration, E.164 normalization, and strict Meta media
//! URL allowlist validation.

use secrecy::SecretString;
use url::{Host, Url};

use crate::application::workflow::http::{HttpOrigin, HttpPath};

pub const DEFAULT_WHATSAPP_GRAPH_API_BASE_URL: &str = "https://graph.facebook.com/v21.0";
/// Default hard cap on inbound WhatsApp media downloads (5 MiB).
pub const DEFAULT_WHATSAPP_MAX_MEDIA_BYTES: usize = 5 * 1024 * 1024;
/// Hard ceiling for operator-configured media caps (16 MiB).
pub const HARD_MAX_WHATSAPP_MEDIA_BYTES: usize = 16 * 1024 * 1024;

pub const DEFAULT_WHATSAPP_ALLOWED_MEDIA_HOSTS: &[&str] =
    &["fbsbx.com", "whatsapp.net", "graph.facebook.com"];

#[derive(Debug, Clone)]
pub struct WhatsAppAppConfig {
    pub graph_api_base_url: String,
    pub app_secret: Option<SecretString>,
    pub verify_token: Option<SecretString>,
    pub max_media_bytes: usize,
    pub allowed_media_hosts: Vec<String>,
    /// Never enabled from environment variables in production; test constructors only.
    allow_insecure_http_for_tests: bool,
}

impl WhatsAppAppConfig {
    /// Loads optional WhatsApp Cloud API configuration from environment variables.
    /// Absent credentials leave WhatsApp disabled without failing server startup.
    pub fn from_env() -> Self {
        let graph_api_base_url = non_empty_env("WHATSAPP_GRAPH_API_BASE_URL")
            .unwrap_or_else(|| DEFAULT_WHATSAPP_GRAPH_API_BASE_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        let app_secret = non_empty_env("WHATSAPP_APP_SECRET").map(SecretString::from);
        let verify_token = non_empty_env("WHATSAPP_VERIFY_TOKEN").map(SecretString::from);
        let max_media_bytes = non_empty_env("WHATSAPP_MAX_MEDIA_BYTES")
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n > 0)
            .map(|n| n.min(HARD_MAX_WHATSAPP_MEDIA_BYTES))
            .unwrap_or(DEFAULT_WHATSAPP_MAX_MEDIA_BYTES);
        let allowed_media_hosts = DEFAULT_WHATSAPP_ALLOWED_MEDIA_HOSTS
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        Self {
            graph_api_base_url,
            app_secret,
            verify_token,
            max_media_bytes,
            allowed_media_hosts,
            allow_insecure_http_for_tests: false,
        }
    }

    pub fn validate_media_url(&self, raw: &str) -> Result<String, String> {
        validate_whatsapp_media_url(
            raw,
            &self.allowed_media_hosts,
            self.allow_insecure_http_for_tests,
        )
    }

    #[cfg(test)]
    pub fn for_test(
        graph_api_base_url: String,
        app_secret: Option<String>,
        verify_token: Option<String>,
        max_media_bytes: usize,
        allowed_media_hosts: Vec<String>,
        allow_insecure_http: bool,
    ) -> Self {
        Self {
            graph_api_base_url: graph_api_base_url.trim_end_matches('/').to_string(),
            app_secret: app_secret.map(SecretString::from),
            verify_token: verify_token.map(SecretString::from),
            max_media_bytes,
            allowed_media_hosts,
            allow_insecure_http_for_tests: allow_insecure_http,
        }
    }
}

/// Normalizes a WhatsApp `wa_id` or phone number to canonical E.164 format (`+<digits>`, 7..=15
/// digits per ITU-T E.164). Rejects non-phone strings, letters, and out-of-range lengths.
pub fn normalize_e164_phone(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Phone number cannot be empty.".into());
    }
    let mut digits = String::with_capacity(trimmed.len());
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx == 0 && ch == '+' {
            continue;
        }
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if matches!(ch, ' ' | '-' | '(' | ')') {
            continue;
        } else {
            return Err("Phone number must be a valid E.164 number.".into());
        }
    }
    if !(7..=15).contains(&digits.len()) || digits.starts_with('0') {
        return Err("Phone number must contain 7 to 15 E.164 digits without leading zero.".into());
    }
    Ok(format!("+{digits}"))
}

/// Validates a Meta WhatsApp numeric identifier (`waba_id` or `phone_number_id`) so it can never
/// inject path or query segments into Graph API URLs.
pub fn validate_whatsapp_numeric_id(label: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "WhatsApp {label} must be a numeric identifier (1..=64 ASCII digits)."
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates a Meta Graph API media download URL to prevent SSRF via tampered media responses.
pub fn validate_whatsapp_media_url(
    raw: &str,
    allowed_hosts: &[String],
    allow_insecure_http: bool,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("WhatsApp media URL is empty or exceeds 2048 bytes.".into());
    }
    let lower_raw = trimmed.to_ascii_lowercase();
    if lower_raw.contains("..")
        || lower_raw.contains("%2e")
        || lower_raw.contains("%5c")
        || trimmed.contains('\\')
    {
        return Err("WhatsApp media URL must not contain traversal segments.".into());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "WhatsApp media URL is invalid.".to_string())?;
    let scheme = parsed.scheme();
    if scheme != "https" && !(allow_insecure_http && scheme == "http") {
        return Err("WhatsApp media URL must use HTTPS.".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("WhatsApp media URL must not embed credentials.".into());
    }
    if parsed.fragment().is_some() {
        return Err("WhatsApp media URL must not include a fragment.".into());
    }
    let host_str = match parsed.host() {
        Some(Host::Domain(domain)) => {
            if domain.starts_with('.') {
                return Err("WhatsApp media URL host must not start with a dot.".into());
            }
            domain.trim_end_matches('.').to_ascii_lowercase()
        }
        Some(Host::Ipv4(ip)) if allow_insecure_http => ip.to_string(),
        Some(Host::Ipv6(ip)) if allow_insecure_http => ip.to_string(),
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => {
            return Err("WhatsApp media URL must not target an IP literal.".into());
        }
        None => return Err("WhatsApp media URL missing host.".into()),
    };
    if !allow_insecure_http {
        if let Some(port) = parsed.port()
            && port != 443
        {
            return Err("WhatsApp media URL must use standard HTTPS port 443.".into());
        }
        if host_str == "localhost"
            || host_str.ends_with(".localhost")
            || host_str.ends_with(".local")
            || host_str.ends_with(".internal")
            || !host_str.contains('.')
        {
            return Err("WhatsApp media URL cannot target internal hosts.".into());
        }
    }
    let allowed = allowed_hosts.iter().any(|allowed_host| {
        let pattern = allowed_host
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        !pattern.is_empty() && (host_str == pattern || host_str.ends_with(&format!(".{pattern}")))
    });
    if !allowed {
        return Err(format!(
            "WhatsApp media URL host '{host_str}' is not on the Meta media allowlist."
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

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatsapp_window_config_normalizes_e164_and_enforces_media_allowlist() {
        assert_eq!(normalize_e164_phone("14155550123").unwrap(), "+14155550123");
        assert_eq!(
            normalize_e164_phone("+44 20-7946-0958").unwrap(),
            "+442079460958"
        );
        assert!(normalize_e164_phone("01234567").is_err());
        assert!(normalize_e164_phone("alice@example.com").is_err());
        assert!(normalize_e164_phone("12345").is_err());

        assert!(validate_whatsapp_numeric_id("waba_id", "123456789012345").is_ok());
        assert!(validate_whatsapp_numeric_id("waba_id", "123/../../evil").is_err());

        let allowed: Vec<String> = DEFAULT_WHATSAPP_ALLOWED_MEDIA_HOSTS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert!(
            validate_whatsapp_media_url(
                "https://lookaside.fbsbx.com/whatsapp_business/attachments/?mid=123",
                &allowed,
                false
            )
            .is_ok()
        );
        assert!(validate_whatsapp_media_url("https://evilfbsbx.com/a", &allowed, false).is_err());
        assert!(
            validate_whatsapp_media_url("http://lookaside.fbsbx.com/a", &allowed, false).is_err()
        );
        assert!(
            validate_whatsapp_media_url("https://169.254.169.254/latest", &allowed, false).is_err()
        );
    }
}
