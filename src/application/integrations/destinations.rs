//! Code-owned app restrictions supplement the exact destination approved by the owner.
use crate::domain::integrations::{Capability, IntegrationError, IntegrationResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ApiPathPrefix(String);
impl ApiPathPrefix {
    pub fn parse(value: impl Into<String>) -> IntegrationResult<Self> {
        let value = value.into();
        if value.len() > 1024
            || !value.starts_with('/')
            || !value.ends_with('/')
            || value.starts_with("//")
            || value.contains(['%', '?', '#', '\\'])
            || value.split('/').any(|part| matches!(part, "." | ".."))
            || value
                .split('/')
                .any(|part| part.contains('*') && part != "*")
            || value.bytes().any(|b| !(33..=126).contains(&b))
        {
            return Err(IntegrationError::Invalid);
        }
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for ApiPathPrefix {
    type Error = IntegrationError;
    fn try_from(value: String) -> IntegrationResult<Self> {
        Self::parse(value)
    }
}
impl From<ApiPathPrefix> for String {
    fn from(value: ApiPathPrefix) -> Self {
        value.0
    }
}

/// Exact normalized API path (e.g. `/graphql` or `/v1/search`) without query, fragment, or traversal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ApiExactPath(String);
impl ApiExactPath {
    pub fn parse(value: impl Into<String>) -> IntegrationResult<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 1024
            || !value.starts_with('/')
            || value.starts_with("//")
            || value.contains(['%', '?', '#', '\\'])
            || value.split('/').any(|part| matches!(part, "." | ".."))
            || value
                .split('/')
                .any(|part| part.contains('*') && part != "*")
            || value.bytes().any(|b| !(33..=126).contains(&b))
        {
            return Err(IntegrationError::Invalid);
        }
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for ApiExactPath {
    type Error = IntegrationError;
    fn try_from(value: String) -> IntegrationResult<Self> {
        Self::parse(value)
    }
}
impl From<ApiExactPath> for String {
    fn from(value: ApiExactPath) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethodPolicy {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}
impl HttpMethodPolicy {
    pub fn parse(raw: &str) -> IntegrationResult<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "GET" => Ok(Self::Get),
            "HEAD" => Ok(Self::Head),
            "POST" => Ok(Self::Post),
            "PUT" => Ok(Self::Put),
            "PATCH" => Ok(Self::Patch),
            "DELETE" => Ok(Self::Delete),
            "OPTIONS" => Ok(Self::Options),
            _ => Err(IntegrationError::Invalid),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Options => "OPTIONS",
        }
    }
    pub fn is_mutating(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Patch | Self::Delete)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "match", content = "value", rename_all = "snake_case")]
pub enum ApiPathPattern {
    Prefix(ApiPathPrefix),
    Exact(ApiExactPath),
}
impl ApiPathPattern {
    /// A `*` segment matches exactly one non-empty path segment (`/repos/*/*/issues`), so a rule
    /// can name a resource under a variable owner and repository (finding 02 #4). Patterns
    /// without `*` match as plain prefixes or exact paths. Paths reach this already free of
    /// percent-encoding and dot segments.
    pub fn matches(&self, path: &str) -> bool {
        let (pattern, prefix) = match self {
            Self::Prefix(prefix) => (prefix.as_str(), true),
            Self::Exact(exact) => (exact.as_str(), false),
        };
        if !pattern.contains('*') {
            return if prefix {
                path.starts_with(pattern)
            } else {
                path == pattern
            };
        }
        let wanted: Vec<&str> = pattern.split('/').collect();
        let actual: Vec<&str> = path.split('/').collect();
        // A prefix ends in `/`: its last (empty) segment stands for whatever follows.
        let compared = if prefix {
            wanted.len() - 1
        } else {
            wanted.len()
        };
        let long_enough = if prefix {
            actual.len() >= wanted.len()
        } else {
            actual.len() == wanted.len()
        };
        long_enough
            && wanted[..compared].iter().zip(&actual).all(|(want, got)| {
                if *want == "*" {
                    !got.is_empty()
                } else {
                    want == got
                }
            })
    }
}

/// Method + path + capability allowlist rule enforced before credential resolution or dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpPathRule {
    pub methods: Vec<HttpMethodPolicy>,
    pub pattern: ApiPathPattern,
    #[serde(default)]
    pub required_capabilities: Vec<Capability>,
}
impl HttpPathRule {
    pub fn matches(
        &self,
        method: HttpMethodPolicy,
        path: &str,
        granted_capabilities: &[Capability],
    ) -> bool {
        self.methods.contains(&method)
            && self.pattern.matches(path)
            && self
                .required_capabilities
                .iter()
                .all(|required| granted_capabilities.contains(required))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AppTransportPolicy {
    OwnerApproved,
    OwnerApprovedHttp,
    HttpPaths {
        prefixes: Vec<ApiPathPrefix>,
    },
    /// Method-, path-, and capability-aware allowlist driven by declarative connector manifests.
    HttpRules {
        rules: Vec<HttpPathRule>,
    },
    /// The registration's destinations must contain the exact verified endpoint.
    McpEndpoint,
}
impl AppTransportPolicy {
    pub(crate) fn kind(
        &self,
        kind: crate::domain::integrations::authority::InvocationKind,
    ) -> IntegrationResult<()> {
        use crate::domain::integrations::authority::InvocationKind;
        match kind {
            InvocationKind::DeterministicHttp if !matches!(self, Self::McpEndpoint) => Ok(()),
            InvocationKind::DeterministicMcp => self.mcp(),
            _ => Err(IntegrationError::Denied),
        }
    }
    pub(crate) fn validate_registration(&self, destinations: usize) -> IntegrationResult<()> {
        match self {
            Self::HttpPaths { prefixes }
                if destinations == 0 || prefixes.is_empty() || prefixes.len() > 16 =>
            {
                Err(IntegrationError::Invalid)
            }
            Self::HttpRules { rules }
                if destinations == 0
                    || rules.is_empty()
                    || rules.len() > 64
                    || rules.iter().any(|rule| rule.methods.is_empty()) =>
            {
                Err(IntegrationError::Invalid)
            }
            Self::McpEndpoint if destinations == 0 => Err(IntegrationError::Invalid),
            _ => Ok(()),
        }
    }
    pub(crate) fn http(&self, url: &url::Url) -> IntegrationResult<()> {
        match self {
            Self::OwnerApproved | Self::OwnerApprovedHttp => Ok(()),
            Self::HttpPaths { prefixes }
                if url.scheme() == "https"
                    && !url.path().contains('%')
                    && prefixes
                        .iter()
                        .any(|prefix| url.path().starts_with(&prefix.0)) =>
            {
                Ok(())
            }
            Self::HttpRules { rules }
                if url.scheme() == "https"
                    && !url.path().contains('%')
                    && !url
                        .path()
                        .split('/')
                        .any(|segment| matches!(segment, "." | ".."))
                    && rules.iter().any(|rule| rule.pattern.matches(url.path())) =>
            {
                Ok(())
            }
            _ => Err(IntegrationError::Denied),
        }
    }
    pub(crate) fn http_request(
        &self,
        method: &str,
        url: &url::Url,
        granted_capabilities: &[Capability],
    ) -> IntegrationResult<()> {
        match self {
            Self::OwnerApproved | Self::OwnerApprovedHttp => Ok(()),
            Self::HttpPaths { .. } => self.http(url),
            Self::HttpRules { rules } => {
                if url.scheme() != "https"
                    || url.path().contains('%')
                    || url
                        .path()
                        .split('/')
                        .any(|segment| matches!(segment, "." | ".."))
                {
                    return Err(IntegrationError::Denied);
                }
                let method =
                    HttpMethodPolicy::parse(method).map_err(|_| IntegrationError::Denied)?;
                if rules
                    .iter()
                    .any(|rule| rule.matches(method, url.path(), granted_capabilities))
                {
                    Ok(())
                } else {
                    Err(IntegrationError::Denied)
                }
            }
            Self::McpEndpoint => Err(IntegrationError::Denied),
        }
    }
    pub(crate) fn mcp(&self) -> IntegrationResult<()> {
        match self {
            Self::OwnerApproved | Self::McpEndpoint => Ok(()),
            Self::HttpPaths { .. } | Self::HttpRules { .. } | Self::OwnerApprovedHttp => {
                Err(IntegrationError::Denied)
            }
        }
    }
}
