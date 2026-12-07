//! Company HTTP resources and registered HTTP operations. Credentials never enter actions.
use super::{authorization::WorkflowActor, publication::ToolSnapshot};
use crate::application::agent::ActionRecovery;
use crate::{
    app_error::{AppError, AppResult},
    domain::workflow::{CompanyId, TypeName},
};
use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;
#[path = "http_runtime.rs"]
mod runtime;
pub use runtime::*;

pub const MAX_HTTP_BODY: usize = 32_768;
pub const MAX_HTTP_RESPONSE: usize = 32_768;
pub const MAX_HTTP_HEADERS: usize = 32;
pub const MAX_HTTP_SECRET: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct HttpOrigin(String);
impl HttpOrigin {
    pub fn parse(value: &str) -> AppResult<Self> {
        if value.len() > 2048 {
            return Err(invalid());
        }
        let url = url::Url::parse(value).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "https" | "http")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        Ok(Self(url.origin().ascii_serialization()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for HttpOrigin {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct HttpConnection {
    pub company: CompanyId,
    pub id: Uuid,
    /// The owning unit (Plan07).
    pub unit_id: Uuid,
    pub slug: crate::entities::value_objects::HttpConnectionSlug,
    pub origin: HttpOrigin,
    pub enabled: bool,
    pub credential_source: crate::domain::integrations::authority::CredentialSource,
    pub secret_set: bool,
    pub revision: i64,
    pub access_level: crate::entities::access_level::AccessLevel,
}

pub struct HttpConnectionWrite {
    pub slug: crate::entities::value_objects::HttpConnectionSlug,
    pub origin: HttpOrigin,
    pub bearer: bool,
}

/// Policies are installed by authorized company administrators, never discovered remotely.
#[derive(Clone)]
pub struct HttpOperation {
    pub tool: ToolSnapshot,
    pub approval_required: bool,
}
impl HttpOperation {
    pub fn validate(&self, company: CompanyId) -> AppResult<()> {
        use super::compiler::{Schema, SourceSpan};
        if self.tool.company_id != company
            || self.tool.workflow.is_some()
            || self.tool.contract.connection.is_some()
            || self.tool.policy.recovery != ActionRecovery::Reconcile
            || self.tool.policy.policy_revision == 0
            || serde_json::to_vec(&self.tool).map_err(|_| invalid())?.len() > 65_536
        {
            return Err(invalid());
        }
        // A built-in's name would make its snapshot classify as the built-in (p08 D2.1).
        if super::provisioning::is_reserved_tool_name(self.tool.contract.name.as_str()) {
            return Err(AppError::BadRequest(
                "Built-in tool names (message.*, list_company_agents, create_agent) are reserved"
                    .into(),
            ));
        }
        let span = SourceSpan {
            start: 0,
            end: 0,
            line: 1,
            column: 1,
        };
        for schema in [
            &self.tool.contract.input_schema,
            &self.tool.contract.output_schema,
        ] {
            Schema::compile(schema.clone(), "/http-operation", span).map_err(|_| invalid())?;
        }
        Ok(())
    }
}

#[async_trait]
pub trait HttpConnections: Send + Sync {
    async fn list_http(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
    ) -> AppResult<Vec<HttpConnection>>;
    async fn set_http_level(
        &self,
        command: crate::application::workflow::connection_level::ConnectionLevelCommand,
    ) -> AppResult<HttpConnection>;
    /// `unit` absent: the creator's default unit (Plan07); the creator must manage it.
    async fn create_http(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        unit: Option<crate::entities::department::DepartmentId>,
        write: HttpConnectionWrite,
    ) -> AppResult<HttpConnection>;
    /// Move a connection to another unit; the actor must manage both (Plan07 01B.4).
    async fn move_http(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        target: crate::entities::department::DepartmentId,
    ) -> AppResult<crate::application::ports::unit_resources::MovedResource>;
    async fn set_http_enabled(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        enabled: bool,
    ) -> AppResult<HttpConnection>;
    async fn rename_http_slug(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        slug: crate::entities::value_objects::HttpConnectionSlug,
    ) -> AppResult<HttpConnection>;
    async fn replace_http_secret(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        secret: Option<SecretString>,
    ) -> AppResult<HttpConnection>;
    async fn register_http_operation(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        operation: HttpOperation,
    ) -> AppResult<HttpConnection>;
    async fn revoke_http_operation(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        name: TypeName,
    ) -> AppResult<HttpConnection>;
}

/// Converts a validated OpenAPI/GraphQL `GeneratedConnectionOperation` into its synchronized
/// `HttpOperation` snapshot so agents, workflows, and approvals share one policy contract.
///
/// `policy_revision` is deterministically derived from the canonical wire template (`method`,
/// `path_template`, `protocol`, `input_schema`, `output_schema`, `read_only`) so mutating the
/// outbound HTTP method, path, or protocol invalidates any pending or prior approval even when
/// `input_schema` and `effect` stay unchanged.
pub fn generated_operation_to_http_operation(
    company: CompanyId,
    op: &crate::application::integrations::spec_import::GeneratedConnectionOperation,
) -> AppResult<HttpOperation> {
    use crate::application::agent::{ActionEffect, ApprovedActionPolicy};
    use crate::application::workflow::registry::ToolContract;
    use sha2::{Digest, Sha256};
    op.validate()?;
    let name = TypeName::parse(op.operation_slug.as_str()).map_err(|_| invalid())?;
    let wire_payload = serde_json::json!({
        "method": op.method.as_str(),
        "path_template": op.path_template,
        "protocol": op.protocol,
        "input_schema": op.input_schema,
        "output_schema": op.output_schema,
        "read_only": op.read_only,
    });
    let canonical_bytes = serde_json::to_vec(&wire_payload).map_err(|_| invalid())?;
    let digest = Sha256::digest(&canonical_bytes);
    let policy_revision = u64::from_be_bytes(digest[..8].try_into().expect("8-byte prefix")) | 1;
    let operation = HttpOperation {
        tool: ToolSnapshot {
            workflow: None,
            company_id: company,
            contract: ToolContract {
                name,
                connection: None,
                input_schema: op.input_schema.clone(),
                output_schema: op.output_schema.clone(),
            },
            policy: ApprovedActionPolicy {
                capability: TypeName::parse("http.request").map_err(|_| invalid())?,
                policy_revision,
                effect: if op.read_only {
                    ActionEffect::Read
                } else {
                    ActionEffect::Write
                },
                recovery: ActionRecovery::Reconcile,
            },
        },
        approval_required: op.requires_approval,
    };
    operation.validate(company)?;
    Ok(operation)
}

/// Persistence port for compiled OpenAPI 3.x / GraphQL operations attached to company HTTP
/// connections (`http_connection_operations`, kept transactionally synchronized with
/// `workflow_http_operations`).
#[async_trait]
pub trait HttpConnectionOperations: Send + Sync {
    async fn list_spec_operations(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        connection_id: Uuid,
    ) -> AppResult<Vec<crate::application::integrations::spec_import::GeneratedConnectionOperation>>;

    async fn import_spec_operations(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        connection_id: Uuid,
        revision: i64,
        operations: &[crate::application::integrations::spec_import::GeneratedConnectionOperation],
    ) -> AppResult<HttpConnection>;

    async fn revoke_spec_operation(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        connection_id: Uuid,
        revision: i64,
        operation_slug: TypeName,
    ) -> AppResult<HttpConnection>;
}

pub fn validate_secret(secret: &SecretString) -> AppResult<()> {
    let value = secret.expose_secret();
    if value.is_empty()
        || value.len() > MAX_HTTP_SECRET
        || !value.bytes().all(|b| (33..=126).contains(&b))
    {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}
impl HttpMethod {
    pub fn as_str(&self) -> &'static str {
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
}
#[derive(Debug, Clone)]
pub struct HttpPath(String);
impl HttpPath {
    pub fn parse(path: &str) -> AppResult<Self> {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.len() > 2048
            || path.contains(['\\', '#'])
            || path.contains("://")
            || path.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(AppError::BadRequest("Invalid HTTP path".into()));
        }
        Ok(Self(path.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for HttpPath {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let path = String::deserialize(decoder)?;
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.len() > 2048
            || path.contains(['\\', '#'])
            || path.contains("://")
            || path.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(serde::de::Error::custom("Invalid HTTP path"));
        }
        Ok(Self(path))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub path: HttpPath,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: Option<Value>,
}
impl HttpRequest {
    pub fn parse(arguments: &Value) -> AppResult<Self> {
        if serde_json::to_vec(arguments).map_err(|_| invalid())?.len() > 65_536 {
            return Err(invalid());
        }
        let request: Self = serde_json::from_value(arguments.clone()).map_err(|_| invalid())?;
        request.validate()?;
        Ok(request)
    }
    fn validate(&self) -> AppResult<()> {
        if self.headers.len() > MAX_HTTP_HEADERS {
            return Err(invalid());
        }
        let mut bytes = 0;
        for (name, value) in &self.headers {
            bytes += name.len() + value.len();
            if !safe_request_header(name)
                || value.len() > 2048
                || value.bytes().any(|b| !(32..=126).contains(&b))
            {
                return Err(invalid());
            }
        }
        if bytes > 8192
            || self
                .body
                .as_ref()
                .map(serde_json::to_vec)
                .transpose()
                .map_err(|_| invalid())?
                .is_some_and(|v| v.len() > MAX_HTTP_BODY)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Deliberately small allowlist: extension headers cannot smuggle credentials or routing.
pub fn safe_request_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "accept" | "accept-language" | "content-type" | "if-match" | "if-none-match"
    )
}
pub fn invalid() -> AppError {
    AppError::BadRequest("Invalid HTTP action configuration or input".into())
}

impl HttpConnection {
    pub fn uses_owned_bearer(&self) -> bool {
        matches!(
            self.credential_source,
            crate::domain::integrations::authority::CredentialSource::ConnectionBearer
        )
    }
}

/// Explicit source split: integrations return only nonsecret authority metadata.
pub enum PreparedAuthentication {
    ConnectionOwned(Option<SecretString>),
    Integration(Box<crate::domain::integrations::authority::AuthorizationSnapshot>),
}
impl PreparedAuthentication {
    pub fn into_owned(self) -> AppResult<Option<SecretString>> {
        match self {
            Self::ConnectionOwned(secret) => Ok(secret),
            Self::Integration(_) => Err(AppError::ServiceUnavailable(
                "Integration execution is not available yet".into(),
            )),
        }
    }
}
