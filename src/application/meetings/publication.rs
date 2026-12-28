//! Quiet publication and the durable meeting-to-workflow handoff.
use std::sync::Arc;

use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        ports::thread::qualified_email_identity,
        transport::{
            MessageDisposition, ReplyDelivery,
            lease::{ExecutionLease, WorkerId},
        },
        use_cases::thread::{CanonicalMessageIngress, IngressOrigin, ThreadUseCases},
    },
    domain::workflow::{BindingRevision, RunId, WorkflowBindingId},
    entities::{
        address::AddressTarget,
        meeting::{MeetingJobId, ScopedMeeting},
        message::AttachmentMetadata,
    },
};

use super::ports::{MeetingEffect, MeetingEgressPolicy};

pub const PLACEHOLDER: &str = "Meeting transcript";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicationClaim {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub lease: ExecutionLease<MeetingJobId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationPolicy {
    Allowed,
    Denied,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanonicalPublication {
    pub claim: PublicationClaim,
    pub manifest: Uuid,
    pub actor: Uuid,
    pub channel: Uuid,
    pub thread: Option<Uuid>,
    pub policy: PublicationPolicy,
}

pub struct PublicationWork {
    pub canonical: CanonicalPublication,
    pub author_email: String,
    pub attachment: AttachmentMetadata,
    pub message_exists: bool,
}

#[derive(Debug, Clone)]
pub struct BindingSelection {
    pub claim: PublicationClaim,
    pub binding: WorkflowBindingId,
    pub revision: BindingRevision,
    pub run_as: Uuid,
    pub channel: Uuid,
    pub thread: Uuid,
    pub manifest: Uuid,
    pub message: Uuid,
}

pub enum BindingOutcome {
    Admitted(RunId),
    Refused(&'static str),
    Retry(&'static str),
}

#[async_trait]
pub trait MeetingPublicationStore: Send + Sync {
    async fn claim_publication(&self, worker: WorkerId) -> AppResult<Option<PublicationClaim>>;
    async fn prepare_publication(
        &self,
        claim: PublicationClaim,
        policy: PublicationPolicy,
    ) -> AppResult<PublicationWork>;
    async fn pending_bindings(&self, claim: PublicationClaim) -> AppResult<Vec<BindingSelection>>;
    async fn settle_binding(
        &self,
        selection: &BindingSelection,
        outcome: BindingOutcome,
    ) -> AppResult<()>;
    async fn finish_publication(
        &self,
        claim: PublicationClaim,
        failed: Option<&'static str>,
    ) -> AppResult<()>;
}

#[async_trait]
pub trait MeetingWorkflowAdmission: Send + Sync {
    async fn admit_meeting_selection(
        &self,
        selection: &BindingSelection,
        policy: &dyn MeetingEgressPolicy,
    ) -> AppResult<BindingOutcome>;
}

pub struct MeetingPublicationWorker {
    pub store: Arc<dyn MeetingPublicationStore>,
    pub threads: Arc<ThreadUseCases>,
    pub workflows: Arc<dyn MeetingWorkflowAdmission>,
    pub policy: Arc<dyn MeetingEgressPolicy>,
    pub owner: WorkerId,
}

impl MeetingPublicationWorker {
    pub async fn run(&self, stop: tokio_util::sync::CancellationToken) {
        super::run_worker(&stop, || self.step()).await;
    }

    pub async fn step(&self) -> AppResult<bool> {
        let Some(claim) = self.store.claim_publication(self.owner).await? else {
            return Ok(false);
        };
        let failure = match self.publish(claim).await {
            Ok(()) => None,
            Err(AppError::NotFound(_) | AppError::Forbidden(_)) => Some("publication_refused"),
            Err(AppError::Conflict(_)) => Some("publication_conflict"),
            Err(_) => Some("publication_retry"),
        };
        self.store.finish_publication(claim, failure).await?;
        Ok(true)
    }

    async fn publish(&self, claim: PublicationClaim) -> AppResult<()> {
        let policy = match self
            .policy
            .allows(claim.meeting.company, MeetingEffect::PublishWorkflow)
            .await
        {
            Ok(true) => PublicationPolicy::Allowed,
            Ok(false) => PublicationPolicy::Denied,
            Err(_) => PublicationPolicy::Unavailable,
        };
        let work = self.store.prepare_publication(claim, policy).await?;
        if !work.message_exists {
            let nonce = work.canonical.manifest;
            let mut ingress = CanonicalMessageIngress::new(
                claim.meeting.company.as_uuid(),
                AddressTarget::Desk(work.canonical.channel),
                qualified_email_identity(work.author_email)?,
                PLACEHOLDER,
                IngressOrigin::Meeting(work.canonical),
            )
            .with_subject(PLACEHOLDER.to_owned())
            .with_idempotency(nonce)
            .with_disposition(MessageDisposition::FileOnly)
            .with_reply_delivery(ReplyDelivery::InAppOnly)
            .with_attachments(vec![work.attachment]);
            if let Some(thread) = work.canonical.thread {
                ingress = ingress.with_target_thread(thread);
            }
            let committed = self.threads.ingest_canonical(ingress).await?;
            if committed.inbound_message.is_none() {
                return Err(AppError::NotFound("Meeting publication refused.".into()));
            }
        }
        for selection in self.store.pending_bindings(claim).await? {
            let result = self
                .workflows
                .admit_meeting_selection(&selection, self.policy.as_ref())
                .await?;
            self.store.settle_binding(&selection, result).await?;
        }
        Ok(())
    }
}
