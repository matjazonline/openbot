//! Exact setup pins and their bounded dependency order. Workflow and version IDs from this
//! projection are logical keys. Only the creating installer maps a key into database identity.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::workflow::workflow_tools::register_setup_workflow_tool_on,
    app_error::AppResult,
    application::workflow::{WorkflowActor, tools::WorkflowToolWrite},
    domain::workflow::{CompanyId, TypeName, VersionId, WorkflowId},
    entities::{department::DepartmentId, transport::PrincipalId},
};

use super::document;

const MAX_GRAPH_VERTICES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pin {
    pub workflow: WorkflowId,
    pub version: VersionId,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct WorkflowSelection {
    pub name: TypeName,
    pub(super) pin: Pin,
    pub params: serde_json::Value,
    reviewer_paths: BTreeSet<String>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Vertex {
    Workflow(Pin),
    ActiveAgent(String),
}

/// The adapter owns reads and writes for both vertex kinds. This ordering is a planning check
/// over already-validated edges, before any grant installation. Stable order matters because a
/// version history can otherwise change its latest publication on replay.
pub(super) fn dependency_order(
    mut graph: BTreeMap<Vertex, BTreeSet<Vertex>>,
) -> AppResult<Vec<Vertex>> {
    if graph.len() > MAX_GRAPH_VERTICES {
        return Err(document::bound(
            "setup dependency vertices",
            MAX_GRAPH_VERTICES,
        ));
    }
    if graph
        .values()
        .flatten()
        .any(|reference| !graph.contains_key(reference))
    {
        return Err(document::invalid(
            "a required setup dependency is outside the graph",
        ));
    }
    let mut result = Vec::with_capacity(graph.len());
    while !graph.is_empty() {
        let next = graph
            .iter()
            .find_map(|(vertex, dependencies)| dependencies.is_empty().then_some(vertex.clone()))
            .ok_or_else(|| {
                document::invalid("the setup contains an executable dependency cycle")
            })?;
        graph.remove(&next);
        for dependencies in graph.values_mut() {
            dependencies.remove(&next);
        }
        result.push(next);
    }
    Ok(result)
}

/// A registration write can be requested only after this installer binds it to the exact
/// local version and owning unit in the stage it is executing.
pub(in crate::adapters::persistence) struct SetupToolSelection<'a> {
    company: CompanyId,
    creator: WorkflowActor,
    unit: DepartmentId,
    mapped: Pin,
    selection: &'a WorkflowSelection,
    installed_params: serde_json::Value,
    expected: Option<i64>,
}

impl SetupToolSelection<'_> {
    pub(in crate::adapters::persistence) fn command(
        &self,
    ) -> (CompanyId, WorkflowActor, DepartmentId, WorkflowToolWrite) {
        (
            self.company,
            self.creator,
            self.unit,
            WorkflowToolWrite {
                name: self.selection.name.clone(),
                workflow: self.mapped.workflow,
                version: self.mapped.version,
                params: self.installed_params.clone(),
                expected: self.expected,
            },
        )
    }
}

pub(in crate::adapters::persistence::blueprint_apply) async fn replay_selection_on(
    tx: &mut Transaction<'_, Postgres>,
    setup: &super::ApplySetup<'_>,
    company: CompanyId,
    actor: WorkflowActor,
    selection: &WorkflowSelection,
) -> AppResult<crate::application::workflow::tools::WorkflowToolRegistration> {
    let (workflow,version,unit):(Uuid,Uuid,Uuid)=sqlx::query_as(
        "SELECT mapping.workflow_id,mapping.version_id,definition.managing_department_id
         FROM sandbox_setup_workflow_versions AS mapping
         JOIN sandbox_setup_workflows AS logical ON (logical.company_id,logical.workflow_id)=(mapping.company_id,mapping.workflow_id)
         JOIN workflow_definitions AS definition ON (definition.company_id,definition.id)=(mapping.company_id,mapping.workflow_id)
         WHERE mapping.company_id=$1 AND logical.logical_workflow_id=$2 AND mapping.logical_version_id=$3",
    ).bind(company.as_uuid()).bind(selection.pin.workflow.as_uuid()).bind(selection.pin.version.as_uuid())
        .fetch_optional(&mut **tx).await?.ok_or_else(||document::invalid("a workflow tool pin has no published setup version"))?;
    let mapped = Pin::new(workflow, version);
    let mut installed_params = selection.params.clone();
    super::responders::map_reviewers(&mut installed_params, &selection.reviewer_paths, |id| {
        setup
            .people
            .get(&PrincipalId::new(id))
            .map(|principal| principal.as_uuid())
            .ok_or_else(|| {
                document::invalid("a workflow tool reviewer has no eligible local stand-in")
            })
    })?;
    let current = crate::adapters::persistence::workflow::workflow_tools::setup_registration_on(
        tx,
        company,
        &selection.name,
        true,
    )
    .await?;
    if let Some(current) = &current
        && current.workflow == mapped.workflow
        && current.version == mapped.version
        && current.params == installed_params
    {
        return Ok(current.clone());
    }
    let command = SetupToolSelection {
        company,
        creator: actor,
        unit: DepartmentId::new(unit),
        mapped,
        selection,
        installed_params,
        expected: current.map(|registration| registration.revision),
    };
    let reissued = register_setup_workflow_tool_on(tx, setup.authority, &command).await?;
    if reissued.name != selection.name
        || reissued.workflow != mapped.workflow
        || reissued.version != mapped.version
        || reissued.params != command.installed_params
    {
        return Err(document::invalid(
            "a reproduced workflow registration differs from the checked selection",
        ));
    }
    Ok(reissued)
}

