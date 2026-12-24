//! The renewal half of the engine: assessing a stored token and refreshing it.
use super::*;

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
        let reply = response.body.expose_secret();
        // Read the original bytes so a duplicate token or scope field cannot authorize a cache
        // update. Retain the distinction between an omitted scope and an invalid explicit scope.
        let token = serde_json::from_str::<OAuthTokenResponse>(reply);
        let google_scope = if self.credentials.is_google_mcp() {
            let raw: Value = serde_json::from_str(reply).map_err(|_| RenewalFailure::Malformed)?;
            google_mcp_scope_field(&raw)
                .map_err(|_| RenewalFailure::Reconnect)?
                .map(str::to_owned)
        } else {
            None
        };
        let token = token.map_err(|_| RenewalFailure::Malformed)?;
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
        if let Some(scope) = google_scope.or(token.scope) {
            p.scopes = self.credentials.parse_granted_scopes(&scope).map_err(|_| {
                if self.credentials.is_google_mcp() {
                    RenewalFailure::Reconnect
                } else {
                    RenewalFailure::Malformed
                }
            })?;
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

pub(super) fn http_error(error: OAuthHttpError) -> RenewalFailure {
    match error {
        OAuthHttpError::Cancelled => RenewalFailure::Cancelled,
        OAuthHttpError::Unavailable => RenewalFailure::Temporary,
        OAuthHttpError::Malformed => RenewalFailure::Malformed,
    }
}

pub(super) fn renewal_provider_error(status: u16, raw: &SecretString) -> RenewalFailure {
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
