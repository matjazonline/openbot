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
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

mod google_mcp;
pub(crate) use google_mcp::*;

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
    /// Environment variable vendor token (e.g. `GOOGLE_MCP` -> `INTEGRATION_GOOGLE_MCP_CLIENT_ID` / `_SECRET`).
    pub env_prefix: String,
    pub credential_schema: String,
    pub authorize_url: String,
    pub token_url: String,
    #[serde(default)]
    pub revoke_url: Option<String>,
    #[serde(default)]
    pub default_scopes: Vec<String>,
    /// Maps each manifest capability (e.g. `gmail.read`) to required provider OAuth scopes.
    #[serde(default, deserialize_with = "unique_map")]
    pub capability_scopes: BTreeMap<String, Vec<String>>,
    /// Scopes of the manifest's capabilities that this app does not have, set when a bundle
    /// app is cut from its manifest. A token carrying one is wider than the app (finding 02 #4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withheld_capability_scopes: Vec<String>,
    /// Canonical provider scope aliases (e.g. `email` -> `https://www.googleapis.com/auth/userinfo.email`).
    #[serde(default, deserialize_with = "unique_map")]
    pub scope_aliases: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub pkce_required: bool,
    #[serde(default, deserialize_with = "unique_map")]
    pub extra_auth_params: BTreeMap<String, String>,
    #[serde(default = "default_reusable")]
    pub refresh_policy: OAuthRefreshPolicy,
    #[serde(default = "default_true")]
    pub require_refresh_token: bool,
    #[serde(default)]
    pub token_auth_method: OAuthTokenAuthMethod,
    /// How the authorize request joins scopes: `" "` (RFC 6749) or `","` (e.g. Linear).
    #[serde(default = "default_scope_delimiter")]
    pub scope_delimiter: String,
    /// Prefixes a provider puts on the scopes it echoes back (e.g. Entra's
    /// `https://graph.microsoft.com/`), stripped before granted scopes are compared.
    #[serde(default)]
    pub granted_scope_prefixes: Vec<String>,
    #[serde(default)]
    pub identity_endpoint: Option<String>,
    pub identity_extractor: IdentityExtractor,
}

fn unique_map<'de, D, V>(deserializer: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct UniqueMap<V>(std::marker::PhantomData<V>);
    impl<'de, V: Deserialize<'de>> serde::de::Visitor<'de> for UniqueMap<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a map with unique policy keys")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut source: A,
        ) -> Result<Self::Value, A::Error> {
            let mut entries = BTreeMap::new();
            while let Some((key, value)) = source.next_entry()? {
                if entries.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate policy key"));
                }
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_map(UniqueMap(std::marker::PhantomData))
}

fn default_true() -> bool {
    true
}
impl OAuthManifestConfig {
    /// What a connect for an app with these capabilities asks for: the default (identity and
    /// refresh) scopes, then each capability's scopes, once each. The engine and the consent page
    /// both read it, so what a person is shown is what is requested (finding 02 #4).
    pub fn requested_scopes<'a>(
        &self,
        capabilities: impl IntoIterator<Item = &'a str>,
    ) -> Vec<String> {
        let mut scopes: Vec<String> = Vec::new();
        let capability_scopes = capabilities
            .into_iter()
            .filter_map(|capability| self.capability_scopes.get(capability))
            .flatten();
        for scope in self.default_scopes.iter().chain(capability_scopes) {
            if !scopes.contains(scope) {
                scopes.push(scope.clone());
            }
        }
        scopes
    }
}