pub(super) async fn captured_selection(
    db: &mut PgConnection,
    company: CompanyId,
    name: TypeName,
    physical: Pin,
    logical: Pin,
    mut params: serde_json::Value,
    local: bool,
) -> AppResult<WorkflowSelection> {
    let bundle = crate::adapters::persistence::workflow::selectable_version_on(
        db,
        company,
        physical.version,
    )
    .await?
    .filter(|bundle| bundle.compiled().graph().definition().workflow_id == physical.workflow)
    .ok_or_else(|| {
        document::invalid("a workflow tool selection has no scoped published version")
    })?;
    let reviewer_paths =
        super::responders::reviewer_parameter_paths(bundle.compiled().graph().definition());
    if local && !reviewer_paths.is_empty() {
        let local_to_original = reviewer_origins_on(db, company).await?;
        super::responders::map_reviewers(&mut params, &reviewer_paths, |id| {
            local_to_original.get(&id).copied().ok_or_else(|| {
                document::invalid("an installed workflow tool reviewer has no source mapping")
            })
        })?;
    }
    Ok(WorkflowSelection {
        name,
        pin: logical,
        params,
        reviewer_paths,
    })
}

async fn reviewer_origins_on(
    db: &mut PgConnection,
    company: CompanyId,
) -> AppResult<BTreeMap<Uuid, Uuid>> {
    Ok(sqlx::query_as(
        "SELECT principal_id,source_principal_id FROM sandbox_standins WHERE company_id=$1",
    )
    .bind(company.as_uuid())
    .fetch_all(db)
    .await?
    .into_iter()
    .collect())
}

pub(super) async fn attest_agent_workflow_tools(
    db: &mut PgConnection,
    company: CompanyId,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO sandbox_setup_agent_workflow_tools (company_id,agent_id,projection,position,binding_id)
         SELECT $1,draft.agent_id,'draft',(row_number() OVER (PARTITION BY draft.agent_id ORDER BY draft.position)-1)::smallint,
                draft.binding_id FROM agent_draft_bindings AS draft
         JOIN agent_capability_bindings AS binding ON (binding.company_id,binding.agent_id,binding.id)=(draft.company_id,draft.agent_id,draft.binding_id)
         WHERE draft.company_id=$1 AND binding.kind='workflow'
         UNION ALL
         SELECT $1,active.agent_id,'active',(row_number() OVER (PARTITION BY active.agent_id ORDER BY membership.position)-1)::smallint,
                membership.binding_id FROM agent_active_revisions AS active
         JOIN agent_revision_bindings AS membership ON (membership.company_id,membership.agent_id,membership.revision_id)=
             (active.company_id,active.agent_id,active.revision_id)
         JOIN agent_capability_bindings AS binding ON (binding.company_id,binding.agent_id,binding.id)=
             (membership.company_id,membership.agent_id,membership.binding_id)
         WHERE active.company_id=$1 AND binding.kind='workflow'",
    ).bind(company.as_uuid()).execute(db).await?;
    Ok(())
}

