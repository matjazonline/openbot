//! Receipts retain effect truth independently of current execution ownership.
use super::persistence_bound::{Attempt, End, Evidence, WriteBound};
use super::{action_dispatch::*, invalid, *};
use crate::application::workflow::actions::*;
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

pub(super) enum RemoteMarkerState {
    New,
    Replay(Uuid),
    Refused,
}

#[derive(sqlx::FromRow)]
struct ProviderRun {
    remaining_micros: i64,
    lineage_root_run_id: Uuid,
    workflow_id: Uuid,
    step_id: String,
    parent_run_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct ChildCoordinateRow {
    depth: i32,
    parent_run_id: Option<Uuid>,
    parent_workflow: Option<Uuid>,
    parent_step: Option<String>,
    kind: Option<String>,
    position: Option<i32>,
}

async fn child_path_on(
    db: &mut PgConnection,
    scope: ActionScope,
    lineage_root: Uuid,
) -> AppResult<Vec<ProviderChildPosition>> {
    let rows: Vec<ChildCoordinateRow> = sqlx::query_as(
        "WITH RECURSIVE ancestry AS (
            SELECT run.id, run.parent_run_id, run.parent_execution_id, 0 AS depth
              FROM workflow_runs AS run
             WHERE run.company_id=$1 AND run.id=$2 AND run.lineage_root_run_id=$3
            UNION ALL
            SELECT parent.id, parent.parent_run_id, parent.parent_execution_id, child.depth+1
              FROM ancestry AS child
              JOIN workflow_runs AS parent ON parent.company_id=$1 AND parent.id=child.parent_run_id
             WHERE child.depth<$4 AND parent.lineage_root_run_id=$3
         )
         SELECT child.depth, child.parent_run_id, parent.workflow_id AS parent_workflow, execution.step_id AS parent_step,
                CASE WHEN wait.child_ordinal IS NOT NULL THEN 'round' ELSE wait.child_tool_kind END AS kind,
                COALESCE(wait.child_ordinal,wait.child_tool_position) AS position
           FROM ancestry AS child
           LEFT JOIN workflow_runs AS parent ON parent.company_id=$1 AND parent.id=child.parent_run_id
           LEFT JOIN workflow_executions AS execution
             ON execution.company_id=$1 AND execution.run_id=parent.id AND execution.id=child.parent_execution_id
           LEFT JOIN workflow_waits AS wait
             ON wait.company_id=$1 AND wait.run_id=parent.id AND wait.execution_id=execution.id
            AND wait.child_run_id=child.id AND wait.reason='child_run'
          ORDER BY child.depth DESC",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(lineage_root)
    .bind(super::children::MAX_RUN_ANCESTRY)
    .fetch_all(db)
    .await?;
    let Some((root, edges)) = rows.split_first() else {
        return Err(conflict());
    };
    // The ancestry has one row per depth before joining waits. Extra rows mean
    // a child has more than one candidate coordinate.
    if root.parent_run_id.is_some()
        || edges.is_empty()
        || usize::try_from(root.depth).ok() != Some(edges.len())
    {
        return Err(conflict());
    }
    edges
        .iter()
        .map(|edge| {
            let kind = edge
                .kind
                .as_deref()
                .and_then(ProviderChildKind::parse)
                .ok_or_else(conflict)?;
            let position = edge
                .position
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(conflict)?;
            Ok(ProviderChildPosition {
                parent_workflow: WorkflowId::new(edge.parent_workflow.ok_or_else(conflict)?),
                parent_step: StepId::parse(edge.parent_step.as_deref().ok_or_else(conflict)?)
                    .map_err(|_| conflict())?,
                kind,
                position,
            })
        })
        .collect()
}

impl<A: SqlActionAuthority, L: SqlLocalAction> PostgresActionDispatch<A, L> {
    pub(super) async fn receipt_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        action: &FrozenAction,
    ) -> AppResult<Option<ActionReceipt>> {
        let result: Option<Value> = sqlx::query_scalar(
            "SELECT result FROM workflow_action_receipts WHERE company_id=$1 AND run_id=$2 \
             AND execution_id=$3 AND invocation_id=$4 AND argument_digest=$5",
        )
        .bind(request.scope().company.as_uuid())
        .bind(request.scope().run.as_uuid())
        .bind(request.scope().execution.as_uuid())
        .bind(request.subject.invocation.as_uuid())
        .bind(request.subject.argument_digest.as_str())
        .fetch_optional(&mut **tx)
        .await?;
        result
            .map(|result| {
                Ok(ActionReceipt {
                    subject: request.subject.clone(),
                    result: validate_action_result(action, result)?,
                })
            })
            .transpose()
    }

