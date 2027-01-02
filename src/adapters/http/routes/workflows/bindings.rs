//! Bindings and runs: a binding configured with the revision the caller saw and switched on or
//! off; runs started by key, listed, inspected, cancelled and retried.
use super::*;
use crate::adapters::persistence::workflow::meta_financial_http::{Purpose, VISIBILITY};
use crate::application::workflow::lifecycle::{
    BindingState, BindingTarget, ConfigureBinding, SetBindingActivity,
};
use crate::application::workflow::manual::{StartRun, start};
use crate::application::workflow::reads::{
    BindingSummary, PageRequest, RunFilter, RunLineage, RunSummary,
};
use crate::application::workflow::run_views::RunReadScope;
use crate::application::workflow::{
    CancelResult, CancelWorkflowRequest, IdempotencyKey, RetryResult, RetryWorkflowRequest,
    RunRevision,
};
use crate::domain::workflow::{
    BindingStateRevision, MessageTrigger, ResourceName, RunId, RuntimeResourceId, VersionId,
    WorkflowBindingId,
};
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};

fn binding_target(company_id: Uuid, actor: WorkflowActor, binding: Uuid) -> BindingTarget {
    BindingTarget {
        company: company(company_id),
        actor,
        binding: WorkflowBindingId::new(binding),
    }
}

fn state_json(state: &BindingState) -> Value {
    json!({
        "binding_id": state.configuration.id().as_uuid(),
        "state_revision": state.revision.get(),
        "configuration_revision": state.configuration.revision().get(),
        "active": state.active,
        "association": association_json(state.association),
        "escalation": state.configuration.escalation(),
    })
}

fn summary_json(binding: &BindingSummary) -> Value {
    json!({
        "binding_id": binding.binding.as_uuid(),
        "state_revision": binding.state_revision,
        "configuration_revision": binding.configuration_revision,
        "active": binding.active,
        "association": association_json(binding.association),
        "workflow_id": binding.workflow.as_uuid(),
        "version_id": binding.version.as_uuid(),
        "params": binding.params,
        "run_as": binding.run_as,
        "message_trigger": binding.message_trigger.map(MessageTrigger::as_str),
        "escalation": binding.escalation,
    })
}