pub(super) async fn normalized_pin(
    db: &mut PgConnection,
    company: CompanyId,
    pin: Pin,
    local: bool,
) -> AppResult<Pin> {
    if !local {
        return Ok(pin);
    }
    let logical: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT workflow.logical_workflow_id,version.logical_version_id FROM sandbox_setup_workflow_versions AS version
         JOIN sandbox_setup_workflows AS workflow ON (workflow.company_id,workflow.workflow_id)=(version.company_id,version.workflow_id)
         WHERE version.company_id=$1 AND version.workflow_id=$2 AND version.version_id=$3",
    ).bind(company.as_uuid()).bind(pin.workflow.as_uuid()).bind(pin.version.as_uuid()).fetch_optional(db).await?;
    Ok(logical.map_or(pin, |(workflow, version)| Pin {
        workflow: WorkflowId::new(workflow),
        version: VersionId::new(version),
    }))
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct Graph {
    pub(super) versions: Vec<CapturedVersion>,
    pub registrations: Vec<WorkflowSelection>,
    pub draft_tools: BTreeMap<String, Vec<DraftWorkflowTool>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CapturedVersion {
    pub(super) pin: Pin,
    pub unit: crate::entities::value_objects::DepartmentSlug,
    pub source: crate::application::blueprint::document::ProcedureSpec,
    pub children: Vec<Pin>,
    pub agents: Vec<String>,
    pub owner: Option<String>,
    pub previous: Option<Pin>,
    pub current: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct DraftWorkflowTool {
    pub alias: crate::entities::agent_capability::AgentToolAlias,
    pub position: usize,
    pub selection: WorkflowSelection,
}

pub(super) type PinMap = BTreeMap<Pin, Pin>;

pub(super) async fn mapping_on(
    db: &mut PgConnection,
    company: CompanyId,
    local: bool,
) -> AppResult<PinMap> {
    if !local {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<(Uuid, Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT version.workflow_id,version.version_id,workflow.logical_workflow_id,version.logical_version_id
         FROM sandbox_setup_workflow_versions AS version
         JOIN sandbox_setup_workflows AS workflow ON (workflow.company_id,workflow.workflow_id)=(version.company_id,version.workflow_id)
         WHERE version.company_id=$1",
    ).bind(company.as_uuid()).fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(workflow, version, logical_workflow, logical_version)| {
            (
                Pin::new(workflow, version),
                Pin::new(logical_workflow, logical_version),
            )
        })
        .collect())
}

impl Pin {
    pub(super) fn new(workflow: Uuid, version: Uuid) -> Self {
        Self {
            workflow: WorkflowId::new(workflow),
            version: VersionId::new(version),
        }
    }
}

struct Capturing<'a> {
    company: CompanyId,
    local: bool,
    reviewer_origins: BTreeMap<Uuid, Uuid>,
    units: &'a std::collections::HashMap<Uuid, crate::entities::value_objects::DepartmentSlug>,
    agent_names: BTreeMap<Uuid, &'a str>,
    physical: PinMap,
    logical: PinMap,
}

impl Capturing<'_> {
    fn original(&self, pin: Pin) -> Pin {
        self.logical.get(&pin).copied().unwrap_or(pin)
    }
    fn installed(&self, pin: Pin) -> Pin {
        self.physical.get(&pin).copied().unwrap_or(pin)
    }
}

pub(super) enum CaptureMode {
    Production { lock: bool },
    Sandbox,
}

pub(super) async fn capture(
    db: &mut PgConnection,
    company: CompanyId,
    state: &crate::application::ports::blueprint::UnitState,
    units: &std::collections::HashMap<Uuid, crate::entities::value_objects::DepartmentSlug>,
    agents: &BTreeMap<String, Option<super::document::ActiveAgent>>,
    mode: CaptureMode,
    extra_roots: impl IntoIterator<Item = Pin>,
) -> AppResult<Graph> {
    let (local, lock) = match mode {
        CaptureMode::Production { lock } => (false, lock),
        CaptureMode::Sandbox => (true, false),
    };
    let logical = mapping_on(db, company, local).await?;
    let scope = Capturing {
        company,
        local,
        reviewer_origins: if local {
            reviewer_origins_on(db, company).await?
        } else {
            BTreeMap::new()
        },
        units,
        agent_names: state
            .agents
            .iter()
            .map(|agent| (agent.id.as_uuid(), agent.slug.as_str()))
            .collect(),
        physical: logical
            .iter()
            .map(|(actual, original)| (*original, *actual))
            .collect(),
        logical,
    };
    let mut pending = BTreeSet::from_iter(extra_roots.into_iter().map(|pin| scope.installed(pin)));
    let mut names = BTreeMap::new();
    for agent in agents.values().flatten() {
        for tool in &agent.tools {
            if let super::document::ActiveToolSource::Workflow { selection, .. } = &tool.source {
                track_selection(&scope, selection, &mut names, &mut pending)?;
            }
        }
    }
    let draft_tools = capture_draft_tools(db, &scope, state, &mut names, &mut pending).await?;
    let registrations = capture_registrations(db, &scope, names, &mut pending, lock).await?;
    for procedure in state
        .procedures
        .iter()
        .filter_map(|procedure| procedure.published.as_ref())
    {
        if !child_pins(&procedure.source)?.is_empty() {
            pending.insert(latest_on(db, company, WorkflowId::new(procedure.id)).await?);
        }
    }
    let versions = capture_versions(db, &scope, pending).await?;
    Ok(Graph {
        versions,
        registrations,
        draft_tools,
    })
}

fn track_selection(
    scope: &Capturing<'_>,
    selection: &WorkflowSelection,
    names: &mut BTreeMap<TypeName, WorkflowId>,
    pending: &mut BTreeSet<Pin>,
) -> AppResult<()> {
    let pin = scope.installed(selection.pin);
    if names
        .insert(selection.name.clone(), pin.workflow)
        .is_some_and(|prior| prior != pin.workflow)
    {
        return Err(document::invalid(
            "a workflow tool name refers to different source workflows",
        ));
    }
    pending.insert(pin);
    Ok(())
}