    pub(super) async fn provider_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        action: &FrozenAction,
        contract: Option<&ProviderReplayContract>,
    ) -> AppResult<ProviderInvocation> {
        // Read AFTER locking the run. LeaseWindow deliberately underestimates time
        // after lock waits; provider retention must cover the actual run horizon.
        let run: ProviderRun = sqlx::query_as(
            "SELECT ceil(extract(epoch FROM (run.deadline-clock_timestamp()))*1000000)::bigint AS remaining_micros,
                    run.lineage_root_run_id, run.workflow_id, execution.step_id, run.parent_run_id
             FROM workflow_runs AS run JOIN workflow_executions AS execution
             ON execution.company_id=run.company_id AND execution.run_id=run.id AND execution.id=$3
             WHERE run.company_id=$1 AND run.id=$2",
        )
        .bind(request.scope().company.as_uuid())
        .bind(request.scope().run.as_uuid())
        .bind(request.scope().execution.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
        let micros = u64::try_from(run.remaining_micros).map_err(|_| conflict())?;
        if micros == 0 {
            return Err(conflict());
        }
        let call = action.request();
        let key = if matches!(
            call.contract.policy.effect,
            crate::application::agent::ActionEffect::Write
        ) && super::mcp::mcp_target(&call.target).is_ok()
        {
            let child_path = if run.parent_run_id.is_some() && call.idempotency.is_none() {
                child_path_on(tx, request.scope(), run.lineage_root_run_id).await?
            } else {
                Vec::new()
            };
            provider_key(
                &ProviderKeyScope {
                    lineage_root: RunId::new(run.lineage_root_run_id),
                    workflow: WorkflowId::new(run.workflow_id),
                    step: run.step_id,
                    child_path,
                },
                action,
            )?
        } else {
            None
        };
        Ok(
            prepare_provider(action, contract, Duration::from_micros(micros))?
                .with_provider_key(key),
        )
    }

    pub(super) async fn marker_state_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        action: &FrozenAction,
        provider: &ProviderInvocation,
    ) -> AppResult<RemoteMarkerState> {
        let previous: Option<(Uuid, i32, bool)> = sqlx::query_as(
            "SELECT id,attempt_number,(current_policy->'approval_required'='false'::jsonb AND ((current_policy->'provider_replay'=$3 AND \
             COALESCE(workflow_action_replay_supported(company_id,invocation_id),false)) OR \
             workflow_action_not_applied_available(company_id,invocation_id) IS NOT NULL)) \
             FROM workflow_action_dispatches WHERE company_id=$1 AND invocation_id=$2 \
             AND effect_kind='remote' AND replay_subject=$4 AND provider_key IS NOT DISTINCT FROM $5",
        )
        .bind(request.scope().company.as_uuid())
        .bind(request.subject.invocation.as_uuid())
        .bind(provider.proof()?)
        .bind(replay_subject(
            &action.request().contract,
            &action.request().target,
        )?)
        .bind(provider.provider_key().map(ProviderIdempotencyKey::as_str))
        .fetch_optional(&mut **tx)
        .await?;
        if let Some((marker, attempt, safe)) = previous {
            return Ok(if attempt < request.fence.attempt.0 && safe {
                RemoteMarkerState::Replay(marker)
            } else {
                RemoteMarkerState::Refused
            });
        }
        if Self::existing(tx, request).await? {
            return Ok(RemoteMarkerState::Refused);
        }
        Ok(RemoteMarkerState::New)
    }

    pub(super) async fn marker_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        action: &FrozenAction,
        policy: Value,
        provider: &ProviderInvocation,
    ) -> AppResult<Option<Uuid>> {
        match self.marker_state_on(tx, request, action, provider).await? {
            RemoteMarkerState::Replay(marker) => return Ok(Some(marker)),
            RemoteMarkerState::Refused => return Ok(None),
            RemoteMarkerState::New => {}
        }
        let marker = Uuid::new_v4();
        Self::insert_subject(
            tx,
            request,
            marker,
            "remote",
            policy,
            Some(replay_subject(
                &action.request().contract,
                &action.request().target,
            )?),
            provider.provider_key(),
        )
        .await?;
        super::action_reconciliation::seal_meeting_effect_on(
            tx,
            action,
            marker,
            provider.provider_key(),
        )
        .await?;
        Ok(Some(marker))
    }

    pub(super) async fn reserve_entry_on(
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        marker: Uuid,
        entry: Uuid,
    ) -> AppResult<bool> {
        let proof: Option<Uuid> =
            sqlx::query_scalar("SELECT workflow_action_not_applied_available($1,$2)")
                .bind(request.scope().company.as_uuid())
                .bind(request.subject.invocation.as_uuid())
                .fetch_one(&mut **tx)
                .await?;
        let inserted = sqlx::query(
            "INSERT INTO workflow_action_remote_entries \
             (company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,id,job_id,attempt_number,execution_generation,worker_id) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT (company_id,invocation_id,job_id,attempt_number) DO NOTHING",
        ).bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
            .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
            .bind(request.subject.argument_digest.as_str()).bind(marker).bind(entry)
            .bind(request.fence.scope.job.0).bind(request.fence.attempt.0)
            .bind(request.fence.generation.0).bind(request.fence.worker.0)
            .execute(&mut **tx).await?.rows_affected() == 1;
        if inserted && let Some(proof) = proof {
            sqlx::query("INSERT INTO workflow_action_evidence_consumptions(company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,evidence_id,remote_entry_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid()).bind(request.scope().execution.as_uuid())
                .bind(request.subject.invocation.as_uuid()).bind(request.subject.argument_digest.as_str()).bind(marker).bind(proof).bind(entry)
                .execute(&mut **tx).await?;
        }
        Ok(inserted)
    }

    pub(super) async fn verify_entry_on(
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        marker: Uuid,
        entry: Uuid,
        action: &FrozenAction,
        provider: &ProviderInvocation,
    ) -> AppResult<()> {
        let exact: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_action_remote_entries AS entry \
             JOIN workflow_action_dispatches AS marker ON marker.company_id=entry.company_id AND marker.id=entry.dispatch_id \
             JOIN workflow_action_intents AS intent ON intent.company_id=entry.company_id AND intent.id=entry.invocation_id \
             WHERE entry.company_id=$1 AND entry.run_id=$2 AND entry.execution_id=$3 AND entry.invocation_id=$4 \
             AND entry.argument_digest=$5 AND entry.dispatch_id=$6 AND entry.id=$7 AND entry.job_id=$8 \
             AND entry.attempt_number=$9 AND entry.execution_generation=$10 AND entry.worker_id=$11 \
             AND marker.effect_kind='remote' AND (marker.current_policy->'provider_replay'=$12 OR EXISTS(SELECT 1 FROM workflow_action_evidence_consumptions AS consumption WHERE consumption.company_id=entry.company_id AND consumption.remote_entry_id=entry.id)) \
             AND marker.replay_subject=$13 AND intent.operation=$14 AND marker.provider_key IS NOT DISTINCT FROM $15)",
        ).bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
            .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
            .bind(request.subject.argument_digest.as_str()).bind(marker).bind(entry)
            .bind(request.fence.scope.job.0).bind(request.fence.attempt.0)
            .bind(request.fence.generation.0).bind(request.fence.worker.0).bind(provider.proof()?)
            .bind(replay_subject(&action.request().contract,&action.request().target)?)
            .bind(action.saved_operation()).bind(provider.provider_key().map(ProviderIdempotencyKey::as_str))
            .fetch_one(&mut **tx).await?;
        if !exact {
            return Err(conflict());
        }
        Ok(())
    }

    pub(super) async fn commit_remote(
        &self,
        entry: RemoteEntry,
        result: Value,
    ) -> AppResult<RemoteDispatchObservation> {
        let first = WriteBound::start("action.commit_remote", entry.request.lease);
        let receipt = match Box::pin(self.commit_once(&first, &entry, result.clone())).await? {
            Some(receipt) => receipt,
            // The provider already applied the effect and this receipt definitely wrote
            // nothing: one more try within what remains of the same deadline T (both inserts
            // are idempotent). Still not applied, the error leaves the marker to the
            // reconciliation path, as before.
            None => {
                let retry = WriteBound::within(
                    "action.commit_remote",
                    entry.request.lease,
                    first.deadline(),
                );
                Box::pin(self.commit_once(&retry, &entry, result))
                    .await?
                    .ok_or_else(|| retry.not_applied())?
            }
        };
        if !self.return_authorized(&entry).await? {
            return Ok(RemoteDispatchObservation::Interrupted);
        }
        Ok(RemoteDispatchObservation::Committed(receipt))
    }

    /// One bounded receipt transaction: `None` when it definitely wrote nothing (the attempt
    /// elapsed or the server bound fired before COMMIT, or resolution proved it aborted).
    async fn commit_once(
        &self,
        bound: &WriteBound,
        entry: &RemoteEntry,
        result: Value,
    ) -> AppResult<Option<ActionReceipt>> {
        let raw = result.clone();
        let attempt = bound
            .attempt(Box::pin(async {
                // After the external effect: wait for a connection for the rest of the
                // attempt, not the pre-effect acquire bound.
                let mut conn = bound.acquire_for_attempt(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let receipt = async {
                    // Same run-first order, deliberately no live-fence/access guard: late
                    // bounded truth remains auditable after cancellation or ownership loss.
                    sqlx::query(
                        "SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE",
                    )
                    .bind(entry.request.scope().company.as_uuid())
                    .bind(entry.request.scope().run.as_uuid())
                    .execute(&mut *tx)
                    .await?;
                    super::persistence_bound::locks_held();
                    Self::verify_entry_on(
                        &mut tx,
                        &entry.request,
                        entry.marker,
                        entry.entry,
                        &entry.action,
                        &entry.provider,
                    )
                    .await?;
                    let result = validate_action_result(&entry.action, result)?;
                    if entry.provider.publication().is_some() {
                        let provider_key = entry
                            .provider
                            .provider_key()
                            .map(ProviderIdempotencyKey::as_str)
                            .ok_or_else(invalid)?;
                        let (variant, attempt) = super::meta_publication_entry::exact_on(
                            &mut tx,
                            entry.action.request(),
                            &entry.request.subject,
                            entry.marker,
                            entry.entry,
                            Some(provider_key),
                        )
                        .await?;
                        super::meta_publication_entry::record_on(
                            &mut tx,
                            entry.action.scope(),
                            variant,
                            &attempt,
                            provider_key,
                            &result,
                        )
                        .await?;
                    }
                    Self::insert_receipt_on(&mut tx, entry, result).await?;
                    let receipt = self
                        .receipt_on(&mut tx, &entry.request, &entry.action)
                        .await?
                        .ok_or_else(invalid)?;
                    Ok(End::Commit(receipt))
                }
                .await;
                bound.end(tx, receipt).await
            }))
            .await;
        match attempt {
            Attempt::Done(receipt) => Ok(Some(receipt)),
            Attempt::Failed(AppError::DatabaseTimeout(_)) => Ok(None),
            Attempt::Failed(error) => Err(error),
            Attempt::Ambiguous => {
                bound
                    .resolve_retryable(Box::pin(self.observed_on(bound, entry, raw)))
                    .await
            }
        }
    }

    async fn insert_receipt_on(
        tx: &mut Transaction<'_, Postgres>,
        entry: &RemoteEntry,
        result: Value,
    ) -> AppResult<()> {
        let request = &entry.request;
        // Record actual truth even when an earlier canonical receipt wins below.
        // The owning run lock serializes conflict detection with shared completion.
        sqlx::query("INSERT INTO workflow_action_actual_receipt_observations \
            (company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,remote_entry_id,result) \
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT (company_id,remote_entry_id,result_digest) DO NOTHING")
            .bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
            .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
            .bind(request.subject.argument_digest.as_str()).bind(entry.marker).bind(entry.entry).bind(&result)
            .execute(&mut **tx).await?;
        sqlx::query("INSERT INTO workflow_action_receipts \
            (company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,effect_kind,remote_entry_id,result) \
            VALUES ($1,$2,$3,$4,$5,$6,'remote',$7,$8) ON CONFLICT (company_id,invocation_id) DO NOTHING")
            .bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
            .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
            .bind(request.subject.argument_digest.as_str()).bind(entry.marker).bind(entry.entry).bind(result)
            .execute(&mut **tx).await?;
        Ok(())
    }

    /// Resolution of an ambiguous receipt commit: the same run lock first, then the
    /// observation row of this exact entry and result, which the original inserted.
    async fn observed_on(
        &self,
        bound: &WriteBound,
        entry: &RemoteEntry,
        raw: Value,
    ) -> AppResult<Evidence<ActionReceipt>> {
        let result = validate_action_result(&entry.action, raw)?;
        let mut conn = bound.acquire(self.persistence.pool()).await?;
        let mut tx = bound.begin(&mut conn).await?;
        let receipt = async {
            sqlx::query("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE")
                .bind(entry.request.scope().company.as_uuid())
                .bind(entry.request.scope().run.as_uuid())
                .execute(&mut *tx)
                .await?;
            let observed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_action_actual_receipt_observations WHERE company_id=$1 AND remote_entry_id=$2 AND result=$3)")
                .bind(entry.request.scope().company.as_uuid()).bind(entry.entry).bind(&result)
                .fetch_one(&mut *tx).await?;
            if observed {
                self.receipt_on(&mut tx, &entry.request, &entry.action)
                    .await
            } else {
                Ok(None)
            }
        }
        .await;
        let receipt = bound.roll_back(tx, receipt).await?;
        Ok(receipt.map_or(Evidence::NotApplied, Evidence::Applied))
    }

    pub(super) async fn return_authorized(&self, entry: &RemoteEntry) -> AppResult<bool> {
        super::meta_financial::guard_io(
            &self.persistence,
            entry.request.fence,
            crate::application::workflow::lease::ProtectedAuthorityBoundary::ActionResult,
        )
        .await?;
        let bound = WriteBound::read_only("action.return_authorized", entry.request.lease);
        bound
            .read(Box::pin(async {
                let started = Instant::now();
                let mut conn = bound.acquire(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let window = async {
                    // Company/principal before run, including this ownership-only precheck.
                    let prefix =
                        action_authority::prelock_live_on(&mut tx, entry.request.scope(), None)
                            .await?;
                    // Known ownership loss suppresses output; operational failures remain errors.
                    if !lease::lock_fence(&mut tx, entry.request.fence, bound.server_timeout())
                        .await?
                        || lease::live_window(&mut tx, entry.request.fence, started)
                            .await?
                            .is_none()
                    {
                        return Ok(None);
                    }
                    let authorized = self
                        .authorize_prelocked_on(
                            &mut tx,
                            &entry.request,
                            bound.server_timeout(),
                            prefix,
                        )
                        .await?;
                    if authorized.approval_required
                        || action_uncertainty::conflicted_on(&mut tx, entry.request.scope()).await?
                    {
                        return Ok(None);
                    }
                    lease::live_window(&mut tx, entry.request.fence, started).await
                }
                .await;
                // Read-only: ROLLBACK on every path, including a known ownership loss, so the
                // run lock lock_fence took is released before the caller sees `false`.
                let window = bound.roll_back(tx, window).await?;
                Ok::<_, AppError>(
                    window.is_some_and(|w| {
                        Instant::now() < w.expires && Instant::now() < w.run_deadline
                    }),
                )
            }))
            .await
    }
}