/// The bindings the caller may see, a page at a time: the company's, less those on channels they
/// cannot see.
pub async fn list(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> WorkflowResult<Json<Value>> {
    let (company, actor) = (company(company_id), actor(&user)?);
    managed_listing(&engine, company, actor).await?;
    let page = engine.reads().list_bindings(company, query.page()?).await?;
    let next = page
        .more
        .then(|| page.items.last().map(|last| last.binding.as_uuid()))
        .flatten();
    let mut visibility = Visibility::new(&engine, company, actor);
    let mut visible = Vec::new();
    for binding in &page.items {
        if visibility.allows(binding.association).await? {
            visible.push(summary_json(binding));
        }
    }
    visibility.report("workflow-bindings");
    Ok(page_json(visible, next))
}

/// Whether `actor` may see a record of `association`; refusal is `false`, anything else an error.
async fn visible_to(
    engine: &WorkflowServices,
    company: CompanyId,
    actor: WorkflowActor,
    association: RelatedAssociation,
) -> AppResult<bool> {
    match authorize(engine, company, actor, association).await {
        Ok(()) => Ok(true),
        Err(AppError::NotFound(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Distinct channels one page checks past which the listing logs its working set: the evidence
/// for replacing the per-channel checks with one batch read.
const VISIBILITY_CHECKS_LOGGED: usize = 32;

/// Which stored associations the caller may see, each channel authorized once per request. A
/// stored thread association is its channel's: the `(company_id, channel_id, thread_id)` foreign
/// keys of `workflow_runs` and `workflow_bindings` already hold the thread in that channel, which
/// is all the thread check adds. So a page of mail-triggered runs, one thread each, checks each
/// channel once.
pub(super) struct Visibility<'a> {
    engine: &'a WorkflowServices,
    company: CompanyId,
    actor: WorkflowActor,
    seen: HashMap<RelatedAssociation, bool>,
}

impl<'a> Visibility<'a> {
    pub(super) fn new(
        engine: &'a WorkflowServices,
        company: CompanyId,
        actor: WorkflowActor,
    ) -> Self {
        Self {
            engine,
            company,
            actor,
            seen: HashMap::new(),
        }
    }

    pub(super) async fn allows(&mut self, association: RelatedAssociation) -> AppResult<bool> {
        let association = match association {
            RelatedAssociation::Thread { target, .. } => RelatedAssociation::inbox(target),
            other => other,
        };
        if let Some(&allowed) = self.seen.get(&association) {
            return Ok(allowed);
        }
        let allowed = visible_to(self.engine, self.company, self.actor, association).await?;
        self.seen.insert(association, allowed);
        Ok(allowed)
    }

    pub(super) fn report(&self, listing: &'static str) {
        if self.seen.len() > VISIBILITY_CHECKS_LOGGED {
            tracing::info!(
                listing,
                company_id = %self.company.as_uuid(),
                checks = self.seen.len(),
                "workflow listing visibility checks"
            );
        }
    }
}

/// Entry to bindings for anyone who manages a unit (Plan06 02A); each binding is then shown only
/// when its own association is visible to the caller ([`visible_to`]).
async fn managed_listing(
    engine: &WorkflowServices,
    company: CompanyId,
    actor: WorkflowActor,
) -> AppResult<()> {
    engine
        .authorization()
        .authorize(
            company,
            actor,
            RelatedAssociation::Company,
            WorkflowOperation::ListManaged,
        )
        .await
}

pub(super) async fn visible_binding(
    engine: &WorkflowServices,
    company: CompanyId,
    actor: WorkflowActor,
    binding: Uuid,
) -> AppResult<BindingSummary> {
    let not_found = || AppError::NotFound("Workflow binding not found".into());
    managed_listing(engine, company, actor).await?;
    let binding = engine
        .reads()
        .binding_summary(company, WorkflowBindingId::new(binding))
        .await?
        .ok_or_else(not_found)?;
    if !visible_to(engine, company, actor, binding.association).await? {
        return Err(not_found());
    }
    Ok(binding)
}

pub(super) async fn visible_google_binding(
    engine: &WorkflowServices,
    company: CompanyId,
    actor: WorkflowActor,
    binding: Uuid,
) -> AppResult<BindingSummary> {
    let missing = || AppError::NotFound("Ready Google binding not found".into());
    managed_listing(engine, company, actor).await?;
    let binding = engine
        .request_persistence()
        .ordinary_binding_summary(company, WorkflowBindingId::new(binding))
        .await?
        .ok_or_else(missing)?;
    if !visible_to(engine, company, actor, binding.association).await? {
        return Err(missing());
    }
    Ok(binding)
}

pub async fn read(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, binding)): Path<(Uuid, Uuid)>,
) -> WorkflowResult<Json<Value>> {
    let company = company(company_id);
    let actor = actor(&user)?;
    let binding = visible_binding(&engine, company, actor, binding).await?;
    let mut response = summary_json(&binding);
    if let Some(evidence) = engine
        .google_binding_evidence(company, actor, binding.binding)
        .await?
        .filter(|evidence| evidence.revision == binding.configuration_revision)
    {
        response["google_selection"] = json!(evidence);
    }
    Ok(ok(response))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigureBody {
    /// Absent creates the binding (with the id in the path); present must be its current state.
    pub expected_state_revision: Option<u64>,
    pub association: AssociationBody,
    pub version_id: Uuid,
    #[serde(default = "empty_object")]
    pub params: Value,
    #[serde(default)]
    pub resources: BTreeMap<String, Uuid>,
    /// Absent: the caller on create, the stored run-as on reconfigure. Only the owner may name
    /// somebody else (p08 D1.1).
    pub run_as: Option<Uuid>,
    pub message_trigger: Option<String>,
    pub escalation: Option<crate::application::workflow::binding::EscalationPolicy>,
}

fn empty_object() -> Value {
    json!({})
}

pub async fn configure(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, binding)): Path<(Uuid, Uuid)>,
    Json(body): Json<ConfigureBody>,
) -> WorkflowResult<Json<Value>> {
    let request = BindingRequest {
        expected_state_revision: body.expected_state_revision,
        association: body.association.into(),
        version: body.version_id,
        params: body.params,
        resources: body.resources,
        run_as: body.run_as,
        message_trigger: body.message_trigger,
        escalation: body.escalation,
    };
    let state = configure_binding(&engine, company_id, actor(&user)?, binding, request).await?;
    Ok(ok(state_json(&state)))
}

pub(super) async fn claim_meta_financial_enrollment(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Json(invite): Json<crate::application::workflow::meta_financial::EnrollmentInvite>,
) -> WorkflowResult<axum::http::StatusCode> {
    engine
        .claim_meta_financial_enrollment(company(company_id), actor(&user)?, invite)
        .await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// One binding configuration as the JSON route and the bindings tab send it.
pub(super) struct BindingRequest {
    /// Absent creates the binding; present must be its current state revision.
    pub expected_state_revision: Option<u64>,
    pub association: RelatedAssociation,
    pub version: Uuid,
    pub params: Value,
    pub resources: BTreeMap<String, Uuid>,
    pub run_as: Option<Uuid>,
    pub message_trigger: Option<String>,
    pub escalation: Option<crate::application::workflow::binding::EscalationPolicy>,
}

/// Configure (or create) `binding` through the binding command, which authorizes, checks the
/// revision, validates the params and checks readiness.
pub(super) async fn configure_binding(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    binding: Uuid,
    request: BindingRequest,
) -> WorkflowResult<BindingState> {
    let resources = request
        .resources
        .iter()
        .map(|(slot, resource)| {
            Ok((
                ResourceName::parse(slot)
                    .map_err(|_| AppError::BadRequest(format!("'{slot}' is not a slot name")))?,
                RuntimeResourceId::new(*resource),
            ))
        })
        .collect::<AppResult<BTreeMap<_, _>>>()?;
    Ok(engine
        .bindings()
        .configure(ConfigureBinding {
            escalation: request.escalation,
            target: binding_target(company_id, actor, binding),
            expected: request
                .expected_state_revision
                .map(|value| revision(value, BindingStateRevision::new))
                .transpose()?,
            association: request.association,
            version: VersionId::new(request.version),
            params: request.params,
            resources,
            run_as: request
                .run_as
                .map(WorkflowActor::authenticated)
                .transpose()?,
            message_trigger: request
                .message_trigger
                .map(|trigger| {
                    trigger.parse::<MessageTrigger>().map_err(|_| {
                        AppError::BadRequest(format!("'{trigger}' is not a message trigger"))
                    })
                })
                .transpose()?,
        })
        .await?)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityBody {
    pub expected_state_revision: u64,
}

async fn set_activity(
    engine: &WorkflowServices,
    user: &AuthenticatedUser,
    company_id: Uuid,
    binding: Uuid,
    body: ActivityBody,
    active: bool,
) -> WorkflowResult<Json<Value>> {
    let state = set_binding_activity(
        engine,
        company_id,
        actor(user)?,
        binding,
        body.expected_state_revision,
        active,
    )
    .await?;
    Ok(ok(state_json(&state)))
}

/// Activate (readiness checked again) or deactivate `binding` at the state revision seen.
pub(super) async fn set_binding_activity(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    binding: Uuid,
    expected_state_revision: u64,
    active: bool,
) -> WorkflowResult<BindingState> {
    let request = SetBindingActivity {
        target: binding_target(company_id, actor, binding),
        expected: revision(expected_state_revision, BindingStateRevision::new)?,
    };
    let bindings = engine.bindings();
    Ok(if active {
        bindings.activate(request).await?
    } else {
        bindings.deactivate(request).await?
    })
}

pub async fn activate(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, binding)): Path<(Uuid, Uuid)>,
    Json(body): Json<ActivityBody>,
) -> WorkflowResult<Json<Value>> {
    set_activity(&engine, &user, company_id, binding, body, true).await
}

pub async fn deactivate(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, binding)): Path<(Uuid, Uuid)>,
    Json(body): Json<ActivityBody>,
) -> WorkflowResult<Json<Value>> {
    set_activity(&engine, &user, company_id, binding, body, false).await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartBody {
    pub selection: Option<crate::application::workflow::google_selection::GoogleSelection>,
    pub expected_binding_revision: Option<u64>,
    pub input: Value,
    /// A retry with the key returns its run; the key with a different start is a conflict.
    pub command_key: String,
    /// Within the binding's association; absent is the binding's own.
    pub association: Option<AssociationBody>,
    /// The top-level run this start reruns.
    pub rerun_of: Option<Uuid>,
    pub history_session:
        Option<crate::application::workflow::agent_history::AgentHistorySessionRef>,
}

/// 201 with the new run, or 200 with the run a retry of the key already started.
pub async fn start_run(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, binding)): Path<(Uuid, Uuid)>,
    Json(body): Json<StartBody>,
) -> WorkflowResult<(StatusCode, Json<Value>)> {
    let (run, replayed) = start_command(
        &engine,
        company_id,
        actor(&user)?,
        binding,
        StartDetails {
            selection: body.selection,
            expected_binding_revision: body.expected_binding_revision,
            association: body.association.map(Into::into),
            input: body.input,
            key: body.command_key,
            rerun_of: body.rerun_of,
            history_session: body.history_session,
        },
    )
    .await?;
    let status = if replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        ok(json!({"run_id": run.as_uuid(), "replayed": replayed})),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MetaReviewRerunBody {
    assembly_execution_id: Uuid,
    command_key: String,
}

pub(super) async fn retry_meta_review(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, run_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<MetaReviewRerunBody>,
) -> WorkflowResult<(StatusCode, Json<Value>)> {
    use crate::adapters::persistence::workflow::admission_binding::RunRerunSurface;
    let scope = RunReadScope {
        company: company(company_id),
        viewer: actor(&user)?,
        run: RunId::new(run_id),
    };
    let assembly = crate::domain::workflow::ExecutionId::new(body.assembly_execution_id);
    let protected = super::protect_rerun(
        &engine,
        scope,
        &body.command_key,
        RunRerunSurface::SavedReview(assembly),
    )
    .await?;
    let result = protected
        .engine
        .service()
        .retry_meta_review(crate::application::workflow::meta_review::ReviewRerun {
            company: scope.company,
            actor: scope.viewer,
            original: scope.run,
            assembly,
            key: body.command_key,
        })
        .await;
    let closed = protected.finish().await;
    let (result, digest) = result?;
    closed?;
    let status = if result.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        ok(
            json!({"run_id":result.run.as_uuid(),"assembly_digest":digest,"replayed":result.replayed}),
        ),
    ))
}

