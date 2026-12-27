use async_trait::async_trait;
use chrono::Duration;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel,
        company::{Company, SandboxCompany, SandboxKind},
        transport::PrincipalId,
    },
};

pub const GLOBAL_SANDBOX_LIMIT: i64 = 100;

/// Internal admission shared by an interactive clone and snapshot instantiation.
pub struct CreateSandbox {
    pub source: CompanyId,
    pub creator: Uuid,
    pub kind: SandboxKind,
    pub label: String,
    pub ttl: Duration,
    pub ceiling: AccessLevel,
}

impl CreateSandbox {
    pub fn validate(&self) -> AppResult<()> {
        if self.ttl.num_milliseconds() <= 0 || self.ttl > self.kind.max_ttl() {
            return Err(AppError::BadRequest(
                "Sandbox TTL is outside its permitted window.".into(),
            ));
        }
        if self.label.trim().is_empty() || self.label.len() > 255 {
            return Err(AppError::BadRequest(
                "Sandbox label must be 1–255 bytes.".into(),
            ));
        }
        Ok(())
    }
}

#[async_trait]
pub trait SandboxPersistence: Send + Sync {
    /// Reserve a lifecycle and create its root as a single transaction.
    async fn create_sandbox(&self, command: &CreateSandbox)
    -> AppResult<(Company, SandboxCompany)>;

    /// Map a current source person into a creating sandbox.
    async fn create_standin(
        &self,
        sandbox: CompanyId,
        source_principal: PrincipalId,
    ) -> AppResult<PrincipalId>;

    /// List interactive children that the caller may enter, scoped to their production source.
    async fn list_sandboxes(
        &self,
        source: CompanyId,
        caller: Uuid,
    ) -> AppResult<Vec<SandboxCompany>>;
}
