use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio_util::sync::CancellationToken;

use crate::{
    app_error::{AppError, AppResult},
    application::transport::lease::{ExecutionLease, WorkerId},
    domain::workflow::CompanyId,
    entities::{
        meeting::{
            MeetingJobId, MeetingProviderAccountId, MeetingReceiptId, MeetingRequestId,
            MeetingSessionStatus, ScopedMeeting,
        },
        value_objects::CompanySlug,
    },
};

use super::ports::{
    MeetingEffect, MeetingEgressPolicy, MeetingProviderDirectory, ProviderAccount, ProviderError,
    ProviderObservation, ProviderResult, ProviderSessionHandle, WebhookAccount,
};

pub struct Receipt {
    pub company: CompanyId,
    pub account: MeetingProviderAccountId,
    pub event_id: String,
    pub payload_sha256: [u8; 32],
    pub observation: ProviderObservation,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ReceiptAcceptance {
    Inserted,
    Replay,
    ConflictingDigest,
    UnknownAccount,
}

#[derive(Debug)]
pub struct ClaimedReceipt {
    pub lease: ExecutionLease<MeetingReceiptId>,
    pub company: CompanyId,
    pub account: MeetingProviderAccountId,
    pub observation: ProviderObservation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderJobKind {
    Poll,
    Leave,
    Purge,
}

impl ProviderJobKind {
    pub fn from_code(value: &str) -> Option<Self> {
        match value {
            "poll_provider" => Some(Self::Poll),
            "leave_provider" => Some(Self::Leave),
            "purge_provider" => Some(Self::Purge),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ClaimedProviderJob {
    pub lease: ExecutionLease<MeetingJobId>,
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub kind: ProviderJobKind,
}

pub struct ProviderWork {
    pub account: ProviderAccount,
    pub request: MeetingRequestId,
    pub handle: Option<ProviderSessionHandle>,
    pub closing: bool,
    pub expected: ProviderState,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ProviderState {
    pub status: MeetingSessionStatus,
    pub event_at: Option<DateTime<Utc>>,
    pub capture_ended_at: Option<DateTime<Utc>>,
    pub fenced: bool,
}

#[derive(Debug)]
pub enum ProviderWorkResult {
    Observation(ProviderObservation),
    MissingHandle,
    Settled,
    Failed(ProviderError),
    PolicyRefused,
    PolicyUnavailable,
    Superseded,
}

pub struct ProviderJobReport {
    pub expected: Option<ProviderState>,
    pub result: ProviderWorkResult,
    pub may_retrieve: WorkflowPolicyVerdict,
}

#[async_trait]
pub trait MeetingWebhookStore: Send + Sync {
    async fn webhook_account(&self, slug: &CompanySlug) -> AppResult<Option<WebhookAccount>>;
    async fn record_receipt(&self, receipt: Receipt) -> AppResult<ReceiptAcceptance>;
    async fn claim_receipt(&self, owner: WorkerId) -> AppResult<Option<ClaimedReceipt>>;
    async fn apply_receipt(
        &self,
        receipt: &ClaimedReceipt,
        may_retrieve: WorkflowPolicyVerdict,
    ) -> AppResult<()>;
    async fn defer_failed_receipt(&self, receipt: &ClaimedReceipt) -> AppResult<()>;
    async fn claim_provider_job(&self, owner: WorkerId) -> AppResult<Option<ClaimedProviderJob>>;
    async fn provider_work(&self, claim: &ClaimedProviderJob) -> AppResult<Option<ProviderWork>>;
    async fn provider_job_live(&self, claim: &ClaimedProviderJob) -> AppResult<bool>;
    async fn finish_provider_job(
        &self,
        claim: &ClaimedProviderJob,
        report: ProviderJobReport,
    ) -> AppResult<()>;
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum WorkflowPolicyVerdict {
    Allow,
    Deny,
    Unavailable,
}

pub struct MeetingWebhookWorker {
    store: Arc<dyn MeetingWebhookStore>,
    providers: Arc<dyn MeetingProviderDirectory>,
    policy: Arc<dyn MeetingEgressPolicy>,
    owner: WorkerId,
}

impl MeetingWebhookWorker {
    pub fn new(
        store: Arc<dyn MeetingWebhookStore>,
        providers: Arc<dyn MeetingProviderDirectory>,
        policy: Arc<dyn MeetingEgressPolicy>,
    ) -> Self {
        Self {
            store,
            providers,
            policy,
            owner: WorkerId::random(),
        }
    }

    pub async fn run(self: Arc<Self>, stop: CancellationToken) {
        loop {
            let result = tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                result = self.step() => result,
            };
            let delay = match result {
                Ok(true) => Duration::from_millis(10),
                Ok(false) => Duration::from_secs(2),
                Err(_) => {
                    tracing::warn!("meeting lifecycle could not advance its durable work");
                    Duration::from_secs(2)
                }
            };
            tokio::select! {
                _ = stop.cancelled() => return,
                _ = tokio::time::sleep(delay) => {}
            }
        }
    }

    pub async fn step(&self) -> AppResult<bool> {
        let receipt = self.process_next_receipt().await;
        // A poison receipt must never skip the provider work on this iteration.
        let provider = self.process_next_provider_job().await;
        Ok(receipt? | provider?)
    }

    async fn process_next_receipt(&self) -> AppResult<bool> {
        let Some(receipt) = self.store.claim_receipt(self.owner).await? else {
            return Ok(false);
        };
        use super::ports::ProviderEventKind::Ready;
        let verdict = if receipt.observation.kind == Ready {
            self.retrieval_policy(receipt.company).await
        } else {
            WorkflowPolicyVerdict::Allow
        };
        if let Err(error) = self.store.apply_receipt(&receipt, verdict).await {
            self.store.defer_failed_receipt(&receipt).await?;
            return Err(error);
        }
        Ok(true)
    }

    async fn process_next_provider_job(&self) -> AppResult<bool> {
        let Some(job) = self.store.claim_provider_job(self.owner).await? else {
            return Ok(false);
        };
        self.process_job(&job).await?;
        Ok(true)
    }

    async fn retrieval_policy(&self, company: CompanyId) -> WorkflowPolicyVerdict {
        match tokio::time::timeout(
            Duration::from_secs(2),
            self.policy.allows(company, MeetingEffect::Retrieve),
        )
        .await
        {
            Ok(Ok(true)) => WorkflowPolicyVerdict::Allow,
            Ok(Ok(false)) => WorkflowPolicyVerdict::Deny,
            _ => WorkflowPolicyVerdict::Unavailable,
        }
    }

    pub(crate) async fn process_job(&self, job: &ClaimedProviderJob) -> AppResult<()> {
        // Keep ownership checks concurrent with credential reads, policy waits and I/O.
        // The losing branch drops the operation itself before relinquishing control.
        tokio::select! {
            biased;
            loss = self.wait_for_lease_loss(job) => {
                loss?;
                self.finish_superseded(job).await
            }
            result = self.perform_job(job) => result,
        }
    }

    async fn wait_for_lease_loss(&self, job: &ClaimedProviderJob) -> AppResult<()> {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !self.provider_job_live(job).await? {
                return Ok(());
            }
        }
    }

    async fn provider_job_live(&self, job: &ClaimedProviderJob) -> AppResult<bool> {
        tokio::time::timeout(Duration::from_secs(2), self.store.provider_job_live(job))
            .await
            .map_err(|_| {
                AppError::ServiceUnavailable("Meeting ownership could not be verified".into())
            })?
    }

    async fn finish_superseded(&self, job: &ClaimedProviderJob) -> AppResult<()> {
        self.store
            .finish_provider_job(
                job,
                ProviderJobReport {
                    expected: None,
                    result: ProviderWorkResult::Superseded,
                    may_retrieve: WorkflowPolicyVerdict::Unavailable,
                },
            )
            .await
    }

    async fn perform_job(&self, job: &ClaimedProviderJob) -> AppResult<()> {
        let Some(work) = self.store.provider_work(job).await? else {
            return Ok(());
        };
        let may_poll = if job.kind == ProviderJobKind::Poll && !work.closing {
            self.retrieval_policy(job.meeting.company).await
        } else {
            WorkflowPolicyVerdict::Allow
        };
        if !self.provider_job_live(job).await? {
            return self.finish_superseded(job).await;
        }
        let result = match may_poll {
            WorkflowPolicyVerdict::Deny => ProviderWorkResult::PolicyRefused,
            WorkflowPolicyVerdict::Unavailable => ProviderWorkResult::PolicyUnavailable,
            WorkflowPolicyVerdict::Allow => self.call_provider(job.kind, &work).await,
        };
        let may_retrieve = if matches!(result, ProviderWorkResult::Observation(_))
            && job.kind == ProviderJobKind::Poll
        {
            self.retrieval_policy(job.meeting.company).await
        } else {
            may_poll
        };
        self.store
            .finish_provider_job(
                job,
                ProviderJobReport {
                    expected: Some(work.expected),
                    result,
                    may_retrieve,
                },
            )
            .await
    }

    async fn call_provider(
        &self,
        kind: ProviderJobKind,
        work: &ProviderWork,
    ) -> ProviderWorkResult {
        let effect =
            tokio::time::timeout(Duration::from_secs(35), self.provider_effect(kind, work)).await;
        match effect {
            Ok(Ok(result)) => result,
            Ok(Err(err)) => ProviderWorkResult::Failed(err),
            Err(_) => ProviderWorkResult::Failed(ProviderError::Retryable {
                after_seconds: None,
            }),
        }
    }

    async fn provider_effect(
        &self,
        kind: ProviderJobKind,
        work: &ProviderWork,
    ) -> ProviderResult<ProviderWorkResult> {
        let provider = self
            .providers
            .provider(work.account.kind)
            .ok_or(ProviderError::Refused)?;
        match (kind, work.handle) {
            (ProviderJobKind::Poll, Some(handle)) => Ok(ProviderWorkResult::Observation(
                provider.status(&work.account, handle).await?,
            )),
            (_, None) => Ok(provider
                .lookup_request(&work.account, work.request)
                .await?
                .map_or(
                    ProviderWorkResult::MissingHandle,
                    ProviderWorkResult::Observation,
                )),
            (ProviderJobKind::Leave, Some(handle)) => {
                provider.leave_meeting(&work.account, handle).await?;
                Ok(ProviderWorkResult::Settled)
            }
            (ProviderJobKind::Purge, Some(handle)) => {
                provider
                    .delete_provider_media(&work.account, handle)
                    .await?;
                Ok(ProviderWorkResult::Settled)
            }
        }
    }
}

#[derive(Default)]
pub struct LiveMeetingEgressPolicy;

#[async_trait]
impl MeetingEgressPolicy for LiveMeetingEgressPolicy {
    async fn allows(&self, _company: CompanyId, _effect: MeetingEffect) -> AppResult<bool> {
        // Supported deployment mode until the repository has an authoritative company mode.
        Ok(true)
    }
}
