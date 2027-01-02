//! One bounded native owner captures original input before checkpoint/provider entry.
use super::*;
use crate::application::workflow::{
    agent::{
        PREPARED_AGENT_VERSION, PreparedAgent, PreparedPractices, PreparedSkills, PreparedStep,
    },
    lease::{ClaimedWorkflow, LeasePolicy},
    publication::ResolvedAgent,
};
use crate::entities::access_level::AccessLevel;

pub(super) struct LockedAgent {
    pub actor: WorkflowActor,
    pub facts: scope::Facts,
    pub selection: ResolvedAgent,
}
pub(super) struct Candidate {
    pub(super) prepared: PreparedAgent,
    pub(super) context: Option<Context>,
    restored_model_only: bool,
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
        None => {
            if candidate.restored_model_only {
                let restored = candidate.prepared;
                model_only_audience_on(tx, claim.fence, restored.practice_access_level()).await?;
                if lease::live_window(tx, claim.fence, bound.started())
                    .await?
                    .is_none()
                {
                    return Err(ownership_lost());
                }
                return Ok(End::Rollback(Preparation::Ready(Box::new(restored))));
            }
            if let Some(level) = candidate.prepared.practice_access_level()
                && level > AccessLevel::PUBLIC
            {
                super::super::knowledge::raise_content_level_on(
                    tx,
                    claim.fence.scope.company,
                    claim.fence.scope.run,
                    level,
                )
                .await?;
            }
            model_only_audience_on(tx, claim.fence, candidate.prepared.practice_access_level())
                .await?;
            crate::adapters::persistence::learning::run_practices::replace_model_only_run_practices_on(
                tx,
                claim.fence.scope.company,
                claim.fence.scope.run,
                claim.fence.scope.execution,
                candidate.prepared.practices(),
                candidate.prepared.skills(),
            )
            .await?;
            candidate.prepared
        }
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
        if candidate.restored_model_only {
            let restored = candidate.prepared;
            if let Some(level) = restored.practice_access_level()
                && level > AccessLevel::PUBLIC
                && !content_level_at_least_on(tx, claim.fence, level).await?
            {
                return Ok(Evidence::NotApplied);
            }
            model_only_audience_on(tx, claim.fence, restored.practice_access_level()).await?;
            return Ok(Evidence::Applied(Preparation::Ready(Box::new(restored))));
        }
        if let Some(level) = candidate.prepared.practice_access_level()
            && level > AccessLevel::PUBLIC
            && !content_level_at_least_on(tx, claim.fence, level).await?
        {
            return Ok(Evidence::NotApplied);
        }
        // Unconditional exact set match for `ModelOnly` `run_practices` (`FBL-P05-G1-F2`, `N5`).
        if !crate::adapters::persistence::learning::run_practices::run_practices_match_on(
            tx,
            claim.fence.scope.company,
            claim.fence.scope.run,
            claim.fence.scope.execution,
            candidate.prepared.practices(),
            candidate.prepared.skills(),
        )
        .await?
        {
            return Ok(Evidence::NotApplied);
        }
        model_only_audience_on(tx, claim.fence, candidate.prepared.practice_access_level()).await?;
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
    let selected = locked_selection_on(tx, fence.scope).await?;
    // Global account/company/association/agent authority precedes the native local fence.
    if !checkpoints::lock_owner(tx, fence, bound).await? {
        return Err(ownership_lost());
    }
    Ok(selected)
}

