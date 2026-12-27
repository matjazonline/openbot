//! Local execution contract for external effects selected by a sandbox run.

use async_trait::async_trait;
use serde_json::Value;

use super::{ActionDispatchRequest, ActionReceipt};
use crate::{
    app_error::AppResult,
    application::workflow::lease::{LeasePolicy, WorkflowFence},
};

#[derive(Clone, Copy)]
pub enum SandboxEffectKind {
    Http,
    Mcp,
    Integration,
    LocalAgent,
    Jev,
    Memory,
}

impl SandboxEffectKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Mcp => "mcp",
            Self::Integration => "integration",
            Self::LocalAgent => "local_agent",
            Self::Jev => "jev",
            Self::Memory => "memory",
        }
    }
}

#[async_trait]
pub(crate) trait SandboxEffectDispatcher: Send + Sync {
    /// None means that the trusted work owner is a production tenant.
    async fn dispatch_sandbox_action(
        &self,
        request: &ActionDispatchRequest,
    ) -> AppResult<Option<ActionReceipt>>;

    async fn dispatch_sandbox_step(
        &self,
        fence: WorkflowFence,
        lease: LeasePolicy,
        kind: SandboxEffectKind,
        operation: &'static str,
        arguments: &Value,
    ) -> AppResult<Option<Value>>;
}
