//! The authorization half of the engine: authorize URL, code exchange, identity extraction and
//! finalizing the account.
use super::*;
use crate::application::integrations::manifests::GoogleMailboxAddress;

/// Generic OAuth2 authorization + token-renewal engine driven by [`OAuthManifestConfig`].
pub(crate) struct OAuthProviderEngine {
    pub credentials: Arc<OAuthCredentialAdapter>,
    pub client_secret: SecretString,
    pub redirect: url::Url,
    pub http: Arc<OAuthHttpClient>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScopeFit {
    Missing,
    Exact,
    Excess,
}

#[derive(Deserialize)]
pub(super) struct OAuthTokenResponse {
    pub(super) access_token: SecretString,
    #[serde(default)]
    pub(super) refresh_token: Option<SecretString>,
    #[serde(default)]
    pub(super) token_type: Option<String>,
    #[serde(default)]
    pub(super) expires_in: Option<i64>,
    /// A space- or comma-joined string, or a JSON list (finding 02 #1).
    #[serde(default, deserialize_with = "scope_text_or_list")]
    pub(super) scope: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct OidcProfile {
    sub: ExternalSubject,
    email: VerifiedMailbox,
    email_verified: bool,
}

async fn verified_google_userinfo(
    http: &OAuthHttpClient,
    endpoint: &str,
    bearer: &str,
    deadline: DateTime<Utc>,
    cancellation: &CancellationToken,
) -> Result<OidcProfile, ConnectStatus> {
    let reply = http
        .get_identity(endpoint, bearer, deadline, cancellation)
        .await?;
    if !(200..300).contains(&reply.status) {
        return Err(connect_failure(&reply));
    }
    let profile: OidcProfile = serde_json::from_str(reply.body.expose_secret())
        .map_err(|_| ConnectStatus::IdentityMismatch)?;
    if !profile.email_verified {
        return Err(ConnectStatus::IdentityMismatch);
    }
    Ok(profile)
}

pub(super) struct CalendarIdentity {
    pub(super) http: Arc<OAuthHttpClient>,
    pub(super) subject: ExternalSubject,
    pub(super) address: GoogleMailboxAddress,
}

impl std::fmt::Debug for CalendarIdentity {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("CalendarIdentity").finish_non_exhaustive()
    }
}

#[async_trait]
impl crate::application::integrations::private::CalendarOwnerProof for CalendarIdentity {
    fn address(&self) -> &GoogleMailboxAddress {
        &self.address
    }

    fn subject(&self) -> &ExternalSubject {
        &self.subject
    }

    async fn verify(
        &self,
        bearer: &SecretString,
        work: &RenewalWork,
    ) -> IntegrationResult<crate::application::integrations::private::CalendarOwnerMatch> {
        use crate::application::integrations::{
            manifests::GOOGLE_USERINFO_ENDPOINT, private::CalendarOwnerMatch,
        };
        let profile = verified_google_userinfo(
            &self.http,
            GOOGLE_USERINFO_ENDPOINT,
            bearer.expose_secret(),
            work.deadline,
            &work.cancellation,
        )
        .await
        .map_err(|_| IntegrationError::Denied)?;
        let address = GoogleMailboxAddress::parse(profile.email.as_str())?;
        if profile.sub != self.subject || address != self.address {
            return Ok(CalendarOwnerMatch::Drifted);
        }
        Ok(CalendarOwnerMatch::Current)
    }
}

#[derive(Deserialize)]
pub(super) struct OAuthCandidate {
    subject: ExternalSubject,
    account_label: String,
    scopes: Vec<Scope>,
    access_token: SecretString,
    refresh_token: Option<SecretString>,
    expires_at: Option<DateTime<Utc>>,
}

impl OAuthProviderEngine {
    /// Exchanges the authorization code for a token response, refusing one that is not a
    /// bearer token with opaque, bounded tokens.
    async fn request_token(
        &self,
        r: &ProviderExchange<'_>,
    ) -> Result<(Value, OAuthTokenResponse), ConnectStatus> {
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
        let body = reply.body.expose_secret();
        // Preserve the original OAuth shape for identity extractors. Google MCP must first
        // reject repeated security fields that JSON value conversion would silently collapse.
        let google_token = self
            .credentials
            .is_google_mcp()
            .then(|| serde_json::from_str::<OAuthTokenResponse>(body))
            .transpose()
            .map_err(|_| ConnectStatus::ProviderError)?;
        let raw_json: Value =
            serde_json::from_str(body).map_err(|_| ConnectStatus::ProviderError)?;
        let token = match google_token {
            Some(token) => token,
            None => serde_json::from_value(raw_json.clone())
                .map_err(|_| ConnectStatus::ProviderError)?,
        };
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

        Ok((raw_json, token))
    }