pub(super) struct StartDetails {
    pub selection: Option<crate::application::workflow::google_selection::GoogleSelection>,
    pub expected_binding_revision: Option<u64>,
    pub association: Option<RelatedAssociation>,
    pub input: Value,
    pub key: String,
    pub rerun_of: Option<Uuid>,
    pub history_session:
        Option<crate::application::workflow::agent_history::AgentHistorySessionRef>,
}

/// Start a run of `binding` (in its own association unless one is named) under `key`; a
/// `rerun_of` names the top-level run this one reruns. The run and whether the key replayed.
pub(super) async fn start_command(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    binding: Uuid,
    details: StartDetails,
) -> WorkflowResult<(RunId, bool)> {
    let request = start_request(engine, company_id, actor, binding, details).await?;
    let started = start(&engine.service(), request).await?;
    engine.wake_workers();
    Ok((started.run, started.replayed))
}

pub(super) async fn recover_rerun(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    binding: Uuid,
    details: StartDetails,
) -> WorkflowResult<Option<RunId>> {
    let request = start_request(engine, company_id, actor, binding, details).await?;
    let saved = engine.service().recover_rerun(request).await?;
    if saved.is_some() {
        engine.wake_workers();
    }
    Ok(saved)
}

async fn start_request(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    binding: Uuid,
    details: StartDetails,
) -> WorkflowResult<StartRun> {
    let company = company(company_id);
    let association = match details.association {
        Some(association) => association,
        None if details.selection.is_some() => {
            return Err(AppError::Conflict(
                "Choose the displayed binding association again".into(),
            )
            .into());
        }
        None => {
            managed_listing(engine, company, actor).await?;
            let association =
                crate::adapters::persistence::workflow::admission_binding::binding_association(
                    engine.request_persistence(),
                    company,
                    WorkflowBindingId::new(binding),
                )
                .await?;
            if !visible_to(engine, company, actor, association).await? {
                return Err(AppError::NotFound("Workflow binding not found".into()).into());
            }
            association
        }
    };
    Ok(StartRun {
        selection: details.selection,
        expected_binding_revision: details
            .expected_binding_revision
            .map(|value| revision(value, crate::domain::workflow::BindingRevision::new))
            .transpose()?,
        history_session: details.history_session,
        company_id: company,
        actor,
        binding_id: WorkflowBindingId::new(binding),
        association,
        input: details.input,
        idempotency_key: details.key,
        rerun_of: details.rerun_of.map(RunId::new),
    })
}

