//! `watch.skip_item` workflow step runtime (`FXC-P03-D1`): marks a single item in the
//! owning change-watcher's `watch_seen_items` memory as `skipped`, fenced by both the
//! executing run's owning `ChangeWatcherId` and the item's `content_digest`.
use super::{
    lease::{ClaimedWorkflow, WorkflowFailure, WorkflowHandlerOutcome},
    polling::WorkflowStepKind,
    worker::WorkflowHandler,
};
use crate::app_error::AppError;
use crate::domain::workflow::{FailureClass, FailureCode, RetrySafety, StepFailure};
use async_trait::async_trait;
use serde_json::{Value, json};

pub const KIND: &str = "watch.skip_item";

/// Outcome of a digest-fenced `watch.skip_item` attempt on `watch_seen_items`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipItemOutcome {
    Skipped,
    DigestMismatch,
    ItemNotFound,
}

/// Persisted result of one `watch.skip_item` execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchSkipResult {
    pub item_key: String,
    pub content_digest: String,
    pub outcome: SkipItemOutcome,
}

/// Typed failures for `watch.skip_item` execution.
#[derive(Debug)]
pub enum WatchSkipError {
    /// Run was not started by an `item_collection` change-watcher (or crossed a channel-call boundary).
    NotWatcherRun,
    /// Frozen step inputs failed runtime validation (invalid `item_key` or `content_digest`).
    InvalidInput,
    /// Worker execution lease expired or run/ancestor was cancelled before commit.
    LeaseLost,
    /// Transient persistence or infrastructure failure.
    Storage(AppError),
}

impl From<AppError> for WatchSkipError {
    fn from(error: AppError) -> Self {
        Self::Storage(error)
    }
}

#[async_trait]
pub trait WorkflowWatchSkip: Send + Sync {
    async fn skip_item(&self, claim: &ClaimedWorkflow) -> Result<WatchSkipResult, WatchSkipError>;
}

/// The `watch.skip_item` handler: one lease- and watcher-fenced database transaction.
pub struct WatchSkipRuntime<P> {
    port: P,
}

impl<P: WorkflowWatchSkip> WatchSkipRuntime<P> {
    pub fn new(port: P) -> Self {
        Self { port }
    }
}

fn format_output(result: WatchSkipResult) -> Value {
    match result.outcome {
        SkipItemOutcome::Skipped => json!({
            "skipped": true,
            "item_key": result.item_key,
            "content_digest": result.content_digest,
        }),
        SkipItemOutcome::DigestMismatch => json!({
            "skipped": false,
            "reason": "digest_mismatch",
            "item_key": result.item_key,
            "content_digest": result.content_digest,
        }),
        SkipItemOutcome::ItemNotFound => json!({
            "skipped": false,
            "reason": "item_not_found",
            "item_key": result.item_key,
            "content_digest": result.content_digest,
        }),
    }
}

fn failure(error: &WatchSkipError) -> WorkflowFailure {
    let (class, code) = match error {
        WatchSkipError::NotWatcherRun => (FailureClass::Terminal, "watch.not_watcher_run"),
        WatchSkipError::InvalidInput => (FailureClass::Terminal, "watch.invalid_input"),
        WatchSkipError::LeaseLost => (FailureClass::Retryable, "watch.lease_lost"),
        WatchSkipError::Storage(_) => (FailureClass::Retryable, "watch.unavailable"),
    };
    WorkflowFailure {
        failure: StepFailure::new(
            class,
            FailureCode::parse(code).expect("static watch.skip_item failure code"),
            None,
        )
        .expect("bounded watch.skip_item failure"),
        safety: RetrySafety::SafeToRetry,
    }
}

#[async_trait]
impl<P: WorkflowWatchSkip> WorkflowHandler for WatchSkipRuntime<P> {
    fn supports(&self, kind: &WorkflowStepKind) -> bool {
        kind.0 == KIND
    }

    async fn execute(
        &self,
        _: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        let outcome = self
            .port
            .skip_item(claim)
            .await
            .map(format_output)
            .map_err(|err| failure(&err));
        WorkflowHandlerOutcome::Completed(outcome)
    }
}