async fn locked_selection_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: crate::application::workflow::activation::ActivationRequest,
) -> AppResult<LockedAgent> {
    let action = ActionScope {
        company: scope.company,
        run: scope.run,
        execution: scope.execution,
    };
    let actor = action_authority::prelock_on(tx, action)
        .await?
        .ok_or_else(missing)?;
    let facts = scope::facts_on(tx, action, actor).await?;
    let review = if crate::application::workflow::meta_review::writes(&facts.bundle) {
        Some(
            Box::pin(super::super::meta_review_authority::require_run_on(
                tx,
                action.company,
                action.run,
            ))
            .await?,
        )
    } else {
        None
    };
    let association = association::association_from_columns(association::AssociationColumns {
        channel_id: facts.channel_id,
        principal_id: facts.principal_id,
        thread_id: facts.thread_id,
    })?;
    let selection =
        agent_manifest::execution_selection_on(tx, action, actor, &facts.bundle).await?;
    if let Some(review) = review {
        review.check_selection(&selection)?;
    }
    agent_authority::check_execution_on(tx, action, selection.agent(), selection.mode()).await?;
    super::super::agent_preparation::authorize_model_source_on(
        tx,
        action,
        actor,
        association,
        selection.agent().agent_id,
    )
    .await?;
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
    let prepared = build(selection, &facts)?;
    if facts.financial_scope {
        prepared.check_financial_projection()?;
        let restored = restore_model_only_on(tx, claim.fence.scope, prepared.clone()).await?;
        let restored_model_only = restored.is_some();
        let prepared = restored.unwrap_or(prepared);
        prepared.check_financial_projection()?;
        return Ok(Candidate {
            prepared,
            context: None,
            restored_model_only,
        });
    }
    if crate::application::workflow::meta_review::applies(&facts.bundle) {
        let prepared = prepared.for_meta_review()?;
        let restored = restore_model_only_on(tx, claim.fence.scope, prepared.clone()).await?;
        let restored_model_only = restored.is_some();
        let prepared = restored.unwrap_or(prepared).for_meta_review()?;
        return Ok(Candidate {
            prepared,
            context: None,
            restored_model_only,
        });
    }
    let action = ActionScope {
        company: claim.fence.scope.company,
        run: claim.fence.scope.run,
        execution: claim.fence.scope.execution,
    };
    if super::super::gmail_runtime::verify_agent_on(tx, action, &facts.bundle, &facts.inputs)
        .await?
    {
        let prepared = prepared.for_google_mail()?;
        let restored = restore_model_only_on(tx, claim.fence.scope, prepared.clone()).await?;
        let restored_model_only = restored.is_some();
        return Ok(Candidate {
            prepared: restored.unwrap_or(prepared),
            context: None,
            restored_model_only,
        });
    }
    let mut prepared = prepared;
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
    if context.is_none()
        && let Some(prepared) =
            restore_model_only_on(tx, claim.fence.scope, prepared.clone()).await?
    {
        return Ok(Candidate {
            prepared,
            context,
            restored_model_only: true,
        });
    }
    // Load practices read-only for every model step kind (`plan/.archive/feedback-learning` 01 C1).
    // Uses the step's actual audience boundary (`PrivateSession`/`ChildBranch` vs `Thread`)
    // without failing read-only candidate loads before `restore_on` / `audience_on` runs.
    // Raising `workflow_runs.content_level` happens only when freezing a new preparation
    // (`frozen::freeze_on` for `agent.run`, `prepare_on` for `Classify`/`Decide`).
    let read_ceiling = practice_ceiling_on(tx, claim.fence, actor, context.as_ref()).await?;
    let step_labels = match facts.kind {
        ModelStep::Classify | ModelStep::Decide => {
            let compiled_steps =
                crate::application::workflow::authoring::extract_model_step_labels_from_str(
                    facts.bundle.compiled().source(),
                );
            compiled_steps
                .get(facts.step.as_str())
                .map(|d| d.labels.clone())
        }
        ModelStep::AgentRun => None,
    };
    let practices = crate::adapters::persistence::learning::load_practices_on(
        tx,
        claim.fence.scope.company,
        crate::adapters::persistence::learning::PracticeStep {
            kind: facts.kind,
            channel_id: facts.channel_id,
            workflow_id: facts.workflow_id,
            step_key: facts.step.as_str(),
            allowed_labels: step_labels.as_ref(),
        },
        read_ceiling,
    )
    .await?;
    prepared = prepared.with_practices(practices)?;
    use crate::adapters::persistence::skill::layer_skills::{SkillStep, load_prepared_skills_on};
    let skills = load_prepared_skills_on(
        tx,
        claim.fence.scope.company,
        SkillStep {
            kind: facts.kind,
            channel_id: facts.channel_id,
            workflow_id: facts.workflow_id,
            key: facts.step.as_str(),
        },
        prepared.selection().skills(),
        read_ceiling,
    )
    .await?;
    prepared = prepared.with_skills(skills)?;
    Ok(Candidate {
        prepared,
        context,
        restored_model_only: false,
    })
}

