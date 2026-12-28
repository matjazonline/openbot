//! Materialize the exact live meeting publication for a workflow action.
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::meetings::{
        ports::MeetingObjectStorage,
        transcript::{TranscriptSummary, excerpt},
        transcription::{ExportEntry, verify_private},
    },
    domain::workflow::{FailureClass, FailureCode, RetrySafety, StepFailure},
};

use super::{
    lease::{ClaimedWorkflow, WorkflowFailure, WorkflowHandlerOutcome},
    polling::WorkflowStepKind,
    worker::WorkflowHandler,
};

pub const KIND: &str = "context.meeting";

pub struct MeetingContext {
    pub session: Uuid,
    pub message: Uuid,
    pub title: String,
    pub summary: TranscriptSummary,
    pub transcript: ExportEntry,
    pub attachment_sha256: String,
}

#[async_trait]
pub trait MeetingContextStore: Send + Sync {
    async fn prepare_meeting_context(&self, claim: &ClaimedWorkflow) -> AppResult<MeetingContext>;
    async fn confirm_meeting_context(
        &self,
        claim: &ClaimedWorkflow,
        session: Uuid,
    ) -> AppResult<()>;
}

pub struct MeetingContextRuntime<P> {
    pub store: P,
    pub storage: Option<Arc<dyn MeetingObjectStorage>>,
}

impl<P: MeetingContextStore> MeetingContextRuntime<P> {
    async fn resolve(&self, claim: &ClaimedWorkflow) -> AppResult<serde_json::Value> {
        let storage = self
            .storage
            .as_ref()
            .ok_or_else(|| AppError::ServiceUnavailable("Meeting storage unavailable.".into()))?;
        let work = self.store.prepare_meeting_context(claim).await?;
        let raw = verify_private(storage.as_ref(), &work.transcript)
            .await
            .map_err(|_| {
                AppError::ServiceUnavailable("Meeting transcript could not be verified.".into())
            })?;
        self.store
            .confirm_meeting_context(claim, work.session)
            .await?;
        let (excerpt, truncated) =
            excerpt(&raw).map_err(|_| AppError::BadRequest("Invalid meeting artifact.".into()))?;
        Ok(json!({
            "meeting_session_id":work.session,
            "source":work.summary.source,
            "title":work.title,
            "platform":work.summary.platform,
            "duration_seconds":work.summary.duration_seconds,
            "speakers":work.summary.speakers.iter().map(TranscriptSummary::speaker_name).collect::<Vec<_>>(),
            "transcript_attachment_ref":{"message_id":work.message,"sha256":work.attachment_sha256},
            "transcript_excerpt":excerpt,
            "transcript_truncated":truncated,
        }))
    }
}

#[async_trait]
impl<P: MeetingContextStore> WorkflowHandler for MeetingContextRuntime<P> {
    fn supports(&self, kind: &WorkflowStepKind) -> bool {
        kind.0 == KIND
    }
    async fn execute(
        &self,
        _: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        WorkflowHandlerOutcome::Completed(self.resolve(claim).await.map_err(|error| {
            let (class, code) = match error {
                AppError::NotFound(_) | AppError::BadRequest(_) | AppError::Forbidden(_) => {
                    (FailureClass::Terminal, "meeting.context_refused")
                }
                _ => (FailureClass::Retryable, "meeting.context_unavailable"),
            };
            WorkflowFailure {
                failure: StepFailure::new(
                    class,
                    FailureCode::parse(code).expect("static code"),
                    None,
                )
                .expect("bounded code"),
                safety: RetrySafety::SafeToRetry,
            }
        }))
    }
}