pub(super) fn run_json(run: &RunSummary) -> Value {
    json!({
        "run_id": run.run.as_uuid(),
        "binding_id": run.binding.as_uuid(),
        "workflow_id": run.workflow.as_uuid(),
        "version_id": run.version.as_uuid(),
        "association": association_json(run.association),
        "state": run.state,
        "waiting_reason": run.waiting_reason,
        "revision": run.revision,
        "actor": run.actor,
        // WF-C002: a runtime child carries its parent's binding; the list labels it.
        "parent_run_id": run.parent.map(|parent| parent.as_uuid()),
        "rerun_of": run.rerun_of.map(|run| run.as_uuid()),
        "created_at": run.created_at,
        "deadline": run.deadline,
        "finished_at": run.finished_at,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunsQuery {
    pub binding_id: Option<Uuid>,
    /// Runs of this workflow of the company, any version; another company's is not found.
    pub workflow_id: Option<Uuid>,
    pub state: Option<String>,
    /// Runs of versions that use this agent of the company — including branches a run never
    /// took — not the agents a run actually called (see [`RunFilter::agent`]). Another
    /// company's agent, or one deleted, is not found.
    pub agent_id: Option<Uuid>,
    /// `top_level` leaves out child runs (the board's view); absent or `any` lists every run.
    pub lineage: Option<RunLineage>,
    /// The id of the last run of the previous page.
    pub after: Option<Uuid>,
    pub limit: Option<i64>,
}

/// `agent` when it is an agent of `company`; another company's, or a deleted one, is not found
/// rather than an empty listing.
pub(super) async fn company_agent(
    engine: &WorkflowServices,
    company: CompanyId,
    agent: Uuid,
) -> AppResult<Uuid> {
    engine
        .authoring_reads()
        .agent_tool_grants(company, agent)
        .await?
        .map(|_| agent)
        .ok_or_else(|| AppError::NotFound("Agent not found".into()))
}

/// `workflow` when it is a workflow of `company`; another company's, or none, is not found rather
/// than an empty listing.
pub(super) async fn company_workflow(
    engine: &WorkflowServices,
    company: CompanyId,
    workflow: Uuid,
) -> AppResult<crate::domain::workflow::WorkflowId> {
    let workflow = crate::domain::workflow::WorkflowId::new(workflow);
    engine
        .reads()
        .definition(company, workflow)
        .await?
        .map(|_| workflow)
        .ok_or_else(|| AppError::NotFound("Workflow not found".into()))
}

/// The newest runs the caller may see, a page at a time, children labelled with their parent;
/// `agent_id` keeps those of versions that use that agent of the company ("uses", not "ran").
pub async fn runs(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Query(query): Query<RunsQuery>,
) -> WorkflowResult<Json<Value>> {
    let (company, actor) = (company(company_id), actor(&user)?);
    authorize(&engine, company, actor, RelatedAssociation::Company).await?;
    let agent = match query.agent_id {
        Some(agent) => Some(company_agent(&engine, company, agent).await?),
        None => None,
    };
    let workflow = match query.workflow_id {
        Some(workflow) => Some(company_workflow(&engine, company, workflow).await?),
        None => None,
    };
    let filter = RunFilter {
        goal: None,
        binding: query.binding_id.map(WorkflowBindingId::new),
        workflow,
        state: query.state,
        agent,
        lineage: query.lineage.unwrap_or_default(),
        department: None,
        channels: None,
        open: false,
        finished_since: None,
    };
    let page = engine
        .reads()
        .list_runs(
            company,
            &filter,
            PageRequest::new(query.after, query.limit)?,
        )
        .await?;
    let next = page
        .more
        .then(|| page.items.last().map(|last| last.run.as_uuid()))
        .flatten();
    let mut visibility = Visibility::new(&engine, company, actor);
    let mut visible = Vec::new();
    for run in &page.items {
        if visibility.allows(run.association).await? {
            visible.push(run_json(run));
        }
    }
    visibility.report("workflow-runs");
    Ok(page_json(visible, next))
}

pub async fn run(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, run)): Path<(Uuid, Uuid)>,
) -> WorkflowResult<Json<Value>> {
    let scope = RunReadScope {
        company: company(company_id),
        run: RunId::new(run),
        viewer: actor(&user)?,
    };
    authorize(
        &engine,
        scope.company,
        scope.viewer,
        RelatedAssociation::Company,
    )
    .await?;
    let scoped = protect_read(&engine, scope, "json-run", &[], &VISIBILITY).await?;
    let result = run_result(&scoped.engine, scope).await;
    let closed = scoped.finish().await;
    let result = result?;
    closed?;
    Ok(result)
}

async fn run_result(engine: &Engine, scope: RunReadScope) -> WorkflowResult<Json<Value>> {
    let not_found = || AppError::NotFound("Workflow run not found".into());
    engine
        .request_persistence()
        .protected_run_visibility(scope, Purpose::VisibilityBefore)
        .await?
        .ok_or_else(not_found)?;
    let mut detail = engine
        .reads()
        .run_detail(scope.company, scope.run)
        .await?
        .ok_or_else(not_found)?;
    if !visible_to(
        engine,
        scope.company,
        scope.viewer,
        detail.summary.association,
    )
    .await?
    {
        return Err(not_found().into());
    }
    let visibility = engine
        .request_persistence()
        .protected_run_visibility(scope, Purpose::VisibilityAfter)
        .await?
        .ok_or_else(not_found)?;
    detail.project(visibility);
    let mut body = run_detail_json(&detail);
    body["payload_restricted"] = json!(!visibility.is_visible());
    Ok(ok(body))
}

fn run_detail_json(detail: &crate::application::workflow::reads::RunDetail) -> Value {
    let mut body = run_json(&detail.summary);
    body["executions"] = json!(
        detail
            .executions
            .iter()
            .map(|execution| json!({
                "execution_id": execution.execution,
                "step": execution.step,
                "activation": execution.activation,
                "activated_at": execution.activated_at,
                "completed_at": execution.completed_at,
                "route": execution.route,
            }))
            .collect::<Vec<_>>()
    );
    body["actions"] = json!(
        detail
            .actions
            .iter()
            .map(|action| json!({
                "marker_id": action.marker,
                "execution_id": action.execution,
                "invocation_id": action.invocation,
                "argument_digest": action.argument_digest,
                "provider_key": action.provider_key,
                "effect_kind": action.effect_kind,
                "attempt_number": action.attempt,
                "created_at": action.created_at,
                "has_receipt": action.has_receipt,
                "evidence_conflict": action.evidence_conflict,
                "reconcilable": action.reconcilable(&detail.summary),
                "destinations": action.destinations.iter().map(|destination| json!({
                    "ordinal": destination.ordinal,
                    "delivery_id": destination.delivery,
                    "status": destination.status,
                    "parts": destination.parts,
                    "reconcilable": destination.reconcilable(),
                })).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>()
    );
    body["actions_truncated"] = json!(detail.actions_truncated);
    body["executions_truncated"] = json!(detail.executions_truncated);
    body["waits_truncated"] = json!(detail.waits_truncated);
    body["waits"] = json!(
        detail
            .waits
            .iter()
            .map(|wait| json!({
                "wait_id": wait.wait,
                "execution_id": wait.execution,
                "reason": wait.reason,
                "state": wait.state,
                "deadline": wait.deadline,
                "decision_id": wait.decision,
                "child_run_id": wait.child_run.map(|run| run.as_uuid()),
            }))
            .collect::<Vec<_>>()
    );
    body
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlBody {
    pub expected_revision: u64,
    pub command_key: String,
}

fn run_conflict(current: RunRevision) -> WorkflowError {
    AppError::Conflict(format!(
        "The run changed; its current revision is {}",
        current.0
    ))
    .into()
}

/// A top-level run the caller may see. A runtime child is controlled through its root (WF-C002):
/// cancelling the root cancels its children, and a child is never retried on its own. The run is
/// authorized before its parent is told, so the refusal discloses nothing to a caller who cannot
/// see the run. The engine's own child controls (a parent's cancellation cascading to its
/// children, `cancel_tree_on`) are persistence transitions that never come through this route.
/// The rule lives here because these routes are the only production caller of the service's
/// cancel and retry; a later ingress that calls the service must apply it too.
pub(super) async fn controllable_run(
    engine: &WorkflowServices,
    company: CompanyId,
    actor: WorkflowActor,
    run: Uuid,
) -> AppResult<()> {
    let not_found = || AppError::NotFound("Workflow run not found".into());
    engine
        .authorization()
        .authorize(
            company,
            actor,
            RelatedAssociation::Company,
            WorkflowOperation::ListManaged,
        )
        .await
        .map_err(|error| match error {
            AppError::NotFound(_) => not_found(),
            other => other,
        })?;
    engine
        .request_persistence()
        .protected_run_visibility(
            RunReadScope {
                company,
                run: RunId::new(run),
                viewer: actor,
            },
            Purpose::Control,
        )
        .await?
        .ok_or_else(not_found)?;
    let summary = engine
        .reads()
        .run_summary(company, RunId::new(run))
        .await?
        .ok_or_else(not_found)?;
    engine
        .authorization()
        .authorize(
            company,
            actor,
            summary.association,
            WorkflowOperation::Cancel,
        )
        .await
        .map_err(|error| match error {
            AppError::NotFound(_) => not_found(),
            other => other,
        })?;
    match summary.parent {
        Some(parent) => Err(AppError::Conflict(format!(
            "A child run is controlled through its parent run {}",
            parent.as_uuid()
        ))),
        None => Ok(()),
    }
}

pub async fn cancel(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, run)): Path<(Uuid, Uuid)>,
    Json(body): Json<ControlBody>,
) -> WorkflowResult<Json<Value>> {
    let viewer = actor(&user)?;
    let scope = RunReadScope {
        company: company(company_id),
        viewer,
        run: RunId::new(run),
    };
    let protected = protect_read(
        &engine,
        scope,
        "json-run-cancel",
        body.command_key.as_bytes(),
        &[Purpose::Control],
    )
    .await?;
    let revision = cancel_command(
        &protected.engine,
        company_id,
        viewer,
        run,
        body.expected_revision,
        &body.command_key,
    )
    .await;
    let closed = protected.finish().await;
    let revision = revision?;
    closed?;
    Ok(ok(json!({"run_id": run, "revision": revision})))
}

/// Cancel a top-level run at the revision seen; the run's revision after it.
pub(super) async fn cancel_command(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    run: Uuid,
    expected_revision: u64,
    key: &str,
) -> WorkflowResult<u64> {
    controllable_run(engine, company(company_id), actor, run).await?;
    let result = engine
        .service()
        .cancel(CancelWorkflowRequest {
            expected_revision: RunRevision(expected_revision),
            command_key: IdempotencyKey::parse(key)?,
            company_id: company(company_id),
            actor,
            run_id: RunId::new(run),
        })
        .await?;
    match result {
        CancelResult::Applied { revision }
        | CancelResult::AlreadyTerminalOrApplied { revision } => Ok(revision.0),
        CancelResult::RevisionConflict { current_revision } => Err(run_conflict(current_revision)),
        CancelResult::NotFound => Err(AppError::NotFound("Workflow run not found".into()).into()),
    }
}

pub async fn retry(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, run)): Path<(Uuid, Uuid)>,
    Json(body): Json<ControlBody>,
) -> WorkflowResult<Json<Value>> {
    let viewer = actor(&user)?;
    let scope = RunReadScope {
        company: company(company_id),
        viewer,
        run: RunId::new(run),
    };
    let protected = protect_read(
        &engine,
        scope,
        "json-run-retry",
        body.command_key.as_bytes(),
        &[Purpose::Control],
    )
    .await?;
    let revision = retry_command(
        &protected.engine,
        company_id,
        viewer,
        run,
        body.expected_revision,
        &body.command_key,
    )
    .await;
    let closed = protected.finish().await;
    let revision = revision?;
    closed?;
    Ok(ok(json!({"run_id": run, "revision": revision})))
}

/// Retry a failed top-level run whose failed step is safe to repeat; the run's revision after.
pub(super) async fn retry_command(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    run: Uuid,
    expected_revision: u64,
    key: &str,
) -> WorkflowResult<u64> {
    controllable_run(engine, company(company_id), actor, run).await?;
    let result = engine
        .service()
        .retry(RetryWorkflowRequest {
            company_id: company(company_id),
            actor,
            run_id: RunId::new(run),
            expected_revision: RunRevision(expected_revision),
            command_key: IdempotencyKey::parse(key)?,
        })
        .await?;
    match result {
        RetryResult::Applied { revision } => {
            engine.wake_workers();
            Ok(revision.0)
        }
        // Unsafe covers every run retry may not resume: one that has not failed, a parent failed
        // by its child, and a failed step whose repeat is not known to be safe.
        RetryResult::Unsafe { revision } => Err(AppError::Conflict(format!(
            "This run cannot be retried: only a failed run whose failed step is safe to repeat \
             can be (revision {})",
            revision.0
        ))
        .into()),
        RetryResult::RevisionConflict { current_revision } => Err(run_conflict(current_revision)),
        RetryResult::NotFound => Err(AppError::NotFound("Workflow run not found".into()).into()),
    }
}

pub async fn read_meeting_trigger(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, binding)): Path<(Uuid, Uuid)>,
) -> WorkflowResult<Json<Value>> {
    let (revision, enabled) = engine
        .meeting_trigger_configuration(
            company(company_id),
            actor(&user)?,
            WorkflowBindingId::new(binding),
        )
        .await?;
    Ok(ok(
        json!({"trigger_kind":"meeting.completed","revision":revision,"enabled":enabled}),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeetingTriggerBody {
    expected_revision: i64,
    enabled: bool,
}

pub async fn set_meeting_trigger(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, binding)): Path<(Uuid, Uuid)>,
    axum::Json(body): axum::Json<MeetingTriggerBody>,
) -> WorkflowResult<Json<Value>> {
    let (revision, enabled) = engine
        .set_meeting_trigger(
            company(company_id),
            actor(&user)?,
            WorkflowBindingId::new(binding),
            body.expected_revision,
            body.enabled,
        )
        .await?;
    Ok(ok(
        json!({"trigger_kind":"meeting.completed","revision":revision,"enabled":enabled}),
    ))
}