async fn practice_ceiling_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    actor: WorkflowActor,
    context: Option<&Context>,
) -> AppResult<AccessLevel> {
    let scope = fence.scope;
    let raw_ceiling: i16 = sqlx::query_scalar(
        "SELECT knowledge_ceiling::smallint FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_optional(&mut *db)
    .await?
    .ok_or_else(missing)?;
    let ceiling = AccessLevel::try_from(raw_ceiling).map_err(|_| invalid())?;
    let destination = match context.map(|ctx| &ctx.boundary) {
        Some(AgentConversationBoundary::Thread { target, thread }) => {
            super::super::knowledge::thread_destination_level_on(
                db,
                scope.company,
                scope.run,
                *target,
                *thread,
            )
            .await?
        }
        Some(
            AgentConversationBoundary::PrivateSession { .. }
            | AgentConversationBoundary::ChildBranch { .. },
        ) => {
            super::super::knowledge::actor_level_on(db, scope.company, Some(actor.user_id()))
                .await?
        }
        None => super::super::knowledge::destination_level_on(db, scope.company, scope.run).await?,
    };
    Ok(ceiling.min(destination).min(AccessLevel::MAX))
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

pub(in crate::adapters::persistence::workflow) async fn pending_financial_model_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: crate::application::workflow::activation::ActivationRequest,
) -> AppResult<PreparedAgent> {
    let LockedAgent {
        facts, selection, ..
    } = locked_selection_on(tx, scope).await?;
    if !facts.financial_scope {
        return Err(crate::application::workflow::meta_financial::denied());
    }
    let prepared = build(selection, &facts)?;
    prepared.check_financial_projection()?;
    let prepared = restore_model_only_on(tx, scope, prepared.clone())
        .await?
        .unwrap_or(prepared);
    prepared.check_financial_projection()?;
    Ok(prepared)
}

async fn restore_model_only_on(
    db: &mut PgConnection,
    scope: crate::application::workflow::activation::ActivationRequest,
    prepared: PreparedAgent,
) -> AppResult<Option<PreparedAgent>> {
    let saved: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT workflow_prepared FROM task_harness_runs \
          WHERE company_id = $1 AND workflow_run_id = $2 \
            AND workflow_execution_id = $3 AND task_id = $4 AND meeting_erased_at IS NULL",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .fetch_optional(&mut *db)
    .await?;
    let Some(saved) = saved else {
        return Ok(None);
    };
    if saved["version"] != PREPARED_AGENT_VERSION {
        return Err(invalid());
    }
    let practices: PreparedPractices =
        serde_json::from_value(saved["practices"].clone()).map_err(|_| invalid())?;
    let skills: PreparedSkills =
        serde_json::from_value(saved["skills"].clone()).map_err(|_| invalid())?;
    let restored = prepared.with_practices(practices)?.with_skills(skills)?;
    if serde_json::to_value(&restored).map_err(|_| invalid())? != saved {
        return Err(AppError::Conflict(
            "Frozen model preparation changed".into(),
        ));
    }
    Ok(Some(restored))
}

async fn model_only_audience_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    practice_level: Option<AccessLevel>,
) -> AppResult<()> {
    let scope = fence.scope;
    let run_content: i16 = sqlx::query_scalar(
        "SELECT content_level::smallint FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_optional(&mut *db)
    .await?
    .ok_or_else(missing)?;
    let run_content = AccessLevel::try_from(run_content).map_err(|_| invalid())?;
    let content = practice_level
        .map(|level| level.max(run_content))
        .unwrap_or(run_content);
    if content == AccessLevel::PUBLIC {
        return Ok(());
    }
    let destination =
        super::super::knowledge::destination_level_on(db, scope.company, scope.run).await?;
    if destination < content {
        return Err(AppError::KnowledgeRelease {
            content,
            destination,
        });
    }
    Ok(())
}

async fn content_level_at_least_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    required: AccessLevel,
) -> AppResult<bool> {
    let current: Option<i16> = sqlx::query_scalar(
        "SELECT content_level::smallint FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(fence.scope.company.as_uuid())
    .bind(fence.scope.run.as_uuid())
    .fetch_optional(&mut *db)
    .await?;
    Ok(current.is_some_and(|level| level >= required.as_i16()))
}

#[cfg(test)]
pub(in crate::adapters::persistence::workflow) async fn proof_for_test(
    persistence: &PostgresPersistence,
    claim: &ClaimedWorkflow,
    policy: LeasePolicy,
) -> AppResult<bool> {
    let bound = WriteBound::start("agent_history.proof_test", policy);
    let mut connection = bound.acquire(persistence.pool()).await?;
    let mut tx = bound.begin(&mut connection).await?;
    let result = Box::pin(proof_on(&mut tx, claim, &bound, persistence.app_domain())).await;
    let evidence = bound.roll_back(tx, result).await?;
    Ok(matches!(evidence, Evidence::Applied(_)))
}