fn default_scope_delimiter() -> String {
    " ".to_owned()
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
#[serde(deny_unknown_fields)]
pub struct ConnectorManifest {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub category: ConnectorCategory,
    pub auth_kind: ConnectorAuthKind,
    #[serde(default)]
    pub oauth: Option<OAuthManifestConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_origins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_policies: Vec<PathPolicyRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mcp: Option<GoogleMcpManifest>,
    pub capabilities: Vec<String>,
    /// Named capability subsets offered as separate apps (finding 02 #4): `read_only` and a
    /// write tier, say. Each becomes its own app (`{id}-{bundle}`) that asks for, and may use,
    /// only its own capabilities. Without bundles the manifest is one app with all of them.
    #[serde(default, deserialize_with = "unique_map")]
    pub capability_bundles: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<PresetOperation>,
}

impl ConnectorManifest {
    pub fn parse_json(raw: &str) -> IntegrationResult<Self> {
        let manifest: Self = serde_json::from_str(raw).map_err(|_| IntegrationError::Invalid)?;
        if manifest.mcp.is_some() {
            let keys: BTreeMap<String, serde::de::IgnoredAny> =
                serde_json::from_str(raw).map_err(|_| IntegrationError::Invalid)?;
            if ["allowed_origins", "path_policies", "presets"]
                .iter()
                .any(|key| keys.contains_key(*key))
            {
                return Err(IntegrationError::Invalid);
            }
        }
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
        if let Some(mcp) = &self.mcp {
            return Ok(vec![ApprovedDestination::parse(mcp.endpoint()?.as_str())?]);
        }
        self.allowed_origins
            .iter()
            .map(ApprovedDestination::parse)
            .collect()
    }

    pub fn parsed_capabilities(&self) -> IntegrationResult<Vec<Capability>> {
        self.capabilities.iter().map(Capability::parse).collect()
    }

    pub fn transport_policy(&self) -> IntegrationResult<AppTransportPolicy> {
        if self.mcp.is_some() {
            return Ok(AppTransportPolicy::McpEndpoint);
        }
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
        copy.capability_bundles.clear();
        if let Some(mcp) = &mut copy.mcp {
            mcp.tools.retain(|tool| allowed.contains(tool.capability()));
        }
        if let Some(oauth) = copy.oauth.as_mut() {
            if copy.mcp.is_some() {
                oauth.config_id = copy.id.clone();
            }
            // The app asks for its own capabilities' scopes; the others' are what its token must
            // not carry (finding 02 #4).
            let kept: BTreeSet<String> = oauth
                .capability_scopes
                .iter()
                .filter(|(capability, _)| allowed.contains(capability.as_str()))
                .flat_map(|(_, scopes)| scopes.iter().cloned())
                .collect();
            let withheld: BTreeSet<String> = oauth
                .capability_scopes
                .iter()
                .filter(|(capability, _)| !allowed.contains(capability.as_str()))
                .flat_map(|(_, scopes)| scopes.iter().cloned())
                .filter(|scope| !kept.contains(scope))
                .collect();
            oauth
                .capability_scopes
                .retain(|capability, _| allowed.contains(capability.as_str()));
            oauth.withheld_capability_scopes.extend(withheld);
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

    /// The apps this manifest registers: one per capability bundle, or itself when it has none.
    pub fn apps(&self) -> IntegrationResult<Vec<Self>> {
        if self.capability_bundles.is_empty() {
            return Ok(vec![self.clone()]);
        }
        self.capability_bundles
            .iter()
            .map(|(bundle, capabilities)| {
                let capabilities: Vec<&str> = capabilities.iter().map(String::as_str).collect();
                let mut app =
                    self.with_capability_subset(format!("{}-{bundle}", self.id), &capabilities)?;
                app.display_name = format!("{} ({})", self.display_name, bundle.replace('_', " "));
                Ok(app)
            })
            .collect()
    }

    pub fn validate(&self) -> IntegrationResult<()> {
        AppId::parse(&self.id)?;
        if self.display_name.trim().is_empty()
            || self.description.trim().is_empty()
            || self.capabilities.is_empty()
            || self.capabilities.len() > MAX_MANIFEST_CAPABILITIES
        {
            return Err(IntegrationError::Invalid);
        }

        match &self.mcp {
            Some(mcp) => {
                if !self.allowed_origins.is_empty()
                    || !self.path_policies.is_empty()
                    || !self.presets.is_empty()
                {
                    return Err(IntegrationError::Invalid);
                }
                mcp.validate(self)?;
            }
            None => {
                if self.allowed_origins.is_empty()
                    || self.allowed_origins.len() > MAX_MANIFEST_ORIGINS
                    || self.path_policies.is_empty()
                    || self.path_policies.len() > MAX_MANIFEST_PATH_POLICIES
                    || self.presets.is_empty()
                    || self.presets.len() > MAX_MANIFEST_PRESETS
                    || self
                        .oauth
                        .as_ref()
                        .is_some_and(|oauth| oauth.env_prefix == GOOGLE_MCP_PREFIX)
                {
                    return Err(IntegrationError::Invalid);
                }
            }
        }

        // Validate every allowed origin is strict HTTPS with no path/query/fragment/credentials.
        let mut origins = BTreeSet::new();
        for origin in &self.allowed_origins {
            let dest = ApprovedDestination::parse(origin)?;
            let parsed = url::Url::parse(dest.as_str()).map_err(|_| IntegrationError::Invalid)?;
            if parsed.scheme() != "https"
                || parsed.path() != "/"
                || !origins.insert(dest.as_str().to_owned())
            {
                return Err(IntegrationError::Invalid);
            }
        }

        // Bundles are named capability subsets of an OAuth app; a static app's provider and
        // config ids derive from its own id, so it cannot be split.
        if !self.capability_bundles.is_empty() && self.oauth.is_none()
            || self.capability_bundles.len() > 8
            || self.capability_bundles.iter().any(|(name, capabilities)| {
                !name.starts_with(|c: char| c.is_ascii_lowercase())
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                    || name.len() > 32
                    || capabilities.is_empty()
                    || capabilities.iter().collect::<BTreeSet<_>>().len() != capabilities.len()
                    || capabilities
                        .iter()
                        .any(|capability| !self.capabilities.contains(capability))
            })
        {
            return Err(IntegrationError::Invalid);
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
    for scope in &oauth.withheld_capability_scopes {
        Scope::parse(scope)?;
    }
    if !matches!(oauth.scope_delimiter.as_str(), " " | ",")
        || oauth.granted_scope_prefixes.len() > 4
        || oauth
            .granted_scope_prefixes
            .iter()
            .any(|prefix| validate_https_endpoint(prefix).is_err() || !prefix.ends_with('/'))
    {
        return Err(IntegrationError::Invalid);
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
    (
        "google_calendar",
        include_str!("definitions/google_calendar.json"),
    ),
    ("gmail_mcp", include_str!("definitions/gmail_mcp.json")),
    (
        "calendar_mcp-read_only",
        include_str!("definitions/calendar_mcp-read_only.json"),
    ),
    (
        "calendar_mcp-create_event",
        include_str!("definitions/calendar_mcp-create_event.json"),
    ),
    ("sheets_mcp", include_str!("definitions/sheets_mcp.json")),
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

#[cfg(test)]
pub(crate) fn calendar_mcp_oauth_fixture_manifest() -> ConnectorManifest {
    builtin_manifest("calendar_mcp-read_only").unwrap()
}

#[cfg(test)]
mod bundle_tests {
    use super::*;
    use crate::application::integrations::destinations::{AppTransportPolicy, HttpMethodPolicy};

    fn allows(app: &ConnectorManifest, method: HttpMethodPolicy, path: &str) -> bool {
        let capabilities = app.parsed_capabilities().unwrap();
        let AppTransportPolicy::HttpRules { rules } = app.transport_policy().unwrap() else {
            panic!("manifest apps use HTTP rules");
        };
        rules
            .iter()
            .any(|rule| rule.matches(method, path, &capabilities))
    }

    /// Finding 02 #4: each capability bundle is its own app that asks for, and may use, only
    /// its own capabilities. A read-only app requests no write scope and has no write rule, so
    /// it can neither obtain nor use write access, whatever its token would allow.
    #[test]
    fn capability_bundles_become_least_privilege_apps() {
        let github = builtin_manifest("github").unwrap();
        let apps = github.apps().unwrap();
        let ids: Vec<&str> = apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(ids, ["github-issue_pr_write", "github-read_only"]);
        let read_only = &apps[1];
        let write = &apps[0];
        assert_eq!(read_only.capabilities, ["github.repo.read"]);
        let oauth = github.oauth.as_ref().unwrap();
        let requested = |app: &ConnectorManifest| {
            oauth.requested_scopes(app.capabilities.iter().map(String::as_str))
        };
        assert_eq!(requested(read_only), ["read:user"]);
        assert!(requested(write).contains(&"repo".to_owned()));

        assert!(allows(
            read_only,
            HttpMethodPolicy::Get,
            "/repos/acme/api/issues"
        ));
        for (method, path) in [
            (HttpMethodPolicy::Post, "/repos/acme/api/issues"),
            (HttpMethodPolicy::Patch, "/repos/acme/api"),
        ] {
            assert!(!allows(read_only, method, path), "{method:?} {path}");
        }
        // The write tier reaches issues and pull requests, not the repository itself.
        assert!(allows(
            write,
            HttpMethodPolicy::Post,
            "/repos/acme/api/issues"
        ));
        assert!(allows(
            write,
            HttpMethodPolicy::Patch,
            "/repos/acme/api/pulls/7"
        ));
        assert!(allows(
            write,
            HttpMethodPolicy::Post,
            "/repos/acme/api/issues/7/comments"
        ));
        assert!(!allows(write, HttpMethodPolicy::Patch, "/repos/acme/api"));
        assert!(!allows(
            write,
            HttpMethodPolicy::Post,
            "/repos/acme/api/hooks"
        ));

        // HubSpot's token response carries no `scope`, so its read-only app is bounded by its
        // rules alone: it keeps GET and loses POST and PATCH.
        let hubspot = builtin_manifest("hubspot").unwrap().apps().unwrap();
        let read_only = hubspot
            .iter()
            .find(|app| app.id == "hubspot-read_only")
            .unwrap();
        assert!(allows(
            read_only,
            HttpMethodPolicy::Get,
            "/crm/v3/objects/contacts/1"
        ));
        for method in [HttpMethodPolicy::Post, HttpMethodPolicy::Patch] {
            assert!(!allows(read_only, method, "/crm/v3/objects/contacts/1"));
        }

        // Google would merge Gmail and Calendar grants into one token.
        for vendor in [
            "gmail_mcp",
            "calendar_mcp-read_only",
            "calendar_mcp-create_event",
        ] {
            let manifest = builtin_manifest(vendor).unwrap();
            assert!(
                !manifest
                    .oauth
                    .unwrap()
                    .extra_auth_params
                    .contains_key("include_granted_scopes"),
                "{vendor}"
            );
        }
        // Every built-in bundle is valid as its own app.
        for manifest in builtin_manifests().unwrap() {
            for app in manifest.apps().unwrap() {
                app.validate().unwrap();
            }
        }
    }

    /// Finding 02 #4: `*` stands for exactly one non-empty segment and must be a whole segment.
    #[test]
    fn path_wildcards_match_one_segment() {
        use crate::application::integrations::destinations::{
            ApiExactPath, ApiPathPattern, ApiPathPrefix,
        };
        let exact = ApiPathPattern::Exact(ApiExactPath::parse("/repos/*/*/issues").unwrap());
        assert!(exact.matches("/repos/acme/api/issues"));
        for path in [
            "/repos/acme/issues",
            "/repos//api/issues",
            "/repos/acme/api/issues/1",
        ] {
            assert!(!exact.matches(path), "{path}");
        }
        let prefix = ApiPathPattern::Prefix(ApiPathPrefix::parse("/repos/*/*/pulls/").unwrap());
        assert!(prefix.matches("/repos/acme/api/pulls/7/reviews"));
        assert!(!prefix.matches("/repos/acme/api/pulls"));
        assert!(!prefix.matches("/repos/acme/pulls/7"));
        assert!(ApiPathPrefix::parse("/repos/a*/").is_err());
        assert!(ApiExactPath::parse("/repos/**").is_err());
    }
}

#[cfg(test)]
#[test]
fn gmail_mcp_oauth_manifest_rejects_duplicate_policy_map_keys() {
    let source = include_str!("definitions/gmail_mcp.json");
    for (field, entry) in [
        ("capability_bundles", "\"read_only\": [\"gmail.read\"],"),
        ("capability_scopes", "\"gmail.read\": [\"discarded\"],"),
    ] {
        let marker = format!("\"{field}\": {{");
        let duplicated = source.replacen(&marker, &format!("{marker}{entry}"), 1);
        assert_ne!(source, duplicated);
        assert!(
            ConnectorManifest::parse_json(&duplicated).is_err(),
            "{field}"
        );
    }
}
