//! Protocol-neutral MCP boundary. Sessions are owned by one logical run, never shared by agents.
use crate::{
    app_error::AppResult,
    entities::mcp::{McpDiscoveredTool, McpEndpoint, McpToolName},
};
use async_trait::async_trait;
use secrecy::SecretString;
use serde_json::Value;
#[path = "mcp_preparation.rs"]
mod preparation;
pub use preparation::*;

pub(crate) mod observation;

#[async_trait]
pub trait McpClient: Send + Sync {
    /// Stop admission, cancel active sessions, and join every supervised transport worker.
    async fn shutdown(&self) -> AppResult<()>;
    /// Local validation only. This does not prove DNS, credentials or server availability.
    fn validate_endpoint(&self, endpoint: &McpEndpoint) -> AppResult<()>;
    async fn connect(
        &self,
        endpoint: &McpEndpoint,
        token: Option<SecretString>,
    ) -> AppResult<Box<dyn McpSession>>;
    /// Cooperatively cancel actual preparation and await its cleanup before returning failure.
    /// Authority is required at every authenticated request boundary after waits.
    async fn connect_prepared(
        &self,
        endpoint: &McpEndpoint,
        token: SecretString,
        work: McpPreparation,
    ) -> McpPreparationResult<Box<dyn McpSession>>;
    #[doc(hidden)]
    async fn check_meta_financial_audience(
        &self,
        _endpoint: &McpEndpoint,
        _token: &SecretString,
        _expected: &crate::application::workflow::meta_financial::NativeAuthority,
        _request: &crate::application::workflow::meta_financial::CheckAudience,
        _authority: &dyn McpRequestAuthority,
    ) -> AppResult<()> {
        Err(crate::application::workflow::meta_financial::denied())
    }
    #[doc(hidden)]
    async fn claim_meta_financial_enrollment(
        &self,
        _endpoint: &McpEndpoint,
        _token: &SecretString,
        _request: &crate::application::workflow::meta_financial::ClaimEnrollment<'_>,
        _authority: &dyn McpRequestAuthority,
    ) -> AppResult<()> {
        Err(crate::application::workflow::meta_financial::denied())
    }
}

/// The `tools/call` `params._meta` field that carries a write's provider idempotency key.
/// Servers may ignore it; openbot never resends an uncertain call either way.
pub const MCP_IDEMPOTENCY_META_KEY: &str = "openbot/idempotency-key";

#[async_trait]
pub trait McpSession: Send + Sync {
    async fn discover(&self) -> AppResult<Vec<McpDiscoveredTool>>;
    /// A call that carries no idempotency key: reads, and adapter-registered integrations.
    async fn call(&self, name: &McpToolName, arguments: Value) -> AppResult<McpCallResult> {
        self.call_keyed(name, arguments, None).await
    }
    /// An error after dispatch is an indeterminate effect. The owner must never retry blindly.
    /// A present `idempotency_key` travels as `_meta[MCP_IDEMPOTENCY_META_KEY]`.
    async fn call_keyed(
        &self,
        name: &McpToolName,
        arguments: Value,
        idempotency_key: Option<&str>,
    ) -> AppResult<McpCallResult>;
    #[doc(hidden)]
    async fn call_with_financial_audience(
        &self,
        _name: &McpToolName,
        _arguments: Value,
        _idempotency_key: Option<&str>,
        _audience: &crate::application::workflow::meta_financial::OutboundAudience,
    ) -> AppResult<McpCallResult> {
        Err(crate::application::workflow::meta_financial::denied())
    }
    #[doc(hidden)]
    async fn call_managed_publication(
        &self,
        _name: &McpToolName,
        _arguments: Value,
        _idempotency_key: &str,
        _audience: Option<&crate::application::workflow::meta_financial::OutboundAudience>,
        _attempt: &crate::application::workflow::meta_publication::ManagedAttempt,
    ) -> AppResult<McpCallResult> {
        Err(crate::application::workflow::meta_financial::denied())
    }
    /// Always await shutdown, including after discovery or invocation errors.
    async fn close(self: Box<Self>) -> AppResult<()>;
}

/// A tools/call result parsed once at the adapter boundary: protocol metadata dropped,
/// active credentials redacted, an absent `isError` read as false. Content blocks are inert
/// data; resource links inside them are never fetched.
#[derive(Debug, Clone, PartialEq)]
pub struct McpCallResult {
    pub content: Vec<Value>,
    pub structured_content: Option<Value>,
    pub is_error: bool,
}
impl McpCallResult {
    /// `{content, structuredContent?, isError}`. An error result is not the declared output,
    /// so its structured content is not part of the envelope.
    pub fn envelope(&self) -> Value {
        let mut envelope = serde_json::json!({"content": self.content, "isError": self.is_error});
        if let (false, Some(structured)) = (self.is_error, &self.structured_content) {
            envelope["structuredContent"] = structured.clone();
        }
        envelope
    }
}
