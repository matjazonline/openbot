//! Declarative connector manifests validated at startup and in CI.
//!
//! Manifests are pure, non-secret metadata describing OAuth/static authentication,
//! closed HTTPS origins, method/path/capability policies, and typed preset operations.
use crate::{
    application::integrations::destinations::{
        ApiExactPath, ApiPathPattern, ApiPathPrefix, AppTransportPolicy, HttpMethodPolicy,
        HttpPathRule,
    },
    domain::integrations::{
        AppId, AuthConfigId, Capability, CredentialSchema, IntegrationError, IntegrationResult,
        ProviderId, Scope, authority::ApprovedDestination,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::OnceLock};

pub const MAX_MANIFEST_ORIGINS: usize = 16;
pub const MAX_MANIFEST_PATH_POLICIES: usize = 64;
pub const MAX_MANIFEST_PRESETS: usize = 64;
pub const MAX_MANIFEST_CAPABILITIES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorCategory {
    Email,
    Calendar,
    Crm,
    Payments,
    IssueTracking,
    Docs,
    Code,
}
impl ConnectorCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Email => "Email",
            Self::Calendar => "Calendar",
            Self::Crm => "CRM",
            Self::Payments => "Payments",
            Self::IssueTracking => "Issue Tracking",
            Self::Docs => "Docs",
            Self::Code => "Code",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectorAuthKind {
    OAuth2Pkce,
    ApiKeyHeader { header: String },
    BearerToken,
    BasicAuth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthRefreshPolicy {
    Reusable,
    StrictRotating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthTokenAuthMethod {
    #[default]
    BodyParams,
    BasicHeader,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum IdentityExtractor {
    /// OpenID Connect userinfo profile requiring `sub`, `email`, and `email_verified == true`.
    OidcEmailVerified,
    /// Extract subject and display label from a JSON GET identity endpoint using dot-paths.
    JsonPath {
        subject_field: String,
        label_field: String,
    },
    /// Extract subject and display label via a read-only GraphQL viewer query POSTed to `identity_endpoint`.
    GraphQl {
        query: String,
        subject_field: String,
        label_field: String,
    },
    /// Extract subject and display label directly from the OAuth token-exchange JSON payload.
    TokenResponse {
        subject_field: String,
        label_field: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthManifestConfig {
    pub provider_id: String,
    pub config_id: String,
    /// Environment variable vendor token (e.g. `GOOGLE` -> `INTEGRATION_GOOGLE_CLIENT_ID` / `_SECRET`).
    pub env_prefix: String,
    pub credential_schema: String,
    pub authorize_url: String,
    pub token_url: String,
    #[serde(default)]
    pub revoke_url: Option<String>,
    #[serde(default)]
    pub default_scopes: Vec<String>,
    #[serde(default)]
    pub scope_bundles: BTreeMap<String, Vec<String>>,
    /// Maps each manifest capability (e.g. `gmail.read`) to required provider OAuth scopes.
    #[serde(default)]
    pub capability_scopes: BTreeMap<String, Vec<String>>,
    /// Canonical provider scope aliases (e.g. `email` -> `https://www.googleapis.com/auth/userinfo.email`).
    #[serde(default)]
    pub scope_aliases: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub pkce_required: bool,
    #[serde(default)]
    pub extra_auth_params: BTreeMap<String, String>,
    #[serde(default = "default_reusable")]
    pub refresh_policy: OAuthRefreshPolicy,
    #[serde(default = "default_true")]
    pub require_refresh_token: bool,
    #[serde(default)]
    pub token_auth_method: OAuthTokenAuthMethod,
    #[serde(default)]
    pub identity_endpoint: Option<String>,
    pub identity_extractor: IdentityExtractor,
}

fn default_true() -> bool {
    true
}
fn default_reusable() -> OAuthRefreshPolicy {
    OAuthRefreshPolicy::Reusable
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathPolicyRule {
    pub methods: Vec<HttpMethodPolicy>,
    /// Path prefix (must start and end with `/`) or exact path (when `exact == true`).
    pub path_prefix: String,
    #[serde(default)]
    pub exact: bool,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
}
impl PathPolicyRule {
    pub fn to_http_rule(&self) -> IntegrationResult<HttpPathRule> {
        if self.methods.is_empty() {
            return Err(IntegrationError::Invalid);
        }
        let pattern = if self.exact {
            ApiPathPattern::Exact(ApiExactPath::parse(&self.path_prefix)?)
        } else {
            ApiPathPattern::Prefix(ApiPathPrefix::parse(&self.path_prefix)?)
        };
        let required_capabilities = self
            .required_capabilities
            .iter()
            .map(Capability::parse)
            .collect::<IntegrationResult<Vec<_>>>()?;
        Ok(HttpPathRule {
            methods: self.methods.clone(),
            pattern,
            required_capabilities,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetOperation {
    pub name: String,
    pub description: String,
    pub method: HttpMethodPolicy,
    pub path_template: String,
    pub input_schema: Value,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    /// True for APIs whose read/query endpoint uses HTTP POST (e.g., GraphQL query or Notion search).
    #[serde(default)]
    pub read_only_operation: bool,
    pub requires_approval_default: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorManifest {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub category: ConnectorCategory,
    pub auth_kind: ConnectorAuthKind,
    #[serde(default)]
    pub oauth: Option<OAuthManifestConfig>,
    pub allowed_origins: Vec<String>,
    pub path_policies: Vec<PathPolicyRule>,
    pub capabilities: Vec<String>,
    pub presets: Vec<PresetOperation>,
}

impl ConnectorManifest {
    pub fn parse_json(raw: &str) -> IntegrationResult<Self> {
        let manifest: Self = serde_json::from_str(raw).map_err(|_| IntegrationError::Invalid)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn app_id(&self) -> IntegrationResult<AppId> {
        AppId::parse(&self.id)
    }

    pub fn provider_id(&self) -> IntegrationResult<ProviderId> {
        match &self.oauth {
            Some(oauth) => ProviderId::parse(&oauth.provider_id),
            None => ProviderId::parse(&self.id),
        }
    }

    pub fn config_id(&self) -> IntegrationResult<AuthConfigId> {
        match &self.oauth {
            Some(oauth) => AuthConfigId::parse(&oauth.config_id),
            None => AuthConfigId::parse(format!("{}-static", self.id)),
        }
    }

    pub fn destinations(&self) -> IntegrationResult<Vec<ApprovedDestination>> {
        self.allowed_origins
            .iter()
            .map(ApprovedDestination::parse)
            .collect()
    }

    pub fn parsed_capabilities(&self) -> IntegrationResult<Vec<Capability>> {
        self.capabilities.iter().map(Capability::parse).collect()
    }

    pub fn transport_policy(&self) -> IntegrationResult<AppTransportPolicy> {
        let rules = self
            .path_policies
            .iter()
            .map(PathPolicyRule::to_http_rule)
            .collect::<IntegrationResult<Vec<_>>>()?;
        Ok(AppTransportPolicy::HttpRules { rules })
    }

    /// Returns a copy of this manifest scoped down to a named `scope_bundles` tier (e.g. `read_only`)
    /// with only the capabilities and presets supported by that bundle.
    pub fn with_capability_subset(
        &self,
        app_id: impl Into<String>,
        capabilities: &[&str],
    ) -> IntegrationResult<Self> {
        let mut copy = self.clone();
        copy.id = app_id.into();
        let allowed: std::collections::BTreeSet<&str> = capabilities.iter().copied().collect();
        for cap in &allowed {
            if !self.capabilities.iter().any(|c| c == cap) {
                return Err(IntegrationError::Invalid);
            }
        }
        copy.capabilities = self
            .capabilities
            .iter()
            .filter(|c| allowed.contains(c.as_str()))
            .cloned()
            .collect();
        copy.path_policies.retain(|rule| {
            rule.required_capabilities
                .iter()
                .all(|cap| allowed.contains(cap.as_str()))
        });
        if let Some(oauth) = copy.oauth.as_mut() {
            oauth
                .capability_scopes
                .retain(|cap, _| allowed.contains(cap.as_str()));
        }
        copy.presets.retain(|preset| {
            preset
                .required_capabilities
                .iter()
                .all(|cap| allowed.contains(cap.as_str()))
        });
        copy.validate()?;
        Ok(copy)
    }

    pub fn validate(&self) -> IntegrationResult<()> {
        AppId::parse(&self.id)?;
        if self.display_name.trim().is_empty()
            || self.description.trim().is_empty()
            || self.allowed_origins.is_empty()
            || self.allowed_origins.len() > MAX_MANIFEST_ORIGINS
            || self.path_policies.is_empty()
            || self.path_policies.len() > MAX_MANIFEST_PATH_POLICIES
            || self.capabilities.is_empty()
            || self.capabilities.len() > MAX_MANIFEST_CAPABILITIES
            || self.presets.is_empty()
            || self.presets.len() > MAX_MANIFEST_PRESETS
        {
            return Err(IntegrationError::Invalid);
        }

        // Validate every allowed origin is strict HTTPS with no path/query/fragment/credentials.
        for origin in &self.allowed_origins {
            let dest = ApprovedDestination::parse(origin)?;
            let parsed = url::Url::parse(dest.as_str()).map_err(|_| IntegrationError::Invalid)?;
            if parsed.scheme() != "https" || parsed.path() != "/" {
                return Err(IntegrationError::Invalid);
            }
        }

        // Validate capabilities are unique and valid.
        let mut cap_set = std::collections::BTreeSet::new();
        for cap in &self.capabilities {
            Capability::parse(cap)?;
            if !cap_set.insert(cap.as_str()) {
                return Err(IntegrationError::Invalid);
            }
        }

        // Validate auth_kind & OAuth block consistency.
        match (&self.auth_kind, &self.oauth) {
            (ConnectorAuthKind::OAuth2Pkce, Some(oauth)) => {
                validate_oauth_config(oauth, &cap_set)?;
            }
            (ConnectorAuthKind::OAuth2Pkce, None) => return Err(IntegrationError::Invalid),
            (ConnectorAuthKind::ApiKeyHeader { header }, None) => {
                if header.is_empty()
                    || header.len() > 128
                    || !header
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return Err(IntegrationError::Invalid);
                }
            }
            (ConnectorAuthKind::BearerToken | ConnectorAuthKind::BasicAuth, None) => {}
            (_, Some(_)) => return Err(IntegrationError::Invalid),
        }

        // Validate path policies.
        let compiled_rules = self
            .path_policies
            .iter()
            .map(PathPolicyRule::to_http_rule)
            .collect::<IntegrationResult<Vec<_>>>()?;
        for rule in &self.path_policies {
            for cap in &rule.required_capabilities {
                if !cap_set.contains(cap.as_str()) {
                    return Err(IntegrationError::Invalid);
                }
            }
        }

        // Validate presets: unique names, valid schemas, valid path templates matching a rule
        // under the preset's own required_capabilities, and mutating presets default to
        // requires_approval_default = true.
        let mut preset_names = std::collections::BTreeSet::new();
        for preset in &self.presets {
            if preset.name.trim().is_empty()
                || preset.description.trim().is_empty()
                || !preset_names.insert(preset.name.as_str())
            {
                return Err(IntegrationError::Invalid);
            }
            validate_json_schema(&preset.input_schema)?;
            let mut preset_caps = Vec::with_capacity(preset.required_capabilities.len());
            for cap in &preset.required_capabilities {
                if !cap_set.contains(cap.as_str()) {
                    return Err(IntegrationError::Invalid);
                }
                preset_caps.push(Capability::parse(cap)?);
            }
            let sample_path = validate_and_sample_path_template(&preset.path_template)?;
            let matched = compiled_rules
                .iter()
                .any(|rule| rule.matches(preset.method, &sample_path, &preset_caps));
            if !matched {
                return Err(IntegrationError::Invalid);
            }
            let is_mutating = preset.method.is_mutating() && !preset.read_only_operation;
            if is_mutating && !preset.requires_approval_default {
                return Err(IntegrationError::Invalid);
            }
        }

        Ok(())
    }
}

fn validate_https_endpoint(raw: &str) -> IntegrationResult<()> {
    let parsed = url::Url::parse(raw).map_err(|_| IntegrationError::Invalid)?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(IntegrationError::Invalid);
    }
    Ok(())
}

fn validate_oauth_config(
    oauth: &OAuthManifestConfig,
    capabilities: &std::collections::BTreeSet<&str>,
) -> IntegrationResult<()> {
    ProviderId::parse(&oauth.provider_id)?;
    AuthConfigId::parse(&oauth.config_id)?;
    CredentialSchema::parse(&oauth.credential_schema)?;
    if oauth.env_prefix.is_empty()
        || !oauth
            .env_prefix
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(IntegrationError::Invalid);
    }
    validate_https_endpoint(&oauth.authorize_url)?;
    validate_https_endpoint(&oauth.token_url)?;
    if let Some(revoke) = &oauth.revoke_url {
        validate_https_endpoint(revoke)?;
    }
    if let Some(identity) = &oauth.identity_endpoint {
        validate_https_endpoint(identity)?;
    }
    match &oauth.identity_extractor {
        IdentityExtractor::OidcEmailVerified => {
            if oauth.identity_endpoint.is_none() {
                return Err(IntegrationError::Invalid);
            }
        }
        IdentityExtractor::JsonPath {
            subject_field,
            label_field,
        } => {
            if oauth.identity_endpoint.is_none()
                || subject_field.trim().is_empty()
                || label_field.trim().is_empty()
            {
                return Err(IntegrationError::Invalid);
            }
        }
        IdentityExtractor::GraphQl {
            query,
            subject_field,
            label_field,
        } => {
            if oauth.identity_endpoint.is_none()
                || query.trim().is_empty()
                || subject_field.trim().is_empty()
                || label_field.trim().is_empty()
            {
                return Err(IntegrationError::Invalid);
            }
        }
        IdentityExtractor::TokenResponse {
            subject_field,
            label_field,
        } => {
            if subject_field.trim().is_empty() || label_field.trim().is_empty() {
                return Err(IntegrationError::Invalid);
            }
        }
    }
    for scope in &oauth.default_scopes {
        Scope::parse(scope)?;
    }
    for scopes in oauth.scope_bundles.values() {
        for scope in scopes {
            Scope::parse(scope)?;
        }
    }
    for (cap, scopes) in &oauth.capability_scopes {
        if !capabilities.contains(cap.as_str()) {
            return Err(IntegrationError::Invalid);
        }
        for scope in scopes {
            Scope::parse(scope)?;
        }
    }
    for (from, to) in &oauth.scope_aliases {
        Scope::parse(from)?;
        Scope::parse(to)?;
    }
    for (key, value) in &oauth.extra_auth_params {
        if key.trim().is_empty()
            || value.chars().any(char::is_control)
            || matches!(
                key.to_ascii_lowercase().as_str(),
                "client_id"
                    | "client_secret"
                    | "redirect_uri"
                    | "response_type"
                    | "scope"
                    | "state"
                    | "code_challenge"
                    | "code_challenge_method"
                    | "code"
                    | "code_verifier"
                    | "grant_type"
            )
        {
            return Err(IntegrationError::Invalid);
        }
    }
    Ok(())
}

fn validate_json_schema(schema: &Value) -> IntegrationResult<()> {
    let Some(obj) = schema.as_object() else {
        return Err(IntegrationError::Invalid);
    };
    if obj.get("type").and_then(Value::as_str) != Some("object") {
        return Err(IntegrationError::Invalid);
    }
    if let Some(props) = obj.get("properties")
        && !props.is_object()
    {
        return Err(IntegrationError::Invalid);
    }
    if let Some(required) = obj.get("required") {
        let Some(arr) = required.as_array() else {
            return Err(IntegrationError::Invalid);
        };
        let props = obj.get("properties").and_then(Value::as_object);
        for field in arr {
            let Some(name) = field.as_str() else {
                return Err(IntegrationError::Invalid);
            };
            if props.is_none_or(|p| !p.contains_key(name)) {
                return Err(IntegrationError::Invalid);
            }
        }
    }
    crate::application::services::tool_schema::compile(schema)
        .map_err(|_| IntegrationError::Invalid)?;
    Ok(())
}

fn validate_and_sample_path_template(template: &str) -> IntegrationResult<String> {
    if template.is_empty()
        || template.len() > 1024
        || !template.starts_with('/')
        || template.starts_with("//")
        || template.contains(['%', '?', '#', '\\'])
        || template.bytes().any(|b| !(33..=126).contains(&b))
    {
        return Err(IntegrationError::Invalid);
    }
    let mut sample = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut param = String::new();
            let mut closed = false;
            for inner in chars.by_ref() {
                if inner == '}' {
                    closed = true;
                    break;
                }
                if !inner.is_ascii_alphanumeric() && inner != '_' && inner != '-' {
                    return Err(IntegrationError::Invalid);
                }
                param.push(inner);
            }
            if !closed || param.is_empty() {
                return Err(IntegrationError::Invalid);
            }
            sample.push_str("sample");
        } else if ch == '}' {
            return Err(IntegrationError::Invalid);
        } else {
            sample.push(ch);
        }
    }
    if sample.split('/').any(|seg| matches!(seg, "." | "..")) {
        return Err(IntegrationError::Invalid);
    }
    Ok(sample)
}

const EMBEDDED_MANIFESTS: &[(&str, &str)] = &[
    ("gmail", include_str!("definitions/gmail.json")),
    (
        "google_calendar",
        include_str!("definitions/google_calendar.json"),
    ),
    (
        "microsoft_outlook",
        include_str!("definitions/microsoft_outlook.json"),
    ),
    ("hubspot", include_str!("definitions/hubspot.json")),
    ("stripe", include_str!("definitions/stripe.json")),
    ("github", include_str!("definitions/github.json")),
    ("linear", include_str!("definitions/linear.json")),
    ("notion", include_str!("definitions/notion.json")),
];

static PARSED_MANIFESTS: OnceLock<Vec<ConnectorManifest>> = OnceLock::new();

/// Loads and validates every curated first-party connector manifest shipped in this binary.
pub fn builtin_manifests() -> IntegrationResult<&'static [ConnectorManifest]> {
    if let Some(loaded) = PARSED_MANIFESTS.get() {
        return Ok(loaded.as_slice());
    }
    let mut manifests = Vec::with_capacity(EMBEDDED_MANIFESTS.len());
    let mut seen_ids = std::collections::BTreeSet::new();
    for (expected_id, raw) in EMBEDDED_MANIFESTS {
        let manifest = ConnectorManifest::parse_json(raw)?;
        if manifest.id != *expected_id || !seen_ids.insert(manifest.id.clone()) {
            return Err(IntegrationError::Invalid);
        }
        manifests.push(manifest);
    }
    let _ = PARSED_MANIFESTS.set(manifests);
    Ok(PARSED_MANIFESTS.get().expect("initialized").as_slice())
}

pub fn builtin_manifest(id: &str) -> IntegrationResult<ConnectorManifest> {
    builtin_manifests()?
        .iter()
        .find(|m| m.id == id)
        .cloned()
        .ok_or(IntegrationError::NotFound)
}
