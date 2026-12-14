//! Deployment-level Slack App settings (OAuth client credentials, signing secret, API origin).
//!
//! Per-workspace bot tokens live strictly in encrypted `integration_credentials` (`enc:v2`),
//! never here.

use std::env;

use secrecy::SecretString;

use crate::{
    adapters::protocols::chat_kit::DEFAULT_WEBHOOK_REPLAY_WINDOW_SECS,
    application::workflow::http::{HttpOrigin, HttpPath},
};

pub const DEFAULT_SLACK_API_ORIGIN: &str = "https://slack.com";
pub const DEFAULT_SLACK_OAUTH_AUTHORIZE_URL: &str = "https://slack.com/oauth/v2/authorize";

/// Default Slack bot scopes requested during workspace installation.
pub const DEFAULT_SLACK_BOT_SCOPES: &[&str] = &[
    "app_mentions:read",
    "channels:history",
    "channels:read",
    "chat:write",
    "groups:history",
    "groups:read",
    "im:history",
    "im:read",
    "im:write",
    "users:read",
    "users:read.email",
];

#[derive(Clone, Debug)]
pub struct SlackAppConfig {
    pub client_id: Option<String>,
    pub client_secret: Option<SecretString>,
    /// The Slack app's signing secret. Every Events API and interactivity request, from every
    /// workspace, is verified with it before its body is parsed; required with OAuth.
    pub signing_secret: Option<SecretString>,
    pub api_origin: HttpOrigin,
    pub oauth_authorize_url: String,
    pub redirect_uri: Option<String>,
    pub webhook_max_age_secs: u64,
    pub bot_scopes: Vec<String>,
}

impl Default for SlackAppConfig {
    fn default() -> Self {
        Self {
            client_id: None,
            client_secret: None,
            signing_secret: None,
            api_origin: HttpOrigin::parse(DEFAULT_SLACK_API_ORIGIN)
                .expect("default Slack API origin is valid"),
            oauth_authorize_url: DEFAULT_SLACK_OAUTH_AUTHORIZE_URL.to_string(),
            redirect_uri: None,
            webhook_max_age_secs: DEFAULT_WEBHOOK_REPLAY_WINDOW_SECS,
            bot_scopes: DEFAULT_SLACK_BOT_SCOPES
                .iter()
                .map(|scope| (*scope).to_string())
                .collect(),
        }
    }
}

impl SlackAppConfig {
    pub fn from_env(app_domain_name: &str) -> Self {
        Self::from_values(
            app_domain_name,
            non_empty_var("SLACK_CLIENT_ID"),
            non_empty_var("SLACK_CLIENT_SECRET"),
            non_empty_var("SLACK_SIGNING_SECRET"),
            non_empty_var("SLACK_API_ORIGIN"),
            non_empty_var("SLACK_OAUTH_REDIRECT_URI"),
            non_empty_var("SLACK_WEBHOOK_MAX_AGE_SECS"),
        )
    }

    pub fn from_values(
        app_domain_name: &str,
        client_id: Option<String>,
        client_secret: Option<String>,
        signing_secret: Option<String>,
        api_origin: Option<String>,
        redirect_uri: Option<String>,
        webhook_max_age_secs: Option<String>,
    ) -> Self {
        assert!(
            client_id.is_some() == client_secret.is_some(),
            "SLACK_CLIENT_ID and SLACK_CLIENT_SECRET must either both be set or both be absent"
        );
        // Every Slack request is verified with the app's signing secret, so installing workspaces
        // without one would accept installs whose events are then all refused (finding 01 #11).
        assert!(
            client_id.is_none() || signing_secret.is_some(),
            "SLACK_SIGNING_SECRET must be set when SLACK_CLIENT_ID is set"
        );
        let api_origin_raw = api_origin.unwrap_or_else(|| DEFAULT_SLACK_API_ORIGIN.to_string());
        let api_origin = HttpOrigin::parse(&api_origin_raw)
            .unwrap_or_else(|_| panic!("SLACK_API_ORIGIN must be a valid http(s) origin"));
        assert!(
            api_origin.as_str().starts_with("https://"),
            "SLACK_API_ORIGIN must use https"
        );
        let webhook_max_age_secs = match webhook_max_age_secs {
            Some(raw) => {
                let parsed: u64 = raw
                    .parse()
                    .expect("SLACK_WEBHOOK_MAX_AGE_SECS must be a positive integer");
                assert!(parsed > 0, "SLACK_WEBHOOK_MAX_AGE_SECS must be positive");
                parsed
            }
            None => DEFAULT_WEBHOOK_REPLAY_WINDOW_SECS,
        };
        let redirect_uri = redirect_uri.or_else(|| {
            client_id.as_ref().map(|_| {
                let scheme = if is_local(app_domain_name) {
                    "http"
                } else {
                    "https"
                };
                format!("{scheme}://{app_domain_name}/api/integrations/slack/oauth/callback")
            })
        });
        Self {
            client_id,
            client_secret: client_secret.map(SecretString::from),
            signing_secret: signing_secret.map(SecretString::from),
            api_origin,
            oauth_authorize_url: DEFAULT_SLACK_OAUTH_AUTHORIZE_URL.to_string(),
            redirect_uri,
            webhook_max_age_secs,
            bot_scopes: DEFAULT_SLACK_BOT_SCOPES
                .iter()
                .map(|scope| (*scope).to_string())
                .collect(),
        }
    }

