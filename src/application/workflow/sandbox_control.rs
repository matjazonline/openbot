//! Trusted sandbox-only business controls. The actor is authenticated outside the command body.

use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::use_cases::thread::{
        CanonicalMessageIngress, InboundIngestResult, IngressOrigin, ThreadUseCases,
    },
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel,
        address::AddressTarget,
        room_addressing::MentionSpan,
        transport::{PrincipalId, QualifiedIdentity},
    },
    transport::{CanonicalContent, ReplyDelivery},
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

pub async fn inject(
    store: &dyn SandboxInjectionStore,
    threads: &ThreadUseCases,
    controller: SandboxController<'_>,
    command: SandboxInject,
) -> AppResult<InboundIngestResult> {
    let _ = CanonicalContent::parse(
        command.subject.as_deref().unwrap_or_default(),
        &command.body,
    )?;
    if command.mentions.len() > 64 {
        return Err(AppError::BadRequest("Too many sandbox mentions".into()));
    }
    let (proof, address) = store.reserve_injection(controller, &command).await?;
    let ingress = CanonicalMessageIngress {
        company_id: command.company.as_uuid(),
        target: command.target,
        target_thread_id: command.target_thread_id,
        reply_to_message_id: command.reply_to,
        author: address,
        subject: command.subject,
        text_body: command.body,
        attachments: Vec::new(),
        reply_delivery: ReplyDelivery::InAppOnly,
        disposition: if command.reply_to.is_some() {
            crate::transport::MessageDisposition::FileOnly
        } else {
            crate::transport::MessageDisposition::Answer
        },
        origin: IngressOrigin::Sandbox(proof),
        idempotency: Some(proof.receipt()),
        correlation_id: Some(proof.receipt().into()),
        mentions: command.mentions,
    };
    threads.ingest_canonical(ingress).await
}
