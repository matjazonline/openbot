//! Generic declarative OAuth2 + static-secret integration engine.
//!
//! Replaces vendor-specific Google OAuth/credential/renewal code with one manifest-driven
//! engine that handles PKCE (`S256`), token exchange, identity extraction, encrypted vault
//! persistence, reusable and strict-rotating renewal, and static secret adapters for any
//! validated [`ConnectorManifest`].
use crate::{
    adapters::guarded_http::{self, HttpDestinationPolicy},
    application::{
        integrations::{
            AppDefinition, AuthConfig, AuthProvider, ConnectStatus, SanitizedConnectUrl,
            connect::*,
            manifests::{
                ConnectorAuthKind, ConnectorManifest, IdentityExtractor, OAuthManifestConfig,
                OAuthRefreshPolicy, OAuthTokenAuthMethod,
            },
            private::{CredentialAdapter, CredentialCacheUpdate, InjectionMethod, TypedInjection},
            registry::{Registration, StaticCredentialAdapter},
            renewal::*,
        },
        workflow::http::HttpOrigin,
    },
    domain::integrations::{authority::ApprovedDestination, *},
};
use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::Arc};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy)]
pub(crate) enum OAuthHttpError {
    Cancelled,
    Unavailable,
    Malformed,
}
impl From<OAuthHttpError> for ConnectStatus {
    fn from(error: OAuthHttpError) -> Self {
        match error {
            OAuthHttpError::Cancelled => Self::Cancelled,
            _ => Self::ProviderError,
        }
    }
}

pub(crate) struct OAuthReply {
    pub status: u16,
    pub body: SecretString,
}

/// Bounded, redirect-disabled, no-proxy HTTP client for OAuth token and identity endpoints.
///
/// In production every call traverses [`guarded_http::client`] so SSRF/private-IP egress rules
/// apply uniformly to OAuth token exchanges and identity lookups as well as business API calls.
#[derive(Clone)]
pub(crate) struct OAuthHttpClient {
    policy: HttpDestinationPolicy,
    #[cfg(test)]
    scripted: Option<ScriptedEndpoints>,
}

#[cfg(test)]
#[derive(Clone)]
struct ScriptedEndpoints {
    client: reqwest::Client,
    token_url: String,
    identity_url: Option<String>,
}

impl OAuthHttpClient {
    pub(crate) fn new(policy: HttpDestinationPolicy) -> Self {
        Self {
            policy,
            #[cfg(test)]
            scripted: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn scripted(token_url: String, identity_url: Option<String>) -> Self {
        for endpoint in std::iter::once(&token_url).chain(identity_url.iter()) {
            let url = url::Url::parse(endpoint).expect("valid scripted url");
            assert_eq!(url.scheme(), "http");
            assert_eq!(url.host_str(), Some("127.0.0.1"));
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("scripted oauth http client");
        Self {
            policy: HttpDestinationPolicy::default(),
            scripted: Some(ScriptedEndpoints {
                client,
                token_url,
                identity_url,
            }),
        }
    }

    async fn client_for(
        &self,
        endpoint: &str,
    ) -> Result<(reqwest::Client, String), OAuthHttpError> {
        let parsed = url::Url::parse(endpoint).map_err(|_| OAuthHttpError::Malformed)?;
        if parsed.scheme() != "https" {
            return Err(OAuthHttpError::Malformed);
        }
        let origin = HttpOrigin::parse(&parsed.origin().ascii_serialization())
            .map_err(|_| OAuthHttpError::Malformed)?;
        let client = guarded_http::client(&self.policy, &origin)
            .await
            .map_err(|_| OAuthHttpError::Unavailable)?;
        Ok((client, endpoint.to_owned()))
    }

    async fn bounded_client_for(
        &self,
        endpoint: &str,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<(reqwest::Client, String), OAuthHttpError> {
        let remaining = (deadline - Utc::now())
            .to_std()
            .map_err(|_| OAuthHttpError::Unavailable)?;
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(OAuthHttpError::Cancelled),
            _ = tokio::time::sleep(remaining) => Err(OAuthHttpError::Unavailable),
            result = self.client_for(endpoint) => result,
        }
    }

    pub(crate) async fn post_token_form(
        &self,
        endpoint: &str,
        form: &[(&str, &str)],
        basic_auth: Option<(&str, &str)>,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        #[cfg(test)]
        let (client, target) = if let Some(scripted) = &self.scripted {
            (scripted.client.clone(), scripted.token_url.clone())
        } else {
            self.bounded_client_for(endpoint, deadline, cancel).await?
        };
        #[cfg(not(test))]
        let (client, target) = self.bounded_client_for(endpoint, deadline, cancel).await?;

        let mut req = client
            .post(&target)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "OpenBots/1.0")
            .form(form);
        if let Some((user, pass)) = basic_auth {
            let encoded = base64::engine::general_purpose::STANDARD
                .encode(format!("{user}:{pass}").as_bytes());
            req = req.header(reqwest::header::AUTHORIZATION, format!("Basic {encoded}"));
        }
        self.bounded(req, deadline, cancel).await
    }

    pub(crate) async fn get_identity(
        &self,
        endpoint: &str,
        access_token: &str,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        #[cfg(test)]
        let (client, target) = if let Some(scripted) = &self.scripted {
            let url = scripted
                .identity_url
                .clone()
                .ok_or(OAuthHttpError::Malformed)?;
            (scripted.client.clone(), url)
        } else {
            self.bounded_client_for(endpoint, deadline, cancel).await?
        };
        #[cfg(not(test))]
        let (client, target) = self.bounded_client_for(endpoint, deadline, cancel).await?;

        let req = client
            .get(&target)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "OpenBots/1.0")
            .bearer_auth(access_token);
        self.bounded(req, deadline, cancel).await
    }

    pub(crate) async fn post_identity_graphql(
        &self,
        endpoint: &str,
        access_token: &str,
        query: &str,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        #[cfg(test)]
        let (client, target) = if let Some(scripted) = &self.scripted {
            let url = scripted
                .identity_url
                .clone()
                .ok_or(OAuthHttpError::Malformed)?;
            (scripted.client.clone(), url)
        } else {
            self.bounded_client_for(endpoint, deadline, cancel).await?
        };
        #[cfg(not(test))]
        let (client, target) = self.bounded_client_for(endpoint, deadline, cancel).await?;

        let req = client
            .post(&target)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "OpenBots/1.0")
            .bearer_auth(access_token)
            .json(&serde_json::json!({ "query": query }));
        self.bounded(req, deadline, cancel).await
    }