    pub fn oauth_configured(&self) -> bool {
        self.client_id.is_some() && self.client_secret.is_some()
    }

    /// Validates a Slack interactivity `response_url` strictly before sending an ephemeral reply:
    /// requires a valid URL with no userinfo or fragment, a non-empty `/` path, and either
    /// `https` with exact host `hooks.slack.com` (default port 443) or an exact scheme+host+port
    /// match against `self.api_origin` (for local mock test servers).
    pub fn validate_response_url(&self, raw: &str) -> Result<(HttpOrigin, HttpPath), String> {
        let parsed = reqwest::Url::parse(raw.trim())
            .map_err(|e| format!("Invalid Slack response_url: {e}"))?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err("Slack response_url must not contain userinfo".into());
        }
        if parsed.fragment().is_some() {
            return Err("Slack response_url must not contain a fragment".into());
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| "Slack response_url is missing a host".to_string())?;
        let raw_origin = match parsed.port() {
            Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
            None => format!("{}://{host}", parsed.scheme()),
        };
        let origin = HttpOrigin::parse(&raw_origin)
            .map_err(|e| format!("Invalid Slack response_url origin: {e}"))?;
        let is_production_hooks = parsed.scheme() == "https"
            && host.eq_ignore_ascii_case("hooks.slack.com")
            && parsed.port().is_none_or(|port| port == 443);
        let matches_configured_origin = origin.as_str() == self.api_origin.as_str();
        if !is_production_hooks && !matches_configured_origin {
            return Err(format!(
                "Slack response_url origin '{raw_origin}' is not permitted"
            ));
        }
        let raw_path = match parsed.query() {
            Some(query) => format!("{}?{query}", parsed.path()),
            None => parsed.path().to_string(),
        };
        if raw_path.len() <= 1 || !raw_path.starts_with('/') {
            return Err("Slack response_url path must be non-empty".into());
        }
        let path = HttpPath::parse(&raw_path)
            .map_err(|e| format!("Invalid Slack response_url path: {e}"))?;
        Ok((origin, path))
    }
}

fn non_empty_var(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn is_local(domain: &str) -> bool {
    let host = domain.split(':').next().unwrap_or(domain);
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding 01 #11: every Slack request is verified with the app's signing secret, so OAuth
    /// installs without one would accept workspaces whose events are all refused.
    #[test]
    #[should_panic(expected = "SLACK_SIGNING_SECRET must be set when SLACK_CLIENT_ID is set")]
    fn slack_oauth_without_a_signing_secret_refuses_to_start() {
        let _ = SlackAppConfig::from_values(
            "app.example.test",
            Some("client".into()),
            Some("secret".into()),
            None,
            None,
            None,
            None,
        );
    }

    #[test]
    fn slack_without_oauth_needs_no_signing_secret() {
        let config =
            SlackAppConfig::from_values("app.example.test", None, None, None, None, None, None);
        assert!(!config.oauth_configured());
    }

    #[test]
    fn validate_response_url_enforces_exact_slack_or_test_origin() {
        let prod =
            SlackAppConfig::from_values("app.example.test", None, None, None, None, None, None);
        let (origin, path) = prod
            .validate_response_url("https://hooks.slack.com/actions/T1/123/abc?foo=1")
            .expect("valid production response_url");
        assert_eq!(origin.as_str(), "https://hooks.slack.com");
        assert_eq!(path.as_str(), "/actions/T1/123/abc?foo=1");

        for bad in [
            "http://hooks.slack.com/actions/T1/123/abc",
            "https://hooks.slack.com.evil.test/actions/T1/123/abc",
            "https://evil.test/hooks.slack.com/actions/T1/123/abc",
            "https://user@hooks.slack.com/actions/T1/123/abc",
            "https://hooks.slack.com/actions/T1/123/abc#frag",
            "https://hooks.slack.com:8443/actions/T1/123/abc",
            "https://hooks.slack.com",
            "not-a-url",
        ] {
            assert!(
                prod.validate_response_url(bad).is_err(),
                "must reject spoofed or malformed response_url: {bad}"
            );
        }

        let local_origin = HttpOrigin::parse("http://127.0.0.1:41234").unwrap();
        let local = SlackAppConfig {
            api_origin: local_origin,
            signing_secret: Some(SecretString::from("secret".to_string())),
            ..Default::default()
        };
        let (mock_origin, mock_path) = local
            .validate_response_url("http://127.0.0.1:41234/response/abc")
            .expect("matching test api_origin");
        assert_eq!(mock_origin.as_str(), "http://127.0.0.1:41234");
        assert_eq!(mock_path.as_str(), "/response/abc");
        assert!(
            local
                .validate_response_url("http://127.0.0.1:41235/response/abc")
                .is_err(),
            "wrong port on test origin must be rejected"
        );
    }
}
