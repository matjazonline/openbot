//! One bounded native owner captures original input before checkpoint/provider entry.
use super::*;
use crate::application::workflow::{
    agent::{PreparedAgent, PreparedStep},
    lease::{ClaimedWorkflow, LeasePolicy},
    publication::ResolvedAgent,
};

pub(super) struct LockedAgent {
    pub actor: WorkflowActor,
    pub facts: scope::Facts,
    pub selection: ResolvedAgent,
}
pub(super) struct Candidate {
    pub(super) prepared: PreparedAgent,
    pub(super) context: Option<Context>,
}

pub(in crate::adapters::persistence::workflow) enum Preparation {
    Ready(Box<PreparedAgent>),
    Parked(crate::domain::workflow::WaitId),
    AtCapacity,
}

pub(in crate::adapters::persistence::workflow) async fn prepare(
    persistence: &PostgresPersistence,
    claim: &ClaimedWorkflow,
    policy: LeasePolicy,
    memory: crate::application::workflow::memory_recall::MemoryPreparation,
) -> AppResult<Preparation> {
    let bound = WriteBound::start("agent_history.prepare", policy);
    let capture = memory.capture;
    let recall = std::sync::Mutex::new(memory.recall);
    let attempt = bound
        .attempt(Box::pin(async {
            let mut connection = bound.acquire(persistence.pool()).await?;
            let mut tx = bound.begin(&mut connection).await?;
            let fetched = recall.lock().map_err(|_| invalid())?.take();
            let body = Box::pin(prepare_on(
                &mut tx,
                claim,
                &bound,
                persistence.app_domain(),
                fetched,
                capture,
            ))
            .await;
            bound.end(tx, body).await
        }))
        .await;
    let result = match attempt {
        Attempt::Done(prepared) => Ok(prepared),
        Attempt::Failed(error) => Err(error),
        Attempt::Ambiguous => {
            bound
                .resolve(Box::pin(resolve_on(persistence, claim, &bound)))
                .await
        }
    };
    match &result {
        Ok(Preparation::Ready(prepared)) => {
            if let (Some(exchange), Some(history)) =
                (prepared.history_exchange(), prepared.frozen_history())
            {
                tracing::info!(company_id=%claim.fence.scope.company.as_uuid(),run_id=%claim.fence.scope.run.as_uuid(),
                    exchange_id=%exchange.as_uuid(), selected=history.selected.len(), omitted_eligible=history.omitted_eligible,
                    selected_level=history.selected_level.as_i16(), content_level=history.content_level.as_i16(),
                    durability="verified", event="agent_history.prepared", "Agent history preparation durably verified");
            }
        }
        Ok(Preparation::AtCapacity) => {
            tracing::info!(company_id=%claim.fence.scope.company.as_uuid(),
            run_id=%claim.fence.scope.run.as_uuid(), exchange_id=%claim.fence.scope.execution.as_uuid(),
            durability="not_applied", code="history_capacity", event="agent_history.refused", "Agent history capacity refused preparation")
        }
        Ok(Preparation::Parked(wait)) => {
            tracing::info!(company_id=%claim.fence.scope.company.as_uuid(),
            run_id=%claim.fence.scope.run.as_uuid(),exchange_id=%claim.fence.scope.execution.as_uuid(),
            wait_id=%wait.as_uuid(),outcome="parked",durability="verified",event="agent_history.queued",
            "Agent exchange durably waiting for its turn")
        }
        Err(_) => {}
    }
    result
}

async fn resolve_on(
    persistence: &PostgresPersistence,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> AppResult<Evidence<Preparation>> {
    let mut connection = bound.acquire(persistence.pool()).await?;
    // A successful park intentionally retired the fence. Serialize its receipt behind
    // the original COMMIT, then release this source lock before current global authority.
    let mut tx = bound.begin(&mut connection).await?;
    let body = turn_waits::receipt_on(&mut tx, claim.fence).await;
    if let Some(wait) = bound.roll_back(tx, body).await? {
        return Ok(Evidence::Applied(Preparation::Parked(wait)));
    }
    // This separate transaction may authorize Ready work; keep global-before-local order.
    let mut tx = bound.begin(&mut connection).await?;
    let body = Box::pin(proof_on(&mut tx, claim, bound, persistence.app_domain())).await;
    bound.roll_back(tx, body).await
}

async fn prepare_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
    domain: Option<&str>,
    recall: Option<crate::application::workflow::memory_recall::FetchedRecall>,
    capture: bool,
) -> AppResult<End<Preparation>> {
    let candidate = Box::pin(candidate_on(tx, claim, bound, domain)).await?;
    let prepared = match candidate.context {
        None => candidate.prepared,
        Some(context) => {
            let Some(conversation) = conversation_on(tx, &context).await? else {
                return Ok(End::Rollback(Preparation::AtCapacity));
            };
            let Some(exchange) =
                storage::enqueue_on(tx, claim.fence, conversation, &candidate.prepared).await?
            else {
                return Ok(End::Rollback(Preparation::AtCapacity));
            };
            if !turns::acquire_on(tx, context.company, exchange).await? {
                if lease::live_window(tx, claim.fence, bound.started())
                    .await?
                    .is_none()
                {
                    return Err(ownership_lost());
                }
                return Ok(End::Commit(Preparation::Parked(
                    turn_waits::park_on(tx, claim.fence).await?,
                )));
            }
            Box::pin(frozen::freeze_on(
                tx,
                claim.fence,
                candidate.prepared.with_history(exchange)?,
                recall,
                capture,
            ))
            .await?
        }
    };
    if lease::live_window(tx, claim.fence, bound.started())
        .await?
        .is_none()
    {
        return Err(ownership_lost());
    }
    Ok(End::Commit(Preparation::Ready(Box::new(prepared))))
}