    async fn bounded(
        &self,
        request: reqwest::RequestBuilder,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        let remaining = (deadline - Utc::now())
            .to_std()
            .map_err(|_| OAuthHttpError::Unavailable)?;
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(OAuthHttpError::Cancelled),
            _ = tokio::time::sleep(remaining) => Err(OAuthHttpError::Unavailable),
            result = read_bounded_reply(request) => result,
        }
    }
}

async fn read_bounded_reply(
    request: reqwest::RequestBuilder,
) -> Result<OAuthReply, OAuthHttpError> {
    let mut response = request
        .send()
        .await
        .map_err(|_| OAuthHttpError::Unavailable)?;
    if response
        .content_length()
        .is_some_and(|v| v > MAX_CREDENTIAL_BYTES as u64)
    {
        return Err(OAuthHttpError::Malformed);
    }
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| OAuthHttpError::Unavailable)?
    {
        if bytes.len() + chunk.len() > MAX_CREDENTIAL_BYTES {
            return Err(OAuthHttpError::Malformed);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(OAuthReply {
        status,
        body: SecretString::from(String::from_utf8(bytes).map_err(|_| OAuthHttpError::Malformed)?),
    })
}

pub(crate) fn opaque_token(token: &SecretString) -> bool {
    let value = token.expose_secret();
    !value.is_empty()
        && value.len() <= MAX_CREDENTIAL_BYTES
        && value.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
struct VerifiedMailbox(String);
impl VerifiedMailbox {
    fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for VerifiedMailbox {
    type Error = IntegrationError;
    fn try_from(value: String) -> IntegrationResult<Self> {
        if value.len() > 256
            || value.chars().any(char::is_control)
            || value.parse::<lettre::Address>().is_err()
        {
            return Err(IntegrationError::Credential);
        }
        Ok(Self(value))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GoogleV1Payload {
    subject: ExternalSubject,
    client: ExternalSubject,
    mailbox: VerifiedMailbox,
    scopes: Vec<Scope>,
    refresh_token: SecretString,
    access_token: Option<SecretString>,
    expires_at: Option<DateTime<Utc>>,
    generation: CredentialGeneration,
    refresh_retry_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OAuth2V1Payload {
    subject: ExternalSubject,
    client: ExternalSubject,
    account_label: String,
    scopes: Vec<Scope>,
    refresh_token: Option<SecretString>,
    access_token: Option<SecretString>,
    expires_at: Option<DateTime<Utc>>,
    generation: CredentialGeneration,
    refresh_retry_at: Option<DateTime<Utc>>,
}

struct DecodedOAuthPayload {
    subject: ExternalSubject,
    client: ExternalSubject,
    account_label: String,
    scopes: Vec<Scope>,
    refresh_token: Option<SecretString>,
    access_token: Option<SecretString>,
    expires_at: Option<DateTime<Utc>>,
    generation: CredentialGeneration,
    refresh_retry_at: Option<DateTime<Utc>>,
}

/// Generic credential adapter parameterized by an [`OAuthManifestConfig`].
pub(crate) struct OAuthCredentialAdapter {
    pub oauth: OAuthManifestConfig,
    pub client: ExternalSubject,
}

impl OAuthCredentialAdapter {
    pub(crate) fn new(oauth: OAuthManifestConfig, client: ExternalSubject) -> Self {
        Self { oauth, client }
    }

    fn is_google_v1(&self) -> bool {
        self.oauth.credential_schema == "google-v1"
    }

    fn canonical_scopes(&self, scopes: Vec<Scope>) -> IntegrationResult<Vec<Scope>> {
        if scopes.len() > MAX_SCOPES {
            return Err(IntegrationError::Limit);
        }
        scopes
            .into_iter()
            .map(|scope| {
                if let Some(canonical) = self.oauth.scope_aliases.get(scope.as_str()) {
                    Scope::parse(canonical)
                } else {
                    Ok(scope)
                }
            })
            .collect::<IntegrationResult<BTreeSet<_>>>()
            .map(|set| set.into_iter().collect())
    }

    fn required_scopes_for_app(&self, app: &AppDefinition) -> IntegrationResult<Vec<String>> {
        let mut required = Vec::new();
        for capability in &app.capabilities {
            if let Some(scopes) = self.oauth.capability_scopes.get(capability.as_str()) {
                for scope in scopes {
                    if !required.contains(scope) {
                        required.push(scope.clone());
                    }
                }
            } else if !self.oauth.capability_scopes.is_empty() {
                return Err(IntegrationError::Denied);
            }
        }
        Ok(required)
    }

    fn decode(&self, raw: &SecretString) -> IntegrationResult<DecodedOAuthPayload> {
        if raw.expose_secret().len() > MAX_CREDENTIAL_BYTES {
            return Err(IntegrationError::Invalid);
        }
        if self.is_google_v1() {
            let payload: GoogleV1Payload = serde_json::from_str(raw.expose_secret())
                .map_err(|_| IntegrationError::Credential)?;
            let scopes = self.canonical_scopes(payload.scopes)?;
            if payload.client != self.client
                || scopes.len() > MAX_SCOPES
                || !opaque_token(&payload.refresh_token)
                || payload.access_token.is_some() != payload.expires_at.is_some()
                || payload
                    .access_token
                    .as_ref()
                    .is_some_and(|token| !opaque_token(token))
            {
                return Err(IntegrationError::Credential);
            }
            return Ok(DecodedOAuthPayload {
                subject: payload.subject,
                client: payload.client,
                account_label: payload.mailbox.as_str().to_owned(),
                scopes,
                refresh_token: Some(payload.refresh_token),
                access_token: payload.access_token,
                expires_at: payload.expires_at,
                generation: payload.generation,
                refresh_retry_at: payload.refresh_retry_at,
            });
        }

        let payload: OAuth2V1Payload =
            serde_json::from_str(raw.expose_secret()).map_err(|_| IntegrationError::Credential)?;
        let scopes = self.canonical_scopes(payload.scopes)?;
        if payload.client != self.client
            || payload.account_label.trim().is_empty()
            || payload.account_label.len() > 256
            || payload.account_label.chars().any(char::is_control)
            || scopes.len() > MAX_SCOPES
            || (self.oauth.require_refresh_token && payload.refresh_token.is_none())
            || payload
                .refresh_token
                .as_ref()
                .is_some_and(|token| !opaque_token(token))
            || payload
                .access_token
                .as_ref()
                .is_some_and(|token| !opaque_token(token))
            || (self.oauth.require_refresh_token
                && payload.access_token.is_some() != payload.expires_at.is_some())
        {
            return Err(IntegrationError::Credential);
        }
        Ok(DecodedOAuthPayload {
            subject: payload.subject,
            client: payload.client,
            account_label: payload.account_label,
            scopes,
            refresh_token: payload.refresh_token,
            access_token: payload.access_token,
            expires_at: payload.expires_at,
            generation: payload.generation,
            refresh_retry_at: payload.refresh_retry_at,
        })
    }

    fn encode(&self, payload: &DecodedOAuthPayload) -> IntegrationResult<SecretString> {
        let json = if self.is_google_v1() {
            let mailbox = VerifiedMailbox::try_from(payload.account_label.clone())?;
            let refresh = payload
                .refresh_token
                .as_ref()
                .ok_or(IntegrationError::Credential)?;
            serde_json::json!({
                "subject": payload.subject,
                "client": payload.client,
                "mailbox": mailbox.as_str(),
                "scopes": payload.scopes,
                "refresh_token": refresh.expose_secret(),
                "access_token": payload.access_token.as_ref().map(|s| s.expose_secret()),
                "expires_at": payload.expires_at,
                "generation": payload.generation,
                "refresh_retry_at": payload.refresh_retry_at,
            })
        } else {
            serde_json::json!({
                "subject": payload.subject,
                "client": payload.client,
                "account_label": payload.account_label,
                "scopes": payload.scopes,
                "refresh_token": payload.refresh_token.as_ref().map(|s| s.expose_secret()),
                "access_token": payload.access_token.as_ref().map(|s| s.expose_secret()),
                "expires_at": payload.expires_at,
                "generation": payload.generation,
                "refresh_retry_at": payload.refresh_retry_at,
            })
        };
        let raw = json.to_string();
        if raw.len() > MAX_CREDENTIAL_BYTES {
            return Err(IntegrationError::Limit);
        }
        Ok(SecretString::from(raw))
    }
}

impl CredentialAdapter for OAuthCredentialAdapter {
    fn policy_identity(&self, app: &AppDefinition) -> IntegrationResult<String> {
        let required = self.required_scopes_for_app(app)?;
        Ok(format!(
            "{}-bearer/{}/{:?}",
            self.oauth.provider_id, self.oauth.credential_schema, required
        ))
    }

    fn validate_use(&self, raw: &SecretString, app: &AppDefinition) -> IntegrationResult<()> {
        let payload = self.decode(raw)?;
        let required = self.required_scopes_for_app(app)?;
        if required.iter().any(|scope| {
            !payload
                .scopes
                .iter()
                .any(|granted| granted.as_str() == scope)
        }) {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }

    fn validate(&self, raw: &SecretString) -> IntegrationResult<Option<ExternalIdentity>> {
        let payload = self.decode(raw)?;
        let mut digest = Sha256::new();
        for field in [payload.subject.as_str(), payload.client.as_str()] {
            digest.update((field.len() as u32).to_be_bytes());
            digest.update(field.as_bytes());
        }
        Ok(Some(ExternalIdentity {
            kind: ExternalIdentityKind::parse(format!(
                "{}-subject-client",
                self.oauth.provider_id
            ))?,
            subject: payload.subject,
            authorization_key: AuthorizationKey::parse(format!("{:x}", digest.finalize()))?,
        }))
    }

    fn validate_cache_update(&self, update: CredentialCacheUpdate<'_>) -> IntegrationResult<()> {
        let previous = self.decode(update.previous)?;
        let replacement = self.decode(update.replacement)?;
        let previous_scopes: BTreeSet<_> = previous.scopes.into_iter().collect();
        let replacement_scopes: BTreeSet<_> = replacement.scopes.into_iter().collect();
        if previous.subject != replacement.subject
            || previous.client != replacement.client
            || previous_scopes != replacement_scopes
            || previous.account_label != replacement.account_label
        {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }

    fn injection(&self, raw: &SecretString) -> IntegrationResult<TypedInjection> {
        let payload = self.decode(raw)?;
        Ok(TypedInjection {
            method: InjectionMethod::Bearer,
            value: payload.access_token.ok_or(IntegrationError::Credential)?,
        })
    }
}

/// Generic OAuth2 authorization + token-renewal engine driven by [`OAuthManifestConfig`].
pub(crate) struct OAuthProviderEngine {
    pub credentials: Arc<OAuthCredentialAdapter>,
    pub client_secret: SecretString,
    pub redirect: url::Url,
    pub http: Arc<OAuthHttpClient>,
}

#[derive(Deserialize)]
struct OAuthTokenResponse {
    access_token: SecretString,
    #[serde(default)]
    refresh_token: Option<SecretString>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Deserialize)]
struct OidcProfile {
    sub: ExternalSubject,
    email: VerifiedMailbox,
    email_verified: bool,
}

#[derive(Deserialize)]
struct OAuthCandidate {
    subject: ExternalSubject,
    account_label: String,
    scopes: Vec<Scope>,
    access_token: SecretString,
    refresh_token: Option<SecretString>,
    expires_at: Option<DateTime<Utc>>,
}

impl OAuthProviderEngine {
    fn oauth(&self) -> &OAuthManifestConfig {
        &self.credentials.oauth
    }

    fn requested_scopes(&self, app: &AppDefinition) -> IntegrationResult<Vec<String>> {
        let mut scopes = Vec::new();
        for scope in &self.oauth().default_scopes {
            if !scopes.contains(scope) {
                scopes.push(scope.clone());
            }
        }
        for scope in self.credentials.required_scopes_for_app(app)? {
            if !scopes.contains(&scope) {
                scopes.push(scope);
            }
        }
        Ok(scopes)
    }

    async fn extract_identity(
        &self,
        access_token: &str,
        raw_token_json: &Value,
        deadline: DateTime<Utc>,
        cancellation: &CancellationToken,
    ) -> Result<(ExternalSubject, String), ConnectStatus> {
        match &self.oauth().identity_extractor {
            IdentityExtractor::OidcEmailVerified => {
                let endpoint = self
                    .oauth()
                    .identity_endpoint
                    .as_deref()
                    .ok_or(ConnectStatus::Configuration)?;
                let reply = self
                    .http
                    .get_identity(endpoint, access_token, deadline, cancellation)
                    .await?;
                if !(200..300).contains(&reply.status) {
                    return Err(connect_failure(&reply));
                }
                let profile: OidcProfile = serde_json::from_str(reply.body.expose_secret())
                    .map_err(|_| ConnectStatus::IdentityMismatch)?;
                if !profile.email_verified {
                    return Err(ConnectStatus::IdentityMismatch);
                }
                Ok((profile.sub, profile.email.as_str().to_owned()))
            }
            IdentityExtractor::JsonPath {
                subject_field,
                label_field,
            } => {
                let endpoint = self
                    .oauth()
                    .identity_endpoint
                    .as_deref()
                    .ok_or(ConnectStatus::Configuration)?;
                let reply = self
                    .http
                    .get_identity(endpoint, access_token, deadline, cancellation)
                    .await?;
                if !(200..300).contains(&reply.status) {
                    return Err(connect_failure(&reply));
                }
                let json: Value = serde_json::from_str(reply.body.expose_secret())
                    .map_err(|_| ConnectStatus::IdentityMismatch)?;
                extract_json_identity(&json, subject_field, label_field)
            }
            IdentityExtractor::GraphQl {
                query,
                subject_field,
                label_field,
            } => {
                let endpoint = self
                    .oauth()
                    .identity_endpoint
                    .as_deref()
                    .ok_or(ConnectStatus::Configuration)?;
                let reply = self
                    .http
                    .post_identity_graphql(endpoint, access_token, query, deadline, cancellation)
                    .await?;
                if !(200..300).contains(&reply.status) {
                    return Err(connect_failure(&reply));
                }
                let json: Value = serde_json::from_str(reply.body.expose_secret())
                    .map_err(|_| ConnectStatus::IdentityMismatch)?;
                extract_json_identity(&json, subject_field, label_field)
            }
            IdentityExtractor::TokenResponse {
                subject_field,
                label_field,
            } => extract_json_identity(raw_token_json, subject_field, label_field),
        }
    }
}

fn extract_json_identity(
    json: &Value,
    subject_field: &str,
    label_field: &str,
) -> Result<(ExternalSubject, String), ConnectStatus> {
    let subject_raw =
        json_dot_string(json, subject_field).ok_or(ConnectStatus::IdentityMismatch)?;
    let label = json_dot_string(json, label_field).unwrap_or_else(|| subject_raw.clone());
    let subject =
        ExternalSubject::parse(subject_raw).map_err(|_| ConnectStatus::IdentityMismatch)?;
    if label.trim().is_empty() || label.len() > 256 || label.chars().any(char::is_control) {
        return Err(ConnectStatus::IdentityMismatch);
    }
    Ok((subject, label))
}

fn json_dot_string(root: &Value, path: &str) -> Option<String> {
    let mut current = root;
    for segment in path.split('.') {
        current = current.get(segment)?;
    }
    match current {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn parse_scope_list(raw: &str) -> IntegrationResult<Vec<Scope>> {
    raw.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|token| !token.is_empty())
        .map(Scope::parse)
        .collect()
}

fn connect_failure(reply: &OAuthReply) -> ConnectStatus {
    let value: Value = serde_json::from_str(reply.body.expose_secret()).unwrap_or(Value::Null);
    match value.get("error").and_then(Value::as_str) {
        Some("invalid_client" | "unauthorized_client") => ConnectStatus::Configuration,
        Some("admin_policy_enforced" | "access_blocked" | "consent_required") => {
            ConnectStatus::AdminBlocked
        }
        Some("access_denied") => ConnectStatus::Denied,
        _ => ConnectStatus::ProviderError,
    }
}

#[async_trait]
impl AuthorizationProvider for OAuthProviderEngine {
    fn callback_error(&self, error: &str) -> ConnectStatus {
        match error {
            "access_denied" => ConnectStatus::Denied,
            "admin_policy_enforced" | "access_blocked" | "consent_required" => {
                ConnectStatus::AdminBlocked
            }
            _ => ConnectStatus::ProviderError,
        }
    }

    fn authorization_url(
        &self,
        r: AuthorizationRequest<'_>,
    ) -> IntegrationResult<SanitizedConnectUrl> {
        let oauth = self.oauth();
        let scopes = self.requested_scopes(r.app)?;
        let mut url =
            url::Url::parse(&oauth.authorize_url).map_err(|_| IntegrationError::Invalid)?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("client_id", self.credentials.client.as_str());
            query.append_pair("redirect_uri", self.redirect.as_str());
            query.append_pair("response_type", "code");
            if !scopes.is_empty() {
                query.append_pair("scope", &scopes.join(" "));
            }
            for (key, value) in &oauth.extra_auth_params {
                query.append_pair(key, value);
            }
            query.append_pair("state", r.state);
            if oauth.pkce_required {
                query.append_pair("code_challenge", r.challenge);
                query.append_pair("code_challenge_method", "S256");
            }
        }
        SanitizedConnectUrl::from_registered_endpoint(url.into(), &oauth.authorize_url)
    }

    async fn exchange(&self, r: ProviderExchange<'_>) -> Result<SecretString, ConnectStatus> {
        let started = Utc::now();
        let oauth = self.oauth();
        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "authorization_code"),
            ("redirect_uri", self.redirect.as_str()),
            ("code", r.code.expose_secret()),
        ];
        if oauth.pkce_required {
            form.push(("code_verifier", r.verifier.expose_secret()));
        }
        let basic_auth = match oauth.token_auth_method {
            OAuthTokenAuthMethod::BodyParams => {
                form.push(("client_id", self.credentials.client.as_str()));
                form.push(("client_secret", self.client_secret.expose_secret()));
                None
            }
            OAuthTokenAuthMethod::BasicHeader => Some((
                self.credentials.client.as_str(),
                self.client_secret.expose_secret(),
            )),
        };
        let reply = self
            .http
            .post_token_form(
                &oauth.token_url,
                &form,
                basic_auth,
                r.deadline,
                r.cancellation,
            )
            .await?;
        if !(200..300).contains(&reply.status) {
            return Err(connect_failure(&reply));
        }
        let raw_json: Value = serde_json::from_str(reply.body.expose_secret())
            .map_err(|_| ConnectStatus::ProviderError)?;
        let token: OAuthTokenResponse =
            serde_json::from_value(raw_json.clone()).map_err(|_| ConnectStatus::ProviderError)?;
        let valid_type = token
            .token_type
            .as_deref()
            .is_none_or(|t| t.eq_ignore_ascii_case("bearer"));
        if !valid_type
            || !opaque_token(&token.access_token)
            || token
                .refresh_token
                .as_ref()
                .is_some_and(|t| !opaque_token(t))
        {
            return Err(ConnectStatus::ProviderError);
        }

        let expires_at = match token.expires_in {
            Some(secs) => {
                if !(61..=86400).contains(&secs) {
                    return Err(ConnectStatus::ProviderError);
                }
                let at = started + chrono::Duration::seconds(secs);
                if at < Utc::now() + chrono::Duration::seconds(60) {
                    return Err(ConnectStatus::IdentityMismatch);
                }
                Some(at)
            }
            None if oauth.require_refresh_token => return Err(ConnectStatus::ProviderError),
            None => None,
        };

        let raw_scopes = match token.scope.as_deref() {
            Some(s) => parse_scope_list(s).map_err(|_| ConnectStatus::MissingPermissions)?,
            None if !oauth.default_scopes.is_empty() || !oauth.capability_scopes.is_empty() => {
                return Err(ConnectStatus::MissingPermissions);
            }
            None => Vec::new(),
        };
        let scopes = self
            .credentials
            .canonical_scopes(raw_scopes)
            .map_err(|_| ConnectStatus::MissingPermissions)?;
        if scopes.len() > MAX_SCOPES {
            return Err(ConnectStatus::MissingPermissions);
        }

        // Verify required default & capability scopes (respecting canonical aliases).
        let required_defaults = self
            .credentials
            .canonical_scopes(
                oauth
                    .default_scopes
                    .iter()
                    .map(Scope::parse)
                    .collect::<IntegrationResult<Vec<_>>>()
                    .map_err(|_| ConnectStatus::MissingPermissions)?,
            )
            .map_err(|_| ConnectStatus::MissingPermissions)?;
        let required_caps = self
            .credentials
            .required_scopes_for_app(r.app)
            .map_err(|_| ConnectStatus::MissingPermissions)?;
        if required_defaults
            .iter()
            .any(|req| !scopes.iter().any(|granted| granted == req))
            || required_caps
                .iter()
                .any(|req| !scopes.iter().any(|granted| granted.as_str() == req))
        {
            return Err(ConnectStatus::MissingPermissions);
        }

        let (subject, account_label) = self
            .extract_identity(
                token.access_token.expose_secret(),
                &raw_json,
                r.deadline,
                r.cancellation,
            )
            .await?;

        Ok(SecretString::from(
            serde_json::json!({
                "subject": subject,
                "account_label": account_label,
                "scopes": scopes,
                "access_token": token.access_token.expose_secret(),
                "refresh_token": token.refresh_token.as_ref().map(|s| s.expose_secret()),
                "expires_at": expires_at,
            })
            .to_string(),
        ))
    }

    fn finalize(&self, r: FinalizeAuthorization<'_>) -> Result<AuthorizedAccount, ConnectStatus> {
        if r.candidate.expose_secret().len() > MAX_CREDENTIAL_BYTES {
            return Err(ConnectStatus::ProviderError);
        }
        let c: OAuthCandidate = serde_json::from_str(r.candidate.expose_secret())
            .map_err(|_| ConnectStatus::ProviderError)?;
        if r.previous
            .is_some_and(|p| p.versions.generation.next().ok() != Some(r.generation))
        {
            return Err(ConnectStatus::ProviderError);
        }
        let previous = r
            .previous
            .map(|p| self.credentials.decode(&p.payload))
            .transpose()
            .map_err(|_| ConnectStatus::IdentityMismatch)?;
        if previous
            .as_ref()
            .is_some_and(|p| p.subject != c.subject || p.client != self.credentials.client)
        {
            return Err(ConnectStatus::IdentityMismatch);
        }
        let refresh_token = match c.refresh_token {
            Some(value) => Some(value),
            None if !self.oauth().require_refresh_token => None,
            None => {
                if r.previous
                    .is_none_or(|p| p.account.status != AccountStatus::Ready)
                {
                    return Err(ConnectStatus::MissingRefresh);
                }
                let prev = previous.ok_or(ConnectStatus::MissingRefresh)?;
                Some(prev.refresh_token.ok_or(ConnectStatus::MissingRefresh)?)
            }
        };
        if c.expires_at
            .is_some_and(|expires| expires < Utc::now() + chrono::Duration::seconds(60))
        {
            return Err(ConnectStatus::ProviderError);
        }
        let decoded = DecodedOAuthPayload {
            subject: c.subject,
            client: self.credentials.client.clone(),
            account_label: c.account_label.clone(),
            scopes: c.scopes,
            refresh_token,
            access_token: Some(c.access_token),
            expires_at: c.expires_at,
            generation: r.generation,
            refresh_retry_at: None,
        };
        let payload = self
            .credentials
            .encode(&decoded)
            .map_err(|_| ConnectStatus::ProviderError)?;
        self.credentials
            .validate_use(&payload, r.app)
            .map_err(|_| ConnectStatus::MissingPermissions)?;
        let identity = self
            .credentials
            .validate(&payload)
            .map_err(|_| ConnectStatus::IdentityMismatch)?
            .ok_or(ConnectStatus::IdentityMismatch)?;
        let metadata = AccountMetadata::new(
            decoded.account_label,
            Some(format!(
                "Granted capabilities: {}",
                r.app
                    .capabilities
                    .iter()
                    .map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        )
        .map_err(|_| ConnectStatus::ProviderError)?;
        Ok(AuthorizedAccount {
            identity,
            payload,
            metadata,
        })
    }
}

#[async_trait]
impl RenewalProvider for OAuthProviderEngine {
    fn session_policy(&self) -> SessionPolicy {
        SessionPolicy::RebuildOnGeneration
    }

    fn revocation_scope(&self) -> RevocationScope {
        if self.oauth().provider_id == "google" {
            RevocationScope::CombinedProject
        } else {
            RevocationScope::Installation
        }
    }

    fn assess(
        &self,
        raw: &SecretString,
        generation: CredentialGeneration,
        now: DateTime<Utc>,
    ) -> ResolutionResult<RenewalDecision> {
        let p = self.credentials.decode(raw)?;
        if p.generation != generation {
            return Err(IntegrationError::Credential.into());
        }
        if let Some(retry) = p.refresh_retry_at.filter(|r| *r > now) {
            if retry > now + chrono::Duration::seconds(60) {
                return Err(IntegrationError::Credential.into());
            }
            return Ok(RenewalDecision::Cooldown(retry));
        }
        if let Some(expires_at) = p
            .expires_at
            .filter(|e| *e >= now + chrono::Duration::seconds(60))
        {
            return Ok(RenewalDecision::Cached { expires_at });
        }
        Ok(RenewalDecision::Request)
    }

    fn cooldown(&self, raw: &SecretString, now: DateTime<Utc>) -> IntegrationResult<SecretString> {
        let mut p = self.credentials.decode(raw)?;
        p.refresh_retry_at = Some(now + chrono::Duration::seconds(30));
        self.credentials.encode(&p)
    }

    async fn renew(
        &self,
        raw: &SecretString,
        next: CredentialGeneration,
        work: &RenewalWork,
    ) -> Result<SecretString, RenewalFailure> {
        let oauth = self.oauth();
        let mut p = self
            .credentials
            .decode(raw)
            .map_err(|_| RenewalFailure::Malformed)?;
        if p.generation.next().ok() != Some(next) {
            return Err(RenewalFailure::Malformed);
        }
        let refresh = p.refresh_token.as_ref().ok_or(RenewalFailure::Reconnect)?;
        let started = Utc::now();
        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.expose_secret()),
        ];
        let basic_auth = match oauth.token_auth_method {
            OAuthTokenAuthMethod::BodyParams => {
                form.push(("client_id", self.credentials.client.as_str()));
                form.push(("client_secret", self.client_secret.expose_secret()));
                None
            }
            OAuthTokenAuthMethod::BasicHeader => Some((
                self.credentials.client.as_str(),
                self.client_secret.expose_secret(),
            )),
        };
        let response = self
            .http
            .post_token_form(
                &oauth.token_url,
                &form,
                basic_auth,
                work.deadline,
                &work.cancellation,
            )
            .await
            .map_err(http_error)?;
        if !(200..300).contains(&response.status) {
            return Err(renewal_provider_error(response.status, &response.body));
        }
        let token: OAuthTokenResponse = serde_json::from_str(response.body.expose_secret())
            .map_err(|_| RenewalFailure::Malformed)?;
        let valid_type = token
            .token_type
            .as_deref()
            .is_none_or(|t| t.eq_ignore_ascii_case("bearer"));
        let Some(expires_in) = token.expires_in else {
            return Err(RenewalFailure::Malformed);
        };
        if !valid_type
            || !opaque_token(&token.access_token)
            || token
                .refresh_token
                .as_ref()
                .is_some_and(|t| !opaque_token(t))
            || !(61..=86400).contains(&expires_in)
        {
            return Err(RenewalFailure::Malformed);
        }
        if oauth.refresh_policy == OAuthRefreshPolicy::StrictRotating
            && token.refresh_token.is_none()
        {
            return Err(RenewalFailure::Malformed);
        }
        let expires = started + chrono::Duration::seconds(expires_in);
        if expires < Utc::now() + chrono::Duration::seconds(60) {
            return Err(RenewalFailure::Malformed);
        }
        if let Some(scope) = token.scope {
            let parsed = parse_scope_list(&scope).map_err(|_| RenewalFailure::Malformed)?;
            p.scopes = self
                .credentials
                .canonical_scopes(parsed)
                .map_err(|_| RenewalFailure::Malformed)?;
        }
        p.access_token = Some(token.access_token);
        p.expires_at = Some(expires);
        p.generation = next;
        p.refresh_retry_at = None;
        if let Some(replacement_refresh) = token.refresh_token {
            p.refresh_token = Some(replacement_refresh);
        }
        let replacement = self
            .credentials
            .encode(&p)
            .map_err(|_| RenewalFailure::Malformed)?;
        self.credentials
            .validate_cache_update(CredentialCacheUpdate {
                previous: raw,
                replacement: &replacement,
            })
            .map_err(|_| RenewalFailure::Reconnect)?;
        Ok(replacement)
    }
}

fn http_error(error: OAuthHttpError) -> RenewalFailure {
    match error {
        OAuthHttpError::Cancelled => RenewalFailure::Cancelled,
        OAuthHttpError::Unavailable => RenewalFailure::Temporary,
        OAuthHttpError::Malformed => RenewalFailure::Malformed,
    }
}

fn renewal_provider_error(status: u16, raw: &SecretString) -> RenewalFailure {
    let error = serde_json::from_str::<Value>(raw.expose_secret()).ok();
    match error
        .as_ref()
        .and_then(|v| v.get("error"))
        .and_then(Value::as_str)
    {
        Some("invalid_grant") => RenewalFailure::Reconnect,
        Some("invalid_client" | "unauthorized_client") => RenewalFailure::Configuration,
        _ if status == 429 || (500..600).contains(&status) => RenewalFailure::Temporary,
        _ => RenewalFailure::Malformed,
    }
}

/// OAuth client credentials supplied by operator configuration (or test fixtures).
#[derive(Clone)]
pub(crate) struct OAuthClientCredentials {
    pub client_id: ExternalSubject,
    pub client_secret: SecretString,
    pub redirect_url: url::Url,
}

/// Compiles any validated [`ConnectorManifest`] into a [`Registration`] ready for [`CodeOwnedRegistry`].
pub(crate) fn manifest_registration(
    manifest: &ConnectorManifest,
    oauth_creds: Option<OAuthClientCredentials>,
    http: Arc<OAuthHttpClient>,
) -> IntegrationResult<Registration> {
    manifest.validate()?;
    let app_id = manifest.app_id()?;
    let provider_id = manifest.provider_id()?;
    let config_id = manifest.config_id()?;
    let destinations: Vec<ApprovedDestination> = manifest.destinations()?;
    let capabilities = manifest.parsed_capabilities()?;
    let transport = manifest.transport_policy()?;

    match &manifest.auth_kind {
        ConnectorAuthKind::OAuth2Pkce => {
            let oauth = manifest.oauth.clone().ok_or(IntegrationError::Invalid)?;
            let creds = oauth_creds.ok_or(IntegrationError::Unavailable)?;
            let schema = CredentialSchema::parse(&oauth.credential_schema)?;
            let secret_ref =
                ClientSecretReference::parse(format!("{}-oauth-client-secret", oauth.provider_id))?;
            let adapter = Arc::new(OAuthCredentialAdapter::new(
                oauth.clone(),
                creds.client_id.clone(),
            ));
            let engine = Arc::new(OAuthProviderEngine {
                credentials: adapter.clone(),
                client_secret: creds.client_secret,
                redirect: creds.redirect_url,
                http,
            });
            let renewal = if !oauth.require_refresh_token {
                RenewalStrategy::NoRenewal
            } else {
                match oauth.refresh_policy {
                    OAuthRefreshPolicy::Reusable => {
                        RenewalStrategy::ReusableRefresh(engine.clone())
                    }
                    OAuthRefreshPolicy::StrictRotating => {
                        RenewalStrategy::StrictRotating(engine.clone())
                    }
                }
            };
            Ok(Registration {
                provider: AuthProvider {
                    id: provider_id.clone(),
                    method: AuthMethod::OAuthAuthorizationCode,
                    schema,
                },
                config: AuthConfig {
                    id: config_id.clone(),
                    provider: provider_id.clone(),
                    client_identity: creds.client_id,
                    client_secret_reference: Some(secret_ref),
                },
                app: AppDefinition {
                    id: app_id,
                    provider: provider_id,
                    config: config_id,
                    destinations,
                    capabilities,
                    transport,
                },
                adapter,
                authorization: Some(engine),
                renewal,
            })
        }
        ConnectorAuthKind::BearerToken
        | ConnectorAuthKind::ApiKeyHeader { .. }
        | ConnectorAuthKind::BasicAuth => {
            let adapter = match &manifest.auth_kind {
                ConnectorAuthKind::BearerToken => StaticCredentialAdapter::bearer(),
                ConnectorAuthKind::ApiKeyHeader { header } => {
                    StaticCredentialAdapter::api_key_header(header)?
                }
                ConnectorAuthKind::BasicAuth => StaticCredentialAdapter::basic(),
                ConnectorAuthKind::OAuth2Pkce => unreachable!(),
            };
            Ok(Registration {
                provider: AuthProvider {
                    id: provider_id.clone(),
                    method: AuthMethod::StaticSecret,
                    schema: CredentialSchema::parse("static-v1")?,
                },
                config: AuthConfig {
                    id: config_id.clone(),
                    provider: provider_id.clone(),
                    client_identity: ExternalSubject::parse(format!("openbot-{}", manifest.id))?,
                    client_secret_reference: None,
                },
                app: AppDefinition {
                    id: app_id,
                    provider: provider_id,
                    config: config_id,
                    destinations,
                    capabilities,
                    transport,
                },
                adapter: Arc::new(adapter),
                authorization: None,
                renewal: RenewalStrategy::NoRenewal,
            })
        }
    }
}

/// Convenience builder for the first-party Gmail manifest registration (used by test fixtures).
#[cfg(test)]
pub(crate) fn gmail_registration(
    client: ExternalSubject,
    secret: SecretString,
    redirect: url::Url,
    http: Arc<OAuthHttpClient>,
) -> IntegrationResult<Registration> {
    let manifest = crate::application::integrations::manifests::builtin_manifest("gmail")?;
    manifest_registration(
        &manifest,
        Some(OAuthClientCredentials {
            client_id: client,
            client_secret: secret,
            redirect_url: redirect,
        }),
        http,
    )
}
