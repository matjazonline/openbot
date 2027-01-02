//! Trusted sandbox-only business controls. The actor is authenticated outside the command body.

use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel,
        address::AddressTarget,
        room_addressing::MentionSpan,
        transport::{PrincipalId, QualifiedIdentity},
    },
};

use super::{IdempotencyKey, WorkflowActor};

/// Sealed runtime authority. Its issue path belongs to the eval coordinator.
#[derive(Debug)]
pub struct EvalAttemptControl {
    attempt: CompanyId,
    eval_run: Uuid,
}

impl EvalAttemptControl {
    pub fn attempt(&self) -> CompanyId {
        self.attempt
    }

    pub fn eval_run(&self) -> Uuid {
        self.eval_run
    }

    #[cfg(test)]
    pub(crate) fn for_fixture(attempt: CompanyId, eval_run: Uuid) -> Self {
        Self { attempt, eval_run }
    }
}

pub enum SandboxController<'a> {
    Operator(WorkflowActor),
    Attempt(&'a EvalAttemptControl),
}

#[derive(Debug, Clone)]
pub struct SandboxInject {
    pub company: CompanyId,
    pub target: AddressTarget,
    pub author: PrincipalId,
    pub target_thread_id: Option<Uuid>,
    pub reply_to: Option<crate::entities::message::CanonicalMessageId>,
    pub subject: Option<String>,
    pub body: String,
    pub content_level: AccessLevel,
    pub mentions: Vec<MentionSpan>,
    pub key: IdempotencyKey,
}

/// Scoped ingress evidence derived by the persistence owner for this reserved command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxIngressProof {
    company: CompanyId,
    receipt: Uuid,
    author: PrincipalId,
    level: AccessLevel,
}

impl SandboxIngressProof {
    pub(crate) const fn reserved(
        company: CompanyId,
        receipt: Uuid,
        author: PrincipalId,
        level: AccessLevel,
    ) -> Self {
        Self {
            company,
            receipt,
            author,
            level,
        }
    }

    pub const fn company(self) -> CompanyId {
        self.company
    }
    pub const fn receipt(self) -> Uuid {
        self.receipt
    }
    pub const fn author(self) -> PrincipalId {
        self.author
    }
    pub const fn level(self) -> AccessLevel {
        self.level
    }
}

pub struct SandboxDecision {
    pub company: CompanyId,
    pub decision: super::decisions::DecisionId,
    pub reviewer: PrincipalId,
    pub key: super::decisions::DecisionCommandKey,
    pub revision: i64,
    pub artifact: String,
    pub choice: String,
    pub feedback: String,
    pub data: serde_json::Value,
    pub content_level: AccessLevel,
}

#[async_trait]
pub trait SandboxDecisionStore: Send + Sync {
    async fn submit_sandbox_decision(
        &self,
        controller: SandboxController<'_>,
        command: SandboxDecision,
    ) -> AppResult<super::decisions::DecisionSubmission>;
}

pub struct SandboxScheduleFire {
    pub company: CompanyId,
    pub schedule: Uuid,
    pub key: IdempotencyKey,
}

/// A fixture targets one admitted execution in the controller's physical sandbox.
#[derive(Clone, Copy)]
pub struct SandboxFixtureScope {
    pub company: CompanyId,
    pub run: crate::domain::workflow::RunId,
    pub execution: crate::domain::workflow::ExecutionId,
    pub level: AccessLevel,
}

pub struct SandboxEffectFixture {
    pub scope: SandboxFixtureScope,
    pub kind: super::actions::SandboxEffectKind,
    pub operation: crate::domain::workflow::TypeName,
    pub logical_key: IdempotencyKey,
    pub argument_digest: super::actions::ArgumentDigest,
    pub result: serde_json::Value,
}

#[async_trait]
pub trait SandboxFixtureStore: Send + Sync {
    async fn attach_model_script(
        &self,
        controller: SandboxController<'_>,
        scope: SandboxFixtureScope,
        script: serde_json::Value,
    ) -> AppResult<()>;

    async fn attach_effect_fixture(
        &self,
        controller: SandboxController<'_>,
        fixture: SandboxEffectFixture,
    ) -> AppResult<()>;

    async fn attach_declared_memory_seed(
        &self,
        controller: SandboxController<'_>,
        scope: SandboxFixtureScope,
        key: &IdempotencyKey,
    ) -> AppResult<()>;
}

#[async_trait]
pub trait SandboxScheduleStore: Send + Sync {
    async fn reserve_schedule_fire(
        &self,
        controller: SandboxController<'_>,
        command: &SandboxScheduleFire,
    ) -> AppResult<Uuid>;
}

#[async_trait]
pub trait SandboxInjectionStore: Send + Sync {
    async fn reserve_injection(
        &self,
        controller: SandboxController<'_>,
        command: &SandboxInject,
    ) -> AppResult<(SandboxIngressProof, QualifiedIdentity)>;
}
