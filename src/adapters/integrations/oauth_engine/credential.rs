//! Stored OAuth credentials: payload shapes, scope spelling and fit, and the vault
//! `CredentialAdapter`.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(super) struct VerifiedMailbox(String);
impl VerifiedMailbox {
    pub(super) fn as_str(&self) -> &str {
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
pub(super) struct GoogleV1Payload {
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
pub(super) struct OAuth2V1Payload {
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

pub(super) struct DecodedOAuthPayload {
    pub(super) subject: ExternalSubject,
    pub(super) client: ExternalSubject,
    pub(super) account_label: String,
    pub(super) scopes: Vec<Scope>,
    pub(super) refresh_token: Option<SecretString>,
    pub(super) access_token: Option<SecretString>,
    pub(super) expires_at: Option<DateTime<Utc>>,
    pub(super) generation: CredentialGeneration,
    pub(super) refresh_retry_at: Option<DateTime<Utc>>,
}

/// Generic credential adapter parameterized by an [`OAuthManifestConfig`].
pub(crate) struct OAuthCredentialAdapter {
    pub oauth: OAuthManifestConfig,
    pub client: ExternalSubject,
    pub(super) calendar_userinfo: Option<Arc<OAuthHttpClient>>,
}

impl OAuthCredentialAdapter {
    pub(crate) fn new(oauth: OAuthManifestConfig, client: ExternalSubject) -> Self {
        Self {
            oauth,
            client,
            calendar_userinfo: None,
        }
    }

    fn is_google_v1(&self) -> bool {
        self.oauth.credential_schema == "google-v1"
    }

    pub(super) fn is_google_mcp(&self) -> bool {
        self.oauth.env_prefix == crate::application::integrations::manifests::GOOGLE_MCP_PREFIX
    }

    pub(super) fn parse_granted_scopes(&self, raw: &str) -> IntegrationResult<Vec<Scope>> {
        let scopes = if self.is_google_mcp() {
            raw.split_ascii_whitespace()
                .map(Scope::parse)
                .collect::<IntegrationResult<Vec<_>>>()?
        } else {
            parse_scope_list(raw)?
        };
        self.canonical_scopes(scopes)
    }

    fn exact_scope_fit(
        &self,
        scopes: &[Scope],
        capabilities: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> ScopeFit {
        let capabilities = capabilities.into_iter().collect::<Vec<_>>();
        let required = self
            .oauth
            .requested_scopes(capabilities.iter().map(AsRef::as_ref));
        let granted: BTreeSet<_> = scopes.iter().map(Scope::as_str).collect();
        if granted
            .iter()
            .any(|scope| !required.iter().any(|expected| expected == *scope))
        {
            ScopeFit::Excess
        } else if granted.len() != required.len() {
            ScopeFit::Missing
        } else {
            ScopeFit::Exact
        }
    }

    pub(super) fn canonical_scopes(&self, scopes: Vec<Scope>) -> IntegrationResult<Vec<Scope>> {
        if scopes.len() > MAX_SCOPES {
            return Err(IntegrationError::Limit);
        }
        scopes
            .into_iter()
            .map(|scope| Scope::parse(self.canonical_scope(scope.as_str())))
            .collect::<IntegrationResult<BTreeSet<_>>>()
            .map(|set| set.into_iter().collect())
    }

    /// A scope as this manifest spells it: without a prefix the provider adds when echoing
    /// (Entra's `https://graph.microsoft.com/`), through any alias, and in the manifest's own
    /// case when it names the same scope (finding 02 #1).
    fn canonical_scope<'a>(&'a self, raw: &'a str) -> &'a str {
        // Google agent scopes are case-sensitive. Normalize only the documented email alias.
        if self.is_google_mcp() {
            return match raw {
                "https://www.googleapis.com/auth/userinfo.email" => "email",
                _ => raw,
            };
        }
        let raw = self
            .oauth
            .granted_scope_prefixes
            .iter()
            .find_map(|prefix| {
                raw.get(..prefix.len())
                    .filter(|head| head.eq_ignore_ascii_case(prefix))
                    .map(|_| &raw[prefix.len()..])
            })
            .unwrap_or(raw);
        let raw = self
            .oauth
            .scope_aliases
            .get(raw)
            .map(String::as_str)
            .unwrap_or(raw);
        self.oauth
            .default_scopes
            .iter()
            .chain(self.capability_vocabulary())
            .find(|declared| declared.eq_ignore_ascii_case(raw))
            .map(String::as_str)
            .unwrap_or(raw)
    }

    /// Every scope some capability of this manifest needs, including the capabilities a bundle
    /// app was cut without. Spelling and fit are both judged against this one list (FC-P02-F5).
    fn capability_vocabulary(&self) -> impl Iterator<Item = &String> {
        self.oauth
            .capability_scopes
            .values()
            .flatten()
            .chain(&self.oauth.withheld_capability_scopes)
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

    /// How a token's capability scopes fit an app (finding 02 #4). Only scopes some capability
    /// of this manifest needs count; identity and refresh scopes (`openid`, `offline_access`)
    /// are not capability scopes. A token must carry exactly its app's: fewer and the app cannot
    /// work, more and a narrow app would run with a wider grant.
    pub(super) fn capability_scope_fit(
        &self,
        granted: &[Scope],
        app: &AppDefinition,
    ) -> IntegrationResult<ScopeFit> {
        if self.is_google_mcp() {
            return Ok(
                self.exact_scope_fit(granted, app.capabilities.iter().map(Capability::as_str))
            );
        }
        let required: BTreeSet<String> = self.required_scopes_for_app(app)?.into_iter().collect();
        let carried = self.capability_scopes_in(granted);
        Ok(if !required.is_subset(&carried) {
            ScopeFit::Missing
        } else if carried != required {
            ScopeFit::Excess
        } else {
            ScopeFit::Exact
        })
    }

    /// The scopes among `granted` that some capability of this manifest needs, sorted.
    fn capability_scopes_in(&self, granted: &[Scope]) -> BTreeSet<String> {
        let vocabulary: BTreeSet<&str> = self.capability_vocabulary().map(String::as_str).collect();
        granted
            .iter()
            .map(Scope::as_str)
            .filter(|scope| vocabulary.contains(scope))
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn decode(&self, raw: &SecretString) -> IntegrationResult<DecodedOAuthPayload> {
        if raw.expose_secret().len() > MAX_CREDENTIAL_BYTES {
            return Err(IntegrationError::Invalid);
        }
        if self.is_google_v1() {
            let payload: GoogleV1Payload = serde_json::from_str(raw.expose_secret())
                .map_err(|_| IntegrationError::Credential)?;
            let scopes = self.canonical_scopes(payload.scopes)?;
            if self.is_google_mcp()
                && self.exact_scope_fit(&scopes, self.oauth.capability_scopes.keys())
                    != ScopeFit::Exact
            {
                return Err(IntegrationError::Credential);
            }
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

    pub(super) fn encode(&self, payload: &DecodedOAuthPayload) -> IntegrationResult<SecretString> {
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
        // Neither fewer nor more capability scopes than the app's (finding 02 #4).
        if self.capability_scope_fit(&payload.scopes, app)? != ScopeFit::Exact {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }

    fn validate(&self, raw: &SecretString) -> IntegrationResult<Option<ExternalIdentity>> {
        let payload = self.decode(raw)?;
        // The account is the identity *and* the capability scopes its token carries, so a
        // read-only and a write app connected by one person are separate accounts, and neither
        // connect replaces the other's token (finding 02 #4).
        let capability_scopes = self
            .capability_scopes_in(&payload.scopes)
            .into_iter()
            .collect::<Vec<_>>()
            .join(" ");
        let mut digest = Sha256::new();
        for field in [
            payload.subject.as_str(),
            payload.client.as_str(),
            capability_scopes.as_str(),
        ] {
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
        let calendar_owner = self
            .calendar_userinfo
            .as_ref()
            .map(|http| {
                let pair = CalendarIdentity {
                    http: http.clone(),
                    subject: payload.subject,
                    address:
                        crate::application::integrations::manifests::GoogleMailboxAddress::parse(
                            &payload.account_label,
                        )?,
                };
                Ok::<
                    Box<dyn crate::application::integrations::private::CalendarOwnerProof>,
                    IntegrationError,
                >(Box::new(pair))
            })
            .transpose()?;
        Ok(TypedInjection {
            method: InjectionMethod::Bearer,
            value: payload.access_token.ok_or(IntegrationError::Credential)?,
            calendar_owner,
        })
    }

    fn expired(&self, raw: &SecretString, now: DateTime<Utc>) -> IntegrationResult<bool> {
        Ok(self
            .decode(raw)?
            .expires_at
            .is_some_and(|expires| expires <= now))
    }
}

/// A token response's `scope`, which some providers send as a list rather than one string.
pub(super) fn scope_text_or_list<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum ScopeField {
        Text(String),
        List(Vec<String>),
    }
    Ok(
        Option::<ScopeField>::deserialize(deserializer)?.map(|scope| match scope {
            ScopeField::Text(text) => text,
            ScopeField::List(list) => list.join(" "),
        }),
    )
}
