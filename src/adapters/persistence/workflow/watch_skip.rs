//! PostgreSQL adapter for `watch.skip_item` (`FXC-P03-D1`): lease-fenced execution resolving the
//! run's owning `item_collection` change-watcher from `workflow_admissions` and delegating the
//! digest-guarded mutation to `change_watchers::mark_item_skipped_on`.
use super::http::runtime;
use super::persistence_bound::{Attempt, End, WriteBound};
use super::*;
use crate::application::workflow::{
    actions::ActionScope,
    change_diff::parse_content_digest,
    lease::{ClaimedWorkflow, LeasePolicy},
    polling::WorkflowStepKind,
    watch_skip::{KIND, WatchSkipError, WatchSkipResult, WorkflowWatchSkip},
};
use crate::domain::workflow::change_watch::MAX_WATCHER_ITEM_KEY_BYTES;
use serde_json::Value;

#[async_trait]
impl WorkflowWatchSkip for PostgresPersistence {
    async fn skip_item(&self, claim: &ClaimedWorkflow) -> Result<WatchSkipResult, WatchSkipError> {
        let policy = LeasePolicy::new(std::time::Duration::from_secs(6))?;
        let bound = WriteBound::within(
            "watch.skip_item",
            policy,
            claim.window.expires.min(claim.window.run_deadline),
        );
        let attempt = bound
            .attempt(Box::pin(async {
                let mut conn = bound.acquire(&self.pool).await?;
                let mut tx = bound.begin(&mut conn).await?;
                match skip_item_on(&mut tx, claim, &bound).await {
                    Ok(result) => bound.end(tx, Ok(End::Commit(Ok(result)))).await,
                    Err(WatchSkipError::Storage(error)) => bound.end(tx, Err(error)).await,
                    Err(domain_error) => bound.end(tx, Ok(End::Rollback(Err(domain_error)))).await,
                }
            }))
            .await;
        match attempt {
            Attempt::Done(outcome) => outcome,
            Attempt::Failed(AppError::Execution(
                crate::app_error::ExecutionFailure::OwnershipLost,
            )) => Err(WatchSkipError::LeaseLost),
            Attempt::Failed(error) => Err(WatchSkipError::Storage(error)),
            Attempt::Ambiguous => Err(WatchSkipError::Storage(bound.unresolved())),
        }
    }
}

async fn skip_item_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> Result<WatchSkipResult, WatchSkipError> {
    let scope = claim.fence.scope;
    let facts = runtime::facts(
        tx,
        ActionScope {
            company: scope.company,
            run: scope.run,
            execution: scope.execution,
        },
    )
    .await?;

    if !lease::lock_fence(tx, claim.fence, bound.server_timeout()).await? {
        return Err(WatchSkipError::LeaseLost);
    }
    ensure_live(&mut *tx, claim, bound).await?;

    let inputs = runtime::frozen_inputs(tx, &facts, claim, &WorkflowStepKind(KIND.into())).await?;
    let item_key = inputs
        .get("item_key")
        .and_then(Value::as_str)
        .filter(|key| valid_item_key(key))
        .ok_or(WatchSkipError::InvalidInput)?
        .to_owned();
    let content_digest = inputs
        .get("content_digest")
        .and_then(Value::as_str)
        .ok_or(WatchSkipError::InvalidInput)?
        .to_owned();
    let digest_bytes = parse_content_digest(&content_digest).ok_or(WatchSkipError::InvalidInput)?;

    let watcher_id = resolve_owning_item_watcher_on(tx, scope.company, scope.run)
        .await?
        .ok_or(WatchSkipError::NotWatcherRun)?;

    let outcome = change_watchers::mark_item_skipped_on(
        tx,
        scope.company,
        watcher_id,
        &item_key,
        digest_bytes,
        scope.run,
    )
    .await?;

    ensure_live(&mut *tx, claim, bound).await?;

    Ok(WatchSkipResult {
        item_key,
        content_digest,
        outcome,
    })
}

async fn ensure_live(
    tx: &mut PgConnection,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> Result<(), WatchSkipError> {
    if lease::live_window(tx, claim.fence, bound.started())
        .await?
        .is_none()
    {
        return Err(WatchSkipError::LeaseLost);
    }
    Ok(())
}

fn valid_item_key(key: &str) -> bool {
    !key.trim().is_empty()
        && !key.is_empty()
        && key.len() <= MAX_WATCHER_ITEM_KEY_BYTES
        && !key.chars().any(char::is_control)
}

/// Resolve the owning `item_collection` change-watcher by walking `parent_run_id` up to the root
/// admission, stopping at any `workflow_channel_calls` boundary so cross-desk channel calls never
/// inherit a caller's watcher identity (`FXC-P03-D1`, `FXC-P03-G1-S1`).
async fn resolve_owning_item_watcher_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
) -> AppResult<Option<ChangeWatcherId>> {
    let source_keys: Vec<String> = sqlx::query_scalar(
        "WITH RECURSIVE chain(id, parent, depth) AS ( \
           SELECT run.id, run.parent_run_id, 0 \
           FROM workflow_runs AS run \
           WHERE run.company_id = $1 AND run.id = $2 \
           UNION ALL \
           SELECT run.id, run.parent_run_id, chain.depth + 1 \
           FROM workflow_runs AS run \
           JOIN chain ON run.company_id = $1 AND run.id = chain.parent \
           WHERE chain.depth < 64 \
             AND NOT EXISTS ( \
                 SELECT 1 FROM workflow_channel_calls AS call \
                 WHERE call.company_id = $1 AND call.child_run_id = chain.id \
             ) \
         ) \
         SELECT admission.source_key \
         FROM chain \
         JOIN workflow_admissions AS admission \
           ON admission.company_id = $1 AND admission.run_id = chain.id \
         WHERE chain.parent IS NULL \
         LIMIT 2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_all(&mut **tx)
    .await?;

    let [source_key] = source_keys.as_slice() else {
        return Ok(None);
    };
    let Some(watcher_id) = admission_binding::SourceKey::change_watcher(source_key) else {
        return Ok(None);
    };

    let item_collection: Option<bool> = sqlx::query_scalar(
        "SELECT (diff_mode = 'item_collection') \
         FROM workflow_change_watchers \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(watcher_id.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;

    Ok(match item_collection {
        Some(true) => Some(watcher_id),
        _ => None,
    })
}