    /// When the access token expires; a lifetime outside 61 seconds to a day is refused.
    fn token_expiry(
        &self,
        token: &OAuthTokenResponse,
        started: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, ConnectStatus> {
        Ok(match token.expires_in {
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
            None if self.oauth().require_refresh_token => {
                return Err(ConnectStatus::ProviderError);
            }
            None => None,
        })
    }

    /// The token's scopes as this manifest spells them, which must fit the app exactly.
    fn granted_scopes(
        &self,
        raw_json: &Value,
        token: &OAuthTokenResponse,
        app: &AppDefinition,
    ) -> Result<Vec<Scope>, ConnectStatus> {
        let scope = if self.credentials.is_google_mcp() {
            google_mcp_scope_field(raw_json).map_err(|_| ConnectStatus::MissingPermissions)?
        } else {
            token.scope.as_deref()
        };
        let scopes = match scope {
            Some(s) => self
                .credentials
                .parse_granted_scopes(s)
                .map_err(|_| ConnectStatus::MissingPermissions)?,
            None if self.credentials.is_google_mcp() => {
                return Err(ConnectStatus::MissingPermissions);
            }
            // RFC 6749 §5.1: a token response omits `scope` only when it granted exactly what
            // was requested (HubSpot always omits it; finding 02 #1).
            None => self
                .credentials
                .canonical_scopes(
                    self.requested_scopes(app)
                        .map_err(|_| ConnectStatus::MissingPermissions)?
                        .iter()
                        .map(Scope::parse)
                        .collect::<IntegrationResult<Vec<_>>>()
                        .map_err(|_| ConnectStatus::MissingPermissions)?,
                )
                .map_err(|_| ConnectStatus::MissingPermissions)?,
        };
        if scopes.len() > MAX_SCOPES {
            return Err(ConnectStatus::MissingPermissions);
        }

        // The capability scopes must come back exactly: they are what the grant may do. Default
        // scopes (`openid`, `offline_access`, `User.Read`) are requested for identity and refresh,
        // which the identity step and the refresh-token check prove, and providers commonly
        // leave them out of the echo (finding 02 #1). More than the app asked for is refused
        // too: a provider that merges an earlier, wider grant into this token would otherwise
        // hand a read-only app a write token (finding 02 #4).
        match self
            .credentials
            .capability_scope_fit(&scopes, app)
            .map_err(|_| ConnectStatus::MissingPermissions)?
        {
            ScopeFit::Exact => {}
            ScopeFit::Missing => return Err(ConnectStatus::MissingPermissions),
            ScopeFit::Excess => return Err(ConnectStatus::ExcessPermissions),
        }

        Ok(scopes)
    }

    pub(super) fn oauth(&self) -> &OAuthManifestConfig {
        &self.credentials.oauth
    }

    fn requested_scopes(&self, app: &AppDefinition) -> IntegrationResult<Vec<String>> {
        Ok(self.oauth().requested_scopes(
            app.capabilities
                .iter()
                .map(|capability| capability.as_str()),
        ))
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
                let profile = verified_google_userinfo(
                    &self.http,
                    endpoint,
                    access_token,
                    deadline,
                    cancellation,
                )
                .await?;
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

pub(super) fn extract_json_identity(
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

pub(super) fn json_dot_string(root: &Value, path: &str) -> Option<String> {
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

pub(super) fn google_mcp_scope_field(raw: &Value) -> IntegrationResult<Option<&str>> {
    raw.get("scope")
        .map(|scope| scope.as_str().ok_or(IntegrationError::Credential))
        .transpose()
}

pub(super) fn parse_scope_list(raw: &str) -> IntegrationResult<Vec<Scope>> {
    raw.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|token| !token.is_empty())
        .map(Scope::parse)
        .collect()
}

pub(super) fn connect_failure(reply: &OAuthReply) -> ConnectStatus {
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
                query.append_pair("scope", &scopes.join(&oauth.scope_delimiter));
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
        let (raw_json, token) = self.request_token(&r).await?;
        let expires_at = self.token_expiry(&token, started)?;
        let scopes = self.granted_scopes(&raw_json, &token, r.app)?;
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