async fn capture_draft_tools(
    db: &mut PgConnection,
    scope: &Capturing<'_>,
    state: &crate::application::ports::blueprint::UnitState,
    names: &mut BTreeMap<TypeName, WorkflowId>,
    pending: &mut BTreeSet<Pin>,
) -> AppResult<BTreeMap<String, Vec<DraftWorkflowTool>>> {
    use crate::application::ports::blueprint::BindingRecord;
    let ids: Vec<_> = state
        .agents
        .iter()
        .flat_map(|agent| &agent.bindings)
        .filter_map(|binding| match binding {
            BindingRecord::Workflow { binding, .. } => Some(*binding),
            _ => None,
        })
        .collect();
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<(Uuid,String,Uuid,Uuid,serde_json::Value)> = sqlx::query_as(
        "SELECT binding.id,binding.workflow_registration,binding.workflow_id,binding.version_id,binding.params
         FROM agent_capability_bindings AS binding
         WHERE binding.company_id=$1 AND binding.kind='workflow' AND binding.id=ANY($2)",
    ).bind(scope.company.as_uuid()).bind(ids).fetch_all(&mut *db).await?;
    let mut rows: BTreeMap<_, _> = rows
        .into_iter()
        .map(|(id, name, workflow, version, params)| {
            (id, (name, Pin::new(workflow, version), params))
        })
        .collect();
    let mut result = BTreeMap::new();
    for agent in &state.agents {
        let mut selections = Vec::new();
        for (position, binding) in agent.bindings.iter().enumerate() {
            let BindingRecord::Workflow { alias, binding } = binding else {
                continue;
            };
            let (name, pin, params) = rows
                .remove(binding)
                .ok_or_else(|| document::invalid("a draft tool lacks a scoped workflow pin"))?;
            let name = TypeName::parse(name)
                .map_err(|_| document::invalid("a draft workflow tool has an invalid name"))?;
            let selection = captured_selection(
                db,
                scope.company,
                name,
                pin,
                scope.original(pin),
                params,
                scope.local,
            )
            .await?;
            track_selection(scope, &selection, names, pending)?;
            selections.push(DraftWorkflowTool {
                alias: alias.clone(),
                position,
                selection,
            });
        }
        if !selections.is_empty() {
            result.insert(agent.slug.to_string(), selections);
        }
    }
    Ok(result)
}

async fn capture_registrations(
    db: &mut PgConnection,
    scope: &Capturing<'_>,
    names: BTreeMap<TypeName, WorkflowId>,
    pending: &mut BTreeSet<Pin>,
    lock: bool,
) -> AppResult<Vec<WorkflowSelection>> {
    let mut selections = Vec::new();
    for (name, workflow) in names {
        let current =
            crate::adapters::persistence::workflow::workflow_tools::setup_registration_on(
                db,
                scope.company,
                &name,
                lock,
            )
            .await?
            .filter(|current| current.workflow == workflow)
            .ok_or_else(|| {
                document::invalid("a required workflow registration was revoked or replaced")
            })?;
        let pin = Pin {
            workflow,
            version: current.version,
        };
        pending.insert(pin);
        selections.push(
            captured_selection(
                db,
                scope.company,
                name,
                pin,
                scope.original(pin),
                current.params,
                scope.local,
            )
            .await?,
        );
    }
    Ok(selections)
}

async fn latest_on(
    db: &mut PgConnection,
    company: CompanyId,
    workflow: WorkflowId,
) -> AppResult<Pin> {
    let version:Uuid=sqlx::query_scalar(
        "SELECT id FROM workflow_versions WHERE company_id=$1 AND workflow_id=$2 ORDER BY draft_revision DESC,id LIMIT 1",
    ).bind(company.as_uuid()).bind(workflow.as_uuid()).fetch_optional(db).await?
        .ok_or_else(||document::invalid("a required workflow has no current version"))?;
    Ok(Pin {
        workflow,
        version: VersionId::new(version),
    })
}

