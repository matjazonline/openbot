//! `context.history` (06-D6 A): the run's thread history frozen at admission, as typed data.
//! Selection is pure: newest first, stopping at the first message that does not fit both
//! `max_tokens` (one serialized byte per token, the Rig reservation rule) and the run's
//! result byte cap, then returned oldest first. `omitted` and `truncated` report every cut.
use super::{
    lease::{ClaimedWorkflow, WorkflowFailure, WorkflowHandlerOutcome},
    polling::WorkflowStepKind,
    worker::WorkflowHandler,
};
use crate::app_error::{AppError, AppResult};
use crate::application::meetings::{
    ports::MAX_TRANSCRIPT_BYTES,
    ports::MeetingObjectStorage,
    transcript::excerpt,
    transcription::{ExportEntry, verify_private},
};
use crate::domain::workflow::{FailureClass, FailureCode, RetrySafety, StepFailure};
use crate::entities::message::{MessageAudience, MessageRole, ThreadEntryKind};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

pub const KIND: &str = "context.history";
/// The registry's item bound: at most this many newest messages are read.
pub const MAX_HISTORY_ITEMS: usize = 256;
/// The registry's text bound, in characters; longer bodies are cut and marked.
pub const MAX_HISTORY_TEXT: usize = 16_384;
const MAX_MEETING_HISTORY_READS: usize = 4;
const MAX_MEETING_HISTORY_BYTES: usize = 2 * MAX_TRANSCRIPT_BYTES;
const MAX_MEETING_HEADER_BYTES: usize = 4096;

pub struct HistoryMessage {
    pub message_id: Uuid,
    pub at: DateTime<Utc>,
    pub role: MessageRole,
    pub audience: MessageAudience,
    pub entry_kind: ThreadEntryKind,
    pub author: String,
    pub subject: String,
    pub body: String,
    pub meeting: Option<HistoryPublication>,
}

pub struct HistoryPublication {
    pub object: ExportEntry,
    pub attachment_sha256: String,
    pub truncated: bool,
}

/// The admission snapshot read for one claimed `context.history` step.
pub struct FrozenHistory {
    pub max_tokens: u64,
    /// Newest first, at most `MAX_HISTORY_ITEMS` eligible messages.
    pub newest: Vec<HistoryMessage>,
    /// Every eligible member of the snapshot (internal notes are never eligible).
    pub eligible: u64,
    pub guarded: bool,
}

#[async_trait]
pub trait WorkflowHistory: Send + Sync {
    /// The claimed step's frozen `max_tokens` and the run's frozen thread history. A
    /// malformed stored message is `BadRequest`; nothing outside the run is read.
    async fn frozen_history(&self, claim: &ClaimedWorkflow) -> AppResult<FrozenHistory>;
    async fn confirm_history(&self, claim: &ClaimedWorkflow) -> AppResult<()>;
}

fn cut(text: &str) -> (String, bool) {
    match text.char_indices().nth(MAX_HISTORY_TEXT) {
        Some((end, _)) => (text[..end].to_owned(), true),
        None => (text.to_owned(), false),
    }
}

fn item(message: &HistoryMessage) -> Value {
    let (body, truncated) = cut(&message.body);
    let mut result = json!({
        "message_id": message.message_id.to_string(),
        "at": message.at.to_rfc3339_opts(SecondsFormat::Micros, true),
        "role": message.role.as_str(),
        "audience": message.audience.as_str(),
        "entry_kind": message.entry_kind.as_str(),
        "author": cut(&message.author).0,
        "subject": cut(&message.subject).0,
        "body": body,
        "truncated": truncated,
    });
    if let Some(meeting) = &message.meeting {
        result["transcript_attachment_ref"] = json!({
            "message_id": message.message_id,
            "sha256": meeting.attachment_sha256,
        });
        result["truncated"] = json!(truncated || meeting.truncated);
    }
    result
}

fn size(value: &Value) -> AppResult<u64> {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len() as u64)
        .map_err(|_| AppError::BadRequest("Invalid workflow history".into()))
}