async fn proof_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
    domain: Option<&str>,
) -> AppResult<Evidence<Preparation>> {
    if let Some(wait) = turn_waits::parked_on(tx, claim.fence).await? {
        return Ok(Evidence::Applied(Preparation::Parked(wait)));
    }
    let candidate = Box::pin(candidate_on(tx, claim, bound, domain)).await?;
    let Some(context) = candidate.context else {
        return Ok(Evidence::Applied(Preparation::Ready(Box::new(
            candidate.prepared,
        ))));
    };
    let Some(conversation) = find_on(tx, &context).await? else {
        return Ok(Evidence::NotApplied);
    };
    let Some(exchange) =
        storage::matching_on(tx, claim.fence, conversation, &candidate.prepared).await?
    else {
        return Ok(Evidence::NotApplied);
    };
    if !turns::owned_on(tx, context.company, exchange).await? {
        return Ok(Evidence::NotApplied);
    }
    let Some(prepared) =
        frozen::restore_on(tx, claim.fence, candidate.prepared.with_history(exchange)?).await?
    else {
        return Ok(Evidence::NotApplied);
    };
    Ok(Evidence::Applied(Preparation::Ready(Box::new(prepared))))
}

pub(super) async fn locked_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
    bound: &WriteBound,
) -> AppResult<LockedAgent> {
    let action = ActionScope {
        company: fence.scope.company,
        run: fence.scope.run,
        execution: fence.scope.execution,
    };
    let actor = action_authority::prelock_on(tx, action)
        .await?
        .ok_or_else(missing)?;
    let facts = scope::facts_on(tx, action, actor).await?;
    let association = association::association_from_columns(association::AssociationColumns {
        channel_id: facts.channel_id,
        principal_id: facts.principal_id,
        thread_id: facts.thread_id,
    })?;
    let selection =
        agent_manifest::execution_selection_on(tx, action, actor, &facts.bundle).await?;
    agent_authority::check_execution_on(tx, action, selection.agent(), selection.mode()).await?;
    super::super::agent_preparation::authorize_model_source_on(
        tx,
        action,
        actor,
        association,
        selection.agent().agent_id,
    )
    .await?;
    // Global account/company/association/agent authority precedes the native local fence.
    if !checkpoints::lock_owner(tx, fence, bound).await? {
        return Err(ownership_lost());
    }
    Ok(LockedAgent {
        actor,
        facts,
        selection,
    })
}

pub(super) async fn candidate_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
    domain: Option<&str>,
) -> AppResult<Candidate> {
    let LockedAgent {
        actor,
        facts,
        selection,
    } = locked_on(tx, claim.fence, bound).await?;
    if facts.step != claim.activation.step || facts.inputs != claim.activation.inputs {
        return Err(missing());
    }
    let mut prepared = build(selection, &facts)?;
    // A run on a department-owned desk or room answers inside its department (01DEP-P03-D11).
    if facts.kind == ModelStep::AgentRun
        && let Some(channel) = facts.channel_id
    {
        let department = crate::adapters::persistence::department_roster::department_context_on(
            tx,
            claim.fence.scope.company,
            domain,
            channel,
            prepared.agent_id(),
        )
        .await?;
        prepared = prepared.with_department(department)?;
    }
    if facts.kind == ModelStep::AgentRun {
        let scopes = super::super::run_scopes::context_on(
            tx,
            claim.fence.scope.company,
            claim.fence.scope.run,
            prepared.selection().agent().agent_id,
        )
        .await?;
        prepared = prepared.with_scope_context(Some(scopes))?;
        if prepared.calls_desks() {
            let listing = super::super::channel_call_target::desk_listing_on(
                tx,
                claim.fence.scope,
                crate::entities::agent_capability::AgentId::new(prepared.agent_id()),
            )
            .await?;
            prepared = prepared.with_desk_listing(listing)?;
        }
    }
    let context = if agent_history_eligible(facts.kind) {
        // A step under a room discussion trims history to what the discussion has left
        // (09R-P04-D1 D1.6); a frozen restore replaces this read with the saved value.
        let discussion: Option<Uuid> = sqlx::query_scalar("SELECT room_discussion_of_run($1, $2)")
            .bind(claim.fence.scope.company.as_uuid())
            .bind(claim.fence.scope.run.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
        if let Some(discussion) = discussion {
            let left = super::super::token_budget::room_tokens_left_on(
                tx,
                claim.fence.scope.company,
                discussion,
            )
            .await?;
            prepared = prepared.with_room_tokens_left(Some(left))?;
        }
        let action = ActionScope {
            company: claim.fence.scope.company,
            run: claim.fence.scope.run,
            execution: claim.fence.scope.execution,
        };
        Some(Context {
            company: action.company,
            actor,
            agent: prepared.selection().agent().agent_id,
            boundary: scope::boundary_on(tx, action, actor, &facts).await?,
        })
    } else {
        None
    };
    Ok(Candidate { prepared, context })
}

fn build(selection: ResolvedAgent, facts: &scope::Facts) -> AppResult<PreparedAgent> {
    let step = match facts.kind {
        ModelStep::AgentRun => PreparedStep::AgentRun {
            targets: agent_preparation::targets(selection.agent().company_id, selection.tools())?,
        },
        ModelStep::Classify => PreparedStep::Classify,
        ModelStep::Decide => PreparedStep::Decide {
            contract: facts
                .bundle
                .compiled()
                .step_output_schema(&facts.step)
                .cloned()
                .ok_or_else(invalid)?,
        },
    };
    PreparedAgent::new(selection, &facts.inputs, step)
}