fn child_pins(source: &str) -> AppResult<Vec<Pin>> {
    use crate::application::workflow::compiler::{SourceDecoder, parse_workflow};
    let decoded = crate::adapters::workflow_source::WorkflowSourceDecoder
        .decode(source)
        .map_err(|error| document::invalid(&error.message))?;
    let parsed = parse_workflow(&decoded, VersionId::new(Uuid::nil()))
        .map_err(|error| document::invalid(&error.message))?;
    Ok(parsed
        .controls
        .into_values()
        .map(|control| Pin {
            workflow: control.child_workflow_id,
            version: control.child_version_id,
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct HistoricalRow {
    managing_department_id: Uuid,
    owner_agent_id: Option<Uuid>,
    title: String,
    description: String,
    source: String,
    agent_ids: Vec<Uuid>,
    draft_revision: i64,
}

async fn capture_version(
    db: &mut PgConnection,
    scope: &Capturing<'_>,
    pin: Pin,
    current: bool,
) -> AppResult<(CapturedVersion, i64, Vec<Pin>)> {
    use crate::application::{
        blueprint::document::ProcedureSpec, workflow::compiler::rebase_setup_workflow_pins,
    };
    let row=sqlx::query_as::<_,HistoricalRow>(
        "SELECT definition.managing_department_id,definition.owner_agent_id,version.title,version.description,
                version.source,version.agent_ids,version.draft_revision
         FROM workflow_versions AS version JOIN workflow_definitions AS definition
            ON (definition.company_id,definition.id)=(version.company_id,version.workflow_id)
         WHERE version.company_id=$1 AND version.workflow_id=$2 AND version.id=$3 AND NOT definition.archived",
    ).bind(scope.company.as_uuid()).bind(pin.workflow.as_uuid()).bind(pin.version.as_uuid())
        .fetch_optional(&mut *db).await?.ok_or_else(||document::invalid("a required workflow version is unavailable"))?;
    let unit = scope
        .units
        .get(&row.managing_department_id)
        .cloned()
        .ok_or_else(|| document::invalid("a pinned workflow unit is outside the cloned tree"))?;
    let named = |id: &Uuid| {
        scope
            .agent_names
            .get(id)
            .map(|name| name.to_string())
            .ok_or_else(|| document::invalid("a pinned workflow agent is outside the cloned tree"))
    };
    let owner = row.owner_agent_id.as_ref().map(named).transpose()?;
    let agents = row
        .agent_ids
        .iter()
        .map(named)
        .collect::<AppResult<Vec<_>>>()?;
    let mut selections = crate::adapters::persistence::blueprint_bindings::version_selections_on(
        db,
        scope.company.as_uuid(),
        &[pin.version.as_uuid()],
    )
    .await?;
    let setup_ops = selections
        .remove(&pin.version.as_uuid())
        .unwrap_or_default();
    if !setup_ops.missing.is_empty() {
        return Err(document::invalid(
            "a pinned workflow operation is unavailable",
        ));
    }
    let original = scope.original(pin);
    let physical_children = child_pins(&row.source)?;
    let normalized = BTreeMap::from_iter(physical_children.iter().map(|actual| {
        let logical = scope.original(*actual);
        (
            (actual.workflow, actual.version),
            (logical.workflow, logical.version),
        )
    }));
    let source = rebase_setup_workflow_pins(
        &crate::adapters::workflow_source::WorkflowSourceDecoder,
        &row.source,
        original.workflow,
        &normalized,
    )
    .map_err(|error| document::invalid(&error.message))?;
    let source = if scope.local {
        super::mapping::rebase_reviewer_source(&source, |id| {
            scope.reviewer_origins.get(&id).copied()
        })?
    } else {
        source
    };
    let source = ProcedureSpec {
        id: original.workflow.as_uuid(),
        title: row.title,
        description: row.description,
        source,
        operations: (!setup_ops.operations.is_empty()).then_some(setup_ops.operations),
    };
    let children = physical_children
        .iter()
        .map(|pin| scope.original(*pin))
        .collect();
    Ok((
        CapturedVersion {
            pin: original,
            unit,
            source,
            children,
            agents,
            owner,
            previous: None,
            current,
        },
        row.draft_revision,
        physical_children,
    ))
}

async fn capture_versions(
    db: &mut PgConnection,
    scope: &Capturing<'_>,
    mut pending: BTreeSet<Pin>,
) -> AppResult<Vec<CapturedVersion>> {
    let mut seen = BTreeSet::new();
    let mut latest = BTreeMap::new();
    let mut ordered = BTreeMap::new();
    while let Some(pin) = pending.pop_first() {
        if !seen.insert(pin) {
            continue;
        }
        if seen.len() > MAX_GRAPH_VERTICES {
            return Err(document::bound(
                "setup dependency vertices",
                MAX_GRAPH_VERTICES,
            ));
        }
        let current = if let Some(current) = latest.get(&pin.workflow) {
            *current
        } else {
            let current = latest_on(db, scope.company, pin.workflow).await?;
            latest.insert(pin.workflow, current);
            current
        };
        pending.insert(current);
        let (version, revision, children) = capture_version(db, scope, pin, pin == current).await?;
        pending.extend(children);
        if ordered
            .insert(
                (version.pin.workflow, revision, version.pin.version),
                version,
            )
            .is_some()
        {
            return Err(document::invalid(
                "duplicate historical setup workflow version",
            ));
        }
    }
    let mut previous: Option<Pin> = None;
    let mut captured = Vec::with_capacity(ordered.len());
    for mut version in ordered.into_values() {
        version.previous = previous.filter(|pin| pin.workflow == version.pin.workflow);
        previous = Some(version.pin);
        captured.push(version);
    }
    Ok(captured)
}

impl Graph {
    pub(super) fn order(
        &self,
        agents: &BTreeMap<String, Option<document::ActiveAgent>>,
    ) -> AppResult<Vec<Vertex>> {
        let mut graph = BTreeMap::new();
        if self.versions.is_empty() {
            return Ok(Vec::new());
        }
        for (name, active) in agents {
            let active_dependencies =
                active
                    .iter()
                    .flat_map(|agent| &agent.tools)
                    .filter_map(|tool| match &tool.source {
                        super::document::ActiveToolSource::Workflow { selection, .. } => {
                            Some(selection.pin)
                        }
                        _ => None,
                    });
            let draft_dependencies = self
                .draft_tools
                .get(name)
                .into_iter()
                .flatten()
                .map(|tool| tool.selection.pin);
            let pins = active_dependencies
                .chain(draft_dependencies)
                .map(Vertex::Workflow)
                .collect();
            graph.insert(Vertex::ActiveAgent(name.clone()), pins);
        }
        for version in &self.versions {
            let workflows = version
                .children
                .iter()
                .copied()
                .chain(version.previous)
                .map(Vertex::Workflow);
            let agents = version
                .agents
                .iter()
                .chain(version.owner.iter())
                .cloned()
                .map(Vertex::ActiveAgent);
            graph.insert(
                Vertex::Workflow(version.pin),
                workflows.chain(agents).collect(),
            );
        }
        dependency_order(graph)
    }

    pub(super) fn allocate(&self, workflow_ids: &mut BTreeMap<Uuid, Uuid>) -> PinMap {
        self.versions
            .iter()
            .map(|version| {
                let workflow = *workflow_ids
                    .entry(version.pin.workflow.as_uuid())
                    .or_insert_with(Uuid::new_v4);
                (version.pin, Pin::new(workflow, Uuid::new_v4()))
            })
            .collect()
    }
}

pub(super) fn skills_stage(
    unit: &crate::application::blueprint::document::UnitSpec,
) -> crate::application::blueprint::document::UnitSpec {
    let mut scoped = crate::application::blueprint::document::UnitSpec::new(unit.slug.clone());
    scoped.skills = unit.skills.clone();
    scoped.units = unit
        .units
        .iter()
        .map(skills_stage)
        .filter(|child| !child.skills.is_empty() || !child.units.is_empty())
        .collect();
    scoped
}

fn agents_stage(
    unit: &crate::application::blueprint::document::UnitSpec,
    names: &mut BTreeSet<&str>,
) -> crate::application::blueprint::document::UnitSpec {
    use crate::application::blueprint::document::{GrantSource, UnitSpec};
    let mut scoped = UnitSpec::new(unit.slug.clone());
    for agent in &unit.agents {
        if names.remove(agent.slug.as_str()) {
            let mut agent = agent.clone();
            if let Some(tools) = &mut agent.tools {
                tools.retain(|tool| !matches!(tool.source, GrantSource::Existing(_)));
            }
            scoped.agents.push(agent);
        }
    }
    scoped.units = unit
        .units
        .iter()
        .map(|child| agents_stage(child, names))
        .filter(|child| !child.agents.is_empty() || !child.units.is_empty())
        .collect();
    scoped
}

pub(super) fn rebase_children(
    unit: &mut crate::application::blueprint::document::UnitSpec,
    mapping: &PinMap,
) -> AppResult<()> {
    if mapping.is_empty() {
        return Ok(());
    }
    let pins = BTreeMap::from_iter(
        mapping
            .iter()
            .map(|(from, to)| ((from.workflow, from.version), (to.workflow, to.version))),
    );
    rebase_unit_children(unit, &pins)
}

fn rebase_unit_children(
    unit: &mut crate::application::blueprint::document::UnitSpec,
    pins: &BTreeMap<(WorkflowId, VersionId), (WorkflowId, VersionId)>,
) -> AppResult<()> {
    for procedure in &mut unit.procedures {
        procedure.source = crate::application::workflow::compiler::rebase_setup_workflow_pins(
            &crate::adapters::workflow_source::WorkflowSourceDecoder,
            &procedure.source,
            WorkflowId::new(procedure.id),
            pins,
        )
        .map_err(|error| document::invalid(&error.message))?;
    }
    for child in &mut unit.units {
        rebase_unit_children(child, pins)?;
    }
    Ok(())
}

pub(super) async fn publish_version_on(
    tx: &mut Transaction<'_, Postgres>,
    setup: &super::ApplySetup<'_>,
    context: VersionPlacement<'_>,
    version: &CapturedVersion,
    map: &PinMap,
    bound: &mut super::Bound,
) -> AppResult<()> {
    use crate::adapters::persistence::workflow::provisioning::{
        CarriedWrite, ProcedureWrite, SetupCarriedVersion, publish_setup_pinned_procedure_on,
    };
    let local = map
        .get(&version.pin)
        .copied()
        .ok_or_else(|| document::invalid("a setup workflow version has no allocation"))?;
    let unit_slug = if &version.unit == context.original_root {
        context.local_root
    } else {
        &version.unit
    };
    let unit = context
        .units
        .get(unit_slug.as_str())
        .copied()
        .ok_or_else(|| document::invalid("a setup workflow version has no local unit"))?;
    let owner = version
        .owner
        .as_ref()
        .map(|slug| {
            bound
                .agents
                .get(slug)
                .map(|(agent, _)| agent.as_uuid())
                .ok_or_else(|| document::invalid("a setup workflow owner has no local identity"))
        })
        .transpose()?;
    let pins = BTreeMap::from_iter(
        map.iter()
            .map(|(from, to)| ((from.workflow, from.version), (to.workflow, to.version))),
    );
    let source = crate::application::workflow::compiler::rebase_setup_workflow_pins(
        &crate::adapters::workflow_source::WorkflowSourceDecoder,
        &version.source.source,
        local.workflow,
        &pins,
    )
    .map_err(|error| document::invalid(&error.message))?;
    let source = super::mapping::rebase_reviewer_source(&source, |id| {
        setup
            .people
            .get(&PrincipalId::new(id))
            .map(|person| person.as_uuid())
    })?;
    let content = crate::application::blueprint::operation::ProcedureContent {
        title: version.source.title.clone(),
        description: version.source.description.clone(),
        source,
        operations: version.source.operations.clone().unwrap_or_default(),
    };
    let previous = version
        .previous
        .map(|pin| {
            map.get(&pin).map(|pin| pin.version).ok_or_else(|| {
                document::invalid("a historical setup version has no prior allocation")
            })
        })
        .transpose()?;
    publish_setup_pinned_procedure_on(
        tx,
        CarriedWrite {
            company: context.company,
            actor: context.actor,
            id: local.workflow.as_uuid(),
            content: &content,
            write: ProcedureWrite::Create { managing: unit },
            refused_kinds: context.refused_kinds,
            created: &bound.agents,
        },
        setup.authority,
        SetupCarriedVersion {
            version: local.version,
            managing_unit: unit,
            owner,
            previous,
        },
    )
    .await?;
    if previous.is_none() {
        sqlx::query("INSERT INTO sandbox_setup_workflows(company_id,workflow_id,logical_workflow_id) VALUES($1,$2,$3)")
            .bind(context.company.as_uuid()).bind(local.workflow.as_uuid()).bind(version.pin.workflow.as_uuid()).execute(&mut **tx).await?;
    }
    sqlx::query("INSERT INTO sandbox_setup_workflow_versions(company_id,workflow_id,version_id,logical_version_id) VALUES($1,$2,$3,$4)")
        .bind(context.company.as_uuid()).bind(local.workflow.as_uuid()).bind(local.version.as_uuid())
        .bind(version.pin.version.as_uuid()).execute(&mut **tx).await?;
    if version.current {
        if super::super::procedures::has_local_memory(&content.source)? {
            super::assets::protect(tx, context.company, "workflow", local.workflow.as_uuid())
                .await?;
        }
        bound
            .procedures
            .insert(local.workflow.as_uuid(), local.version);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct VersionPlacement<'a> {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub units: &'a std::collections::HashMap<String, DepartmentId>,
    pub original_root: &'a crate::entities::value_objects::DepartmentSlug,
    pub local_root: &'a crate::entities::value_objects::DepartmentSlug,
    pub refused_kinds: crate::application::workflow::lifecycle::RefusedStepKinds,
}

pub(super) struct InstallPlan<'a> {
    pub placement: VersionPlacement<'a>,
    pub root: DepartmentId,
    pub blueprint: &'a crate::application::blueprint::document::Blueprint,
    pub mapped: &'a PinMap,
    pub hold: super::Hold,
}

pub(super) async fn install(
    tx: &mut Transaction<'_, Postgres>,
    service: &super::PostgresSandboxSetup,
    setup: &super::ApplySetup<'_>,
    plan: InstallPlan<'_>,
    bound: &mut super::Bound,
    budget: &mut u32,
) -> AppResult<()> {
    let graph = setup.workflow_graph;
    let order = graph.order(setup.agents)?;
    if order.is_empty() {
        return Ok(());
    }
    let skills = skills_stage(&plan.blueprint.unit);
    apply_stage(tx, service, setup, &plan, bound, budget, skills).await?;
    let versions: BTreeMap<_, _> = graph
        .versions
        .iter()
        .map(|version| (version.pin, version))
        .collect();
    for cohort in order.chunk_by(|left, right| {
        matches!(
            (left, right),
            (Vertex::ActiveAgent(_), Vertex::ActiveAgent(_))
        )
    }) {
        if plan.hold.past_deadline() || !plan.hold.bound_statements_on(tx).await? {
            return Err(document::invalid(
                "the setup exceeded the installation hold",
            ));
        }
        match &cohort[0] {
            Vertex::ActiveAgent(_) => {
                Box::pin(apply_agent_cohort(
                    tx, service, setup, &plan, bound, budget, cohort,
                ))
                .await?;
            }
            Vertex::Workflow(pin) => {
                let version = versions
                    .get(pin)
                    .ok_or_else(|| document::invalid("a planned workflow pin has no source"))?;
                // The normal plan is charged per step and heavily weighted for procedure content.
                // This additional private stage is independently bounded by graph and source limits.
                let unit_cost = 8u32.saturating_add(
                    u32::try_from(version.source.source.len().div_ceil(1024)).unwrap_or(u32::MAX),
                );
                *budget = budget.checked_sub(unit_cost).ok_or_else(|| {
                    document::bound(
                        "weighted setup changes",
                        crate::application::blueprint::plan::MAX_SETUP_PLAN_COST as usize,
                    )
                })?;
                tokio::time::timeout_at(
                    plan.hold.end_instant(),
                    Box::pin(publish_version_on(
                        tx,
                        setup,
                        plan.placement,
                        version,
                        plan.mapped,
                        bound,
                    )),
                )
                .await
                .map_err(|_| document::invalid("the setup exceeded the installation hold"))??;
            }
        }
    }
    for selection in &graph.registrations {
        if plan.hold.past_deadline() || !plan.hold.bound_statements_on(tx).await? {
            return Err(document::invalid(
                "the setup exceeded the installation hold",
            ));
        }
        replay_selection_on(
            tx,
            setup,
            plan.placement.company,
            plan.placement.actor,
            selection,
        )
        .await?;
    }
    if !graph.registrations.is_empty() {
        attest_agent_workflow_tools(tx, plan.placement.company).await?;
    }
    Ok(())
}

async fn apply_agent_cohort(
    tx: &mut Transaction<'_, Postgres>,
    service: &super::PostgresSandboxSetup,
    setup: &super::ApplySetup<'_>,
    plan: &InstallPlan<'_>,
    bound: &mut super::Bound,
    budget: &mut u32,
    cohort: &[Vertex],
) -> AppResult<()> {
    let slugs: Vec<_> = cohort
        .iter()
        .map(|vertex| match vertex {
            Vertex::ActiveAgent(slug) => Ok(slug.as_str()),
            Vertex::Workflow(_) => Err(document::invalid(
                "an agent stage crossed a workflow dependency",
            )),
        })
        .collect::<AppResult<_>>()?;
    let mut names = slugs.iter().copied().collect();
    let unit = agents_stage(&plan.blueprint.unit, &mut names);
    if !names.is_empty() {
        return Err(document::invalid(
            "a planned agent has no setup declaration",
        ));
    }
    let blueprint = crate::application::blueprint::document::Blueprint {
        format_version: plan.blueprint.format_version,
        unit,
        omitted: Vec::new(),
    };
    let (mut command, inputs) = service
        .read_plan(
            tx,
            plan.placement.company,
            plan.placement.actor,
            plan.root,
            blueprint,
        )
        .await?;
    let existing_agent_slot = inputs
        .addresses
        .iter()
        .any(|address| slugs.contains(&address.slug.as_str()));
    // The cohort only reads shared resources. Each vertex still plans its own agent and
    // enters a distinct administration operation in the original graph order.
    for slug in slugs {
        if plan.hold.past_deadline() {
            return Err(document::invalid(
                "the setup exceeded the installation hold",
            ));
        }
        let unit = agents_stage(&plan.blueprint.unit, &mut BTreeSet::from([slug]));
        if existing_agent_slot {
            // An existing address can resolve to mutable placement or an unrelated owner.
            apply_stage(tx, service, setup, plan, bound, budget, unit).await?;
        } else {
            command.blueprint.unit = unit;
            service
                .run(tx, (&command, &inputs), setup, plan.hold, bound, budget)
                .await?;
        }
    }
    Ok(())
}

async fn apply_stage(
    tx: &mut Transaction<'_, Postgres>,
    service: &super::PostgresSandboxSetup,
    setup: &super::ApplySetup<'_>,
    plan: &InstallPlan<'_>,
    bound: &mut super::Bound,
    budget: &mut u32,
    unit: crate::application::blueprint::document::UnitSpec,
) -> AppResult<()> {
    let blueprint = crate::application::blueprint::document::Blueprint {
        format_version: plan.blueprint.format_version,
        unit,
        omitted: Vec::new(),
    };
    let staged = service
        .read_plan(
            tx,
            plan.placement.company,
            plan.placement.actor,
            plan.root,
            blueprint,
        )
        .await?;
    service
        .run(tx, (&staged.0, &staged.1), setup, plan.hold, bound, budget)
        .await
}
