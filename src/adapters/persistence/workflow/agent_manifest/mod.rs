//! Admission captures one closed identity graph; reconstruction never selects latest.
use super::*;
use crate::application::agent::dependency::{DependencyNode as Node, DependencyWalker};
use crate::application::agent::{
    AgentPublicationScope, AgentRevisionSelection, DependencyManifest, MAX_AGENT_DEPENDENCIES,
    WorkflowVersionSelection,
};
use crate::entities::agent_capability::{AgentId, AgentRevisionId, DependencyManifestId};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

mod capture;
mod roles;
mod storage;
pub(super) use roles::{
    notification_department_recipients_on, notification_recipients_on, resolve_people_on,
};
#[cfg(test)]
#[path = "capture_tests.rs"]
mod tests;
pub(super) use storage::{
    agent_for_step_on, attach_child_on, execution_selection_on, execution_selection_with_locks_on,
    persist_on, selected_on, workflow_bundle_on,
};

struct Closure {
    direct_message_target: Option<Uuid>,
    company: CompanyId,
    actor: WorkflowActor,
    resources: BTreeMap<crate::domain::workflow::ResourceName, RuntimeResourceId>,
    root_version: VersionId,
    params: serde_json::Value,
    agents: BTreeMap<AgentId, AgentRevisionId>,
    workflows: BTreeMap<VersionId, WorkflowId>,
    deadline: Instant,
    association: RelatedAssociation,
    context_department_id: Option<crate::entities::department::DepartmentId>,
    room: Option<RoomCapture>,
    role_facts: Option<roles::RoleFacts>,
    roles: BTreeMap<roles::RoleCaptureKey, roles::RoleCapture>,
}

fn refused() -> AppError {
    AppError::BadRequest(
        "Agent dependency graph is unavailable, cyclic or exceeds its limits".into(),
    )
}

fn check_selection_bound(count: usize) -> AppResult<()> {
    if count > MAX_AGENT_DEPENDENCIES {
        return Err(AppError::BadRequest(format!(
            "A run may select at most {MAX_AGENT_DEPENDENCIES} agent and workflow definitions"
        )));
    }
    Ok(())
}

/// What one dependency capture selects for: the run that will own the manifest, the actor
/// whose grants the walk checks, and the binding and association it starts from. Admission and
/// a channel-call child (agent-workflow-call AWC-P02-D1 D3) share it.
#[derive(Clone, Copy)]
pub(in crate::adapters::persistence::workflow) struct CaptureScope<'a> {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub binding: &'a crate::application::workflow::binding::ConfiguredBinding,
    pub association: RelatedAssociation,
    pub scope_root: RunId,
    pub direct_message_target: Option<Uuid>,
    pub room: Option<RoomCapture>,
}

/// A capture under a room discussion (09R-P04-D1 D1.2, D1.6). `Turn` is a room turn's own admission:
/// its unit is the room's, which must also reach every agent resource. `UnderRoot` is any other
/// capture whose root is a room turn (a `channel.call` child), judged in its own unit. Both refuse
/// steps that cannot be held to the discussion's token allowance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::adapters::persistence::workflow) enum RoomCapture {
    Turn,
    UnderRoot,
}

/// `UnderRoot` when the run's root is a room turn.
pub(in crate::adapters::persistence::workflow) async fn room_under_root_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<Option<RoomCapture>> {
    let discussion: Option<Uuid> = sqlx::query_scalar("SELECT room_discussion_of_run($1, $2)")
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(db)
        .await?;
    Ok(discussion.map(|_| RoomCapture::UnderRoot))
}

impl<'a> CaptureScope<'a> {
    pub(in crate::adapters::persistence::workflow) fn admission(
        command: &'a PreparedAdmission,
    ) -> Self {
        Self {
            company: command.company_id(),
            actor: command.actor(),
            binding: command.binding(),
            association: command.association(),
            scope_root: command.proposed_run_id(),
            // admission_source::message checks the actual author, independently of run_as.
            direct_message_target: match (command.admission_claim(), command.trigger().source()) {
                (
                    Some(crate::application::workflow::AdmissionClaim::Message(_)),
                    TriggerSource::Message { .. },
                ) => command
                    .association()
                    .target()
                    .and_then(|target| target.principal_id())
                    .map(|id| id.as_uuid()),
                _ => None,
            },
            room: matches!(
                command.admission_claim(),
                Some(crate::application::workflow::AdmissionClaim::RoomTurn(_))
            )
            .then_some(RoomCapture::Turn),
        }
    }
}

