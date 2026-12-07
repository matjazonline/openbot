//! Microsoft Teams Bot Connector HTTP client built strictly on [`ChatHttpClient`] (`guarded_http`),
//! with per-installation single-flight OAuth 2.0 client-credentials token caching.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};

use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{Mutex, RwLock};

use super::config::{TeamsAppConfig, split_url_origin_and_path};
use crate::{
    adapters::protocols::chat_kit::{ChatHttpClient, ChatHttpError, ChatHttpRequest},
    application::workflow::http::{HttpMethod, HttpPath},
    entities::transport::{FailureClass, InstallationId},
    transport::{
        FailureDetail, ProviderSendOutcome,
        chat_kit::{MIN_RETRY_AFTER, delivery::clamp_retry_after},
    },
};

const TOKEN_REFRESH_SAFETY_MARGIN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamsApiError {
    Http(ChatHttpError),
    InvalidServiceUrl(String),
    TokenAcquisitionFailed { class: FailureClass, detail: String },
    InvalidResponse(String),
}

impl TeamsApiError {
    pub fn into_provider_outcome(self) -> ProviderSendOutcome {
        match self {
            Self::Http(err) => err.into_provider_outcome(),
            Self::InvalidServiceUrl(detail) => ProviderSendOutcome::Terminal {
                class: FailureClass::DestinationUnavailable,
                detail: safe_detail(&detail),
            },
            Self::TokenAcquisitionFailed { class, detail } => match class {
                FailureClass::Authentication => ProviderSendOutcome::Terminal {
                    class,
                    detail: safe_detail(&detail),
                },
                FailureClass::RateLimited => ProviderSendOutcome::RetryAfter {
                    retry_after: clamp_retry_after(MIN_RETRY_AFTER),
                    class,
                    detail: safe_detail(&detail),
                },
                _ => ProviderSendOutcome::OutcomeUnknown {
                    class,
                    detail: safe_detail(&detail),
                },
            },
            Self::InvalidResponse(detail) => ProviderSendOutcome::OutcomeUnknown {
                class: FailureClass::ProviderFault,
                detail: safe_detail(&detail),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct TeamsActivityResponse {
    pub id: String,
}

#[derive(Clone)]
struct CachedToken {
    access_token: SecretString,
    expires_at: Instant,
}

#[derive(Deserialize)]
struct EntraTokenResponse {
    access_token: String,
    #[serde(default = "default_expires_in")]
    expires_in: u64,
}

fn default_expires_in() -> u64 {
    3600
}

#[derive(Deserialize)]
struct ActivityIdResponse {
    id: String,
}

/// Teams Bot Connector API client with strict `serviceUrl` re-validation on every send and
/// per-installation single-flight OAuth token refresh.
#[derive(Clone)]
pub struct TeamsBotConnectorClient {
    http: ChatHttpClient,
    config: Arc<TeamsAppConfig>,
    tokens: Arc<RwLock<HashMap<InstallationId, CachedToken>>>,
    refresh_locks: Arc<Mutex<HashMap<InstallationId, Arc<Mutex<()>>>>>,
}

impl TeamsBotConnectorClient {
    pub fn new(http: ChatHttpClient, config: Arc<TeamsAppConfig>) -> Self {
        Self {
            http,
            config,
            tokens: Arc::new(RwLock::new(HashMap::new())),
            refresh_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn config(&self) -> &TeamsAppConfig {
        &self.config
    }

    /// Acquires a valid Bot Framework OAuth bearer token for `installation_id`, coalescing
    /// concurrent misses into a single Entra token request per installation.
    pub async fn acquire_token(
        &self,
        installation_id: InstallationId,
        tenant_id: &str,
        app_id: &str,
        client_secret: &SecretString,
    ) -> Result<SecretString, TeamsApiError> {
        let now = Instant::now();
        {
            let guard = self.tokens.read().await;
            if let Some(entry) = guard.get(&installation_id)
                && entry.expires_at > now + TOKEN_REFRESH_SAFETY_MARGIN
            {
                return Ok(entry.access_token.clone());
            }
        }

        // Single-flight mutex per installation: N concurrent deliveries trigger exactly 1 token
        // exchange instead of stampeding Entra ID.
        let install_lock = {
            let mut locks = self.refresh_locks.lock().await;
            locks
                .entry(installation_id)
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _flight = install_lock.lock().await;

        // Re-check cache inside single-flight lock.
        let now = Instant::now();
        {
            let guard = self.tokens.read().await;
            if let Some(entry) = guard.get(&installation_id)
                && entry.expires_at > now + TOKEN_REFRESH_SAFETY_MARGIN
            {
                return Ok(entry.access_token.clone());
            }
        }

        let token_url = self
            .config
            .token_url_for_tenant(tenant_id)
            .map_err(|detail| TeamsApiError::TokenAcquisitionFailed {
                class: FailureClass::InvalidPayload,
                detail,
            })?;
        let (origin, path) = split_url_origin_and_path(&token_url).map_err(|detail| {
            TeamsApiError::TokenAcquisitionFailed {
                class: FailureClass::InvalidPayload,
                detail,
            }
        })?;

        let form = vec![
            ("grant_type".to_string(), "client_credentials".to_string()),
            ("client_id".to_string(), app_id.to_string()),
            (
                "client_secret".to_string(),
                client_secret.expose_secret().to_string(),
            ),
            ("scope".to_string(), self.config.oauth_scope.clone()),
        ];

        let response = self
            .http
            .send_form(
                ChatHttpRequest {
                    origin,
                    method: HttpMethod::Post,
                    path,
                    headers: BTreeMap::new(),
                    bearer_token: None,
                    json_body: None,
                },
                &form,
            )
            .await
            .map_err(|err| match err {
                ChatHttpError::AuthRejected { detail, .. } => {
                    TeamsApiError::TokenAcquisitionFailed {
                        class: FailureClass::Authentication,
                        detail,
                    }
                }
                other => TeamsApiError::Http(other),
            })?;

        let parsed: EntraTokenResponse = response.json().map_err(|err| {
            TeamsApiError::InvalidResponse(format!("Invalid Entra token JSON: {err}"))
        })?;
        if parsed.access_token.trim().is_empty() {
            return Err(TeamsApiError::InvalidResponse(
                "Entra token response returned empty access_token".into(),
            ));
        }

        let secret = SecretString::from(parsed.access_token);
        let ttl = Duration::from_secs(parsed.expires_in.max(120));
        let expires_at = Instant::now() + ttl;

        let mut guard = self.tokens.write().await;
        guard.insert(
            installation_id,
            CachedToken {
                access_token: secret.clone(),
                expires_at,
            },
        );
        Ok(secret)
    }

    /// Evicts any cached OAuth token for an installation unconditionally (used on disconnect).
    pub async fn invalidate_token(&self, installation_id: InstallationId) {
        let mut guard = self.tokens.write().await;
        guard.remove(&installation_id);
    }

    /// Evicts the cached OAuth token for an installation ONLY if it still matches `stale_token`,
    /// preventing a `401` retry from discarding a token concurrently refreshed by another task.
    pub async fn invalidate_token_if_matches(
        &self,
        installation_id: InstallationId,
        stale_token: &SecretString,
    ) {
        let mut guard = self.tokens.write().await;
        let matches = guard
            .get(&installation_id)
            .is_some_and(|entry| entry.access_token.expose_secret() == stale_token.expose_secret());
        if matches {
            guard.remove(&installation_id);
        }
    }

    /// Sends a new Bot Framework activity (`POST {serviceUrl}/v3/conversations/{conv}/activities`).
    pub async fn post_activity(
        &self,
        service_url: &str,
        conversation_id: &str,
        bearer_token: &SecretString,
        activity: &Value,
    ) -> Result<TeamsActivityResponse, TeamsApiError> {
        let validated = self
            .config
            .validate_service_url(service_url)
            .map_err(TeamsApiError::InvalidServiceUrl)?;
        let (origin, base_path) =
            split_url_origin_and_path(&validated).map_err(TeamsApiError::InvalidServiceUrl)?;
        let prefix = base_path.as_str().trim_end_matches('/');
        let encoded_conv = encode_path_segment(conversation_id);
        let path = HttpPath::parse(&format!(
            "{prefix}/v3/conversations/{encoded_conv}/activities"
        ))
        .map_err(|err| TeamsApiError::InvalidServiceUrl(err.to_string()))?;

        let response = self
            .http
            .send(ChatHttpRequest {
                origin,
                method: HttpMethod::Post,
                path,
                headers: BTreeMap::new(),
                bearer_token: Some(bearer_token.clone()),
                json_body: Some(activity.clone()),
            })
            .await
            .map_err(TeamsApiError::Http)?;

        let parsed: ActivityIdResponse = response.json().map_err(|err| {
            TeamsApiError::InvalidResponse(format!("Invalid Teams activity response: {err}"))
        })?;
        Ok(TeamsActivityResponse { id: parsed.id })
    }

    /// Updates an existing Bot Framework activity in place
    /// (`PUT {serviceUrl}/v3/conversations/{conv}/activities/{act}`).
    pub async fn update_activity(
        &self,
        service_url: &str,
        conversation_id: &str,
        activity_id: &str,
        bearer_token: &SecretString,
        activity: &Value,
    ) -> Result<TeamsActivityResponse, TeamsApiError> {
        let validated = self
            .config
            .validate_service_url(service_url)
            .map_err(TeamsApiError::InvalidServiceUrl)?;
        let (origin, base_path) =
            split_url_origin_and_path(&validated).map_err(TeamsApiError::InvalidServiceUrl)?;
        let prefix = base_path.as_str().trim_end_matches('/');
        let encoded_conv = encode_path_segment(conversation_id);
        let encoded_act = encode_path_segment(activity_id);
        let path = HttpPath::parse(&format!(
            "{prefix}/v3/conversations/{encoded_conv}/activities/{encoded_act}"
        ))
        .map_err(|err| TeamsApiError::InvalidServiceUrl(err.to_string()))?;

        let response = self
            .http
            .send(ChatHttpRequest {
                origin,
                method: HttpMethod::Put,
                path,
                headers: BTreeMap::new(),
                bearer_token: Some(bearer_token.clone()),
                json_body: Some(activity.clone()),
            })
            .await
            .map_err(TeamsApiError::Http)?;

        if response.body.is_empty() {
            return Ok(TeamsActivityResponse {
                id: activity_id.to_string(),
            });
        }
        let parsed: ActivityIdResponse = response.json().unwrap_or(ActivityIdResponse {
            id: activity_id.to_string(),
        });
        Ok(TeamsActivityResponse { id: parsed.id })
    }

    /// Bounded activity listing used during `outcome_unknown` reconciliation.
    pub async fn list_recent_activities(
        &self,
        service_url: &str,
        conversation_id: &str,
        bearer_token: &SecretString,
        limit: usize,
    ) -> Result<Vec<Value>, TeamsApiError> {
        let validated = self
            .config
            .validate_service_url(service_url)
            .map_err(TeamsApiError::InvalidServiceUrl)?;
        let (origin, base_path) =
            split_url_origin_and_path(&validated).map_err(TeamsApiError::InvalidServiceUrl)?;
        let prefix = base_path.as_str().trim_end_matches('/');
        let encoded_conv = encode_path_segment(conversation_id);
        let bounded = limit.clamp(1, 50);
        let path = HttpPath::parse(&format!(
            "{prefix}/v3/conversations/{encoded_conv}/activities?pageSize={bounded}"
        ))
        .map_err(|err| TeamsApiError::InvalidServiceUrl(err.to_string()))?;

        let response = self
            .http
            .send(ChatHttpRequest {
                origin,
                method: HttpMethod::Get,
                path,
                headers: BTreeMap::new(),
                bearer_token: Some(bearer_token.clone()),
                json_body: None,
            })
            .await
            .map_err(TeamsApiError::Http)?;

        let value: Value = response.json().map_err(|err| {
            TeamsApiError::InvalidResponse(format!("Invalid Teams activities JSON: {err}"))
        })?;
        let activities = value
            .get("activities")
            .and_then(Value::as_array)
            .or_else(|| value.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(activities)
    }
}

fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        let ch = *byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn safe_detail(detail: &str) -> FailureDetail {
    let clean: String = detail
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(crate::transport::delivery::MAX_FAILURE_DETAIL_BYTES)
        .collect();
    let trimmed = clean.trim();
    let final_str = if trimmed.is_empty() {
        "Teams Bot Connector request failed"
    } else {
        trimmed
    };
    FailureDetail::parse(final_str)
        .unwrap_or_else(|_| FailureDetail::parse("Teams Bot Connector request failed").unwrap())
}