/// The step output. Items are added newest first while the items total stays within
/// `max_tokens` and the whole output within `max_result_bytes`; the first message that
/// does not fit ends the selection, so the result is always a contiguous recent suffix.
pub fn select(history: &FrozenHistory, max_result_bytes: usize) -> AppResult<Value> {
    let output = |items: &[Value], tokens: u64| {
        let omitted = history.eligible.saturating_sub(items.len() as u64);
        let mut ordered = items.to_vec();
        ordered.reverse();
        json!({"items": ordered, "token_count": tokens, "omitted": omitted})
    };
    let mut items: Vec<Value> = Vec::new();
    let mut tokens = 0_u64;
    for message in history.newest.iter().take(MAX_HISTORY_ITEMS) {
        let next = item(message);
        let total = tokens.saturating_add(size(&next)?);
        if total > history.max_tokens {
            break;
        }
        items.push(next);
        if size(&output(&items, total))? > max_result_bytes as u64 {
            items.pop();
            break;
        }
        tokens = total;
    }
    Ok(output(&items, tokens))
}

/// The `context.history` handler: one read, no model call and no effect.
pub struct WorkflowHistoryRuntime<P> {
    port: P,
    storage: Option<Arc<dyn MeetingObjectStorage>>,
}

impl<P: WorkflowHistory> WorkflowHistoryRuntime<P> {
    pub fn new(port: P) -> Self {
        Self {
            port,
            storage: None,
        }
    }

    pub fn with_meeting_storage(mut self, storage: Option<Arc<dyn MeetingObjectStorage>>) -> Self {
        self.storage = storage;
        self
    }

    async fn read(&self, claim: &ClaimedWorkflow) -> AppResult<Value> {
        let mut history = self.port.frozen_history(claim).await?;
        let mut reads = 0;
        let mut bytes = 0_usize;
        for message in &mut history.newest {
            let Some(meeting) = &mut message.meeting else {
                continue;
            };
            let size = meeting.object.descriptor.size;
            if reads >= MAX_MEETING_HISTORY_READS
                || size > MAX_TRANSCRIPT_BYTES
                || size > MAX_MEETING_HISTORY_BYTES - bytes
            {
                meeting.truncated = true;
                continue;
            }
            let storage = self.storage.as_ref().ok_or_else(unavailable)?;
            let bytes_read = verify_private(storage.as_ref(), &meeting.object)
                .await
                .map_err(|_| unavailable())?;
            let (excerpt, clipped) = excerpt(&bytes_read)
                .map_err(|_| AppError::BadRequest("Invalid meeting artifact.".into()))?;
            let bound = message
                .body
                .floor_char_boundary(MAX_MEETING_HEADER_BYTES.min(message.body.len()));
            meeting.truncated = clipped || bound < message.body.len();
            message.body.truncate(bound);
            message.body.push_str("\n\n");
            message.body.push_str(&excerpt);
            reads += 1;
            bytes += size;
        }
        if history.guarded {
            self.port.confirm_history(claim).await?;
        }
        select(&history, claim.max_result_bytes)
    }
}

fn unavailable() -> AppError {
    AppError::ServiceUnavailable("Meeting transcript could not be verified.".into())
}

#[async_trait]
impl<P: WorkflowHistory> WorkflowHandler for WorkflowHistoryRuntime<P> {
    fn supports(&self, kind: &WorkflowStepKind) -> bool {
        kind.0 == KIND
    }

    async fn execute(
        &self,
        _: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        let result = self.read(claim).await;
        WorkflowHandlerOutcome::Completed(result.map_err(|error| failure(&error)))
    }
}

/// A malformed stored message or a refused run authority cannot heal on retry (the same
/// classes the model steps treat as terminal); storage trouble can.
fn failure(error: &AppError) -> WorkflowFailure {
    let (class, code) = match error {
        AppError::BadRequest(_) => (FailureClass::Terminal, "context.invalid_history"),
        AppError::NotFound(_) | AppError::InvalidCredentials => {
            (FailureClass::Terminal, "context.rejected")
        }
        _ => (FailureClass::Retryable, "context.unavailable"),
    };
    WorkflowFailure {
        failure: StepFailure::new(
            class,
            FailureCode::parse(code).expect("static history failure code"),
            None,
        )
        .expect("bounded history failure"),
        safety: RetrySafety::SafeToRetry,
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