/// The caller already owns the company serialization lock. No network work runs here.
pub(in crate::adapters::persistence::workflow) async fn capture_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: CaptureScope<'_>,
) -> AppResult<DependencyManifest> {
    let definition = scope.binding.bundle().compiled().graph().definition();
    let mut closure = Closure {
        direct_message_target: scope.direct_message_target,
        company: scope.company,
        actor: scope.actor,
        resources: scope.binding.resources().clone(),
        root_version: definition.version_id,
        params: scope.binding.params().clone(),
        agents: BTreeMap::new(),
        workflows: BTreeMap::new(),
        deadline: Instant::now() + Duration::from_secs(5),
        association: scope.association,
        context_department_id: None,
        room: scope.room,
        role_facts: None,
        roles: BTreeMap::new(),
    };
    sqlx::query("SELECT set_config('lock_timeout','1000ms',true),set_config('statement_timeout','5000ms',true)")
        .execute(&mut **tx).await?;
    let (roles, role_context_department_id) = tokio::time::timeout(
        Duration::from_secs(5),
        // Keep the bounded graph/capture query futures off the admission poll stack.
        Box::pin(async {
            let context = context_department_on(tx, scope).await?;
            closure.context_department_id = context;
            closure
                .walk(
                    tx,
                    Node::Workflow(definition.workflow_id, definition.version_id),
                )
                .await?;
            let roles = closure.finish_roles_on(tx).await?;
            Ok::<_, AppError>((roles, context))
        }),
    )
    .await
    .map_err(|_| AppError::Timeout("Agent dependency capture exceeded five seconds".into()))??;
    let manifest = DependencyManifest {
        role_context_department_id,
        company_id: closure.company,
        root_run_id: scope.scope_root,
        agents: closure
            .agents
            .into_iter()
            .map(|(agent_id, revision_id)| AgentRevisionSelection {
                agent_id,
                revision_id,
            })
            .collect(),
        workflows: closure
            .workflows
            .into_iter()
            .map(|(version_id, workflow_id)| WorkflowVersionSelection {
                workflow_id,
                version_id,
            })
            .collect(),
        roles,
    };
    manifest.canonical_content()?;
    Ok(manifest)
}

async fn context_department_on(
    tx: &mut PgConnection,
    scope: CaptureScope<'_>,
) -> AppResult<Option<crate::entities::department::DepartmentId>> {
    Ok(
        super::role_binding::context_on(tx, scope.company, scope.association)
            .await?
            .ok(),
    )
}

impl Closure {
    fn within_bound(&self) -> AppResult<()> {
        check_selection_bound(self.agents.len() + self.workflows.len())?;
        if Instant::now() >= self.deadline {
            return Err(AppError::Timeout(
                "Agent dependency capture exceeded five seconds".into(),
            ));
        }
        Ok(())
    }

    fn check_node_capacity(&self, node: Node) -> AppResult<()> {
        let selected = match node {
            Node::Workflow(_, version) => self.workflows.contains_key(&version),
            Node::Agent(agent, _) => self.agents.contains_key(&agent),
        };
        check_selection_bound(self.agents.len() + self.workflows.len() + usize::from(!selected))
    }

    async fn walk(&mut self, tx: &mut Transaction<'_, Postgres>, root: Node) -> AppResult<()> {
        let mut walker = DependencyWalker::new(root);
        while let Some(node) = walker.next()? {
            self.within_bound()?;
            let children = self.edges_on(tx, node).await?;
            walker.supply(node, children)?;
        }
        self.within_bound()
    }

    async fn edges_on(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        node: Node,
    ) -> AppResult<Vec<Node>> {
        // Refuse a new selection before map insertion or an active-pointer lookup.
        // Different use views of a selected agent do not consume another selection.
        self.check_node_capacity(node)?;
        let children = match node {
            Node::Workflow(workflow, version) => self.workflow_edges(tx, workflow, version).await?,
            Node::Agent(agent, mode) => self
                .agent_edges(tx, agent, mode)
                .await
                .map_err(|error| self.role_agent_error(agent, error))?,
        };
        self.within_bound()?;
        Ok(children)
    }
}

/// Walks one workflow's edges as a capture under `room` would (09R-P04-D1 D1.6 test seam).
#[cfg(test)]
pub(in crate::adapters::persistence::workflow) async fn workflow_edges_for_test(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    room: Option<RoomCapture>,
    workflow: WorkflowId,
    version: VersionId,
) -> AppResult<()> {
    let mut closure = Closure {
        company,
        actor,
        resources: BTreeMap::new(),
        root_version: version,
        params: serde_json::Value::Null,
        agents: BTreeMap::new(),
        workflows: BTreeMap::new(),
        deadline: Instant::now() + Duration::from_secs(5),
        direct_message_target: None,
        association: RelatedAssociation::Company,
        context_department_id: None,
        room,
        role_facts: None,
        roles: BTreeMap::new(),
    };
    closure
        .workflow_edges(tx, workflow, version)
        .await
        .map(|_| ())
}
