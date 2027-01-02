//! The Builder's blueprint tools (plan 10 p05, 05A–05B): their effects on the action transaction,
//! and the check before a person is asked to approve an apply (gate `10B-P05-D1` D1.8).
//!
//! Read and plan answer on the requester's authority over the unit they name (D1.2). Apply never
//! consults the requester: its actor is the person whose approval of this exact invocation
//! settled (D1.4), and every operation's owner checks that person's authority again.
use super::*;
use crate::adapters::persistence::blueprint_apply::{Hold, apply_on};
use crate::application::blueprint::operation::{AgentKey, ChangePlan, Origin, Refusals};
use crate::application::blueprint::{canonical, export, parse, plan, preview};
use crate::application::ports::administration::{ManagementRole, ManagementTarget};
use crate::application::ports::blueprint::{AgentProposal, ApplyCommand, ApplyOrigin, PlanInputs};
use crate::application::workflow::provisioning::blueprint::{
    self as tools, ApplyBlueprint, PlanBlueprint, ReadUnitBlueprint,
};
use crate::application::workflow::provisioning::blueprint_review::{self, BlueprintReview};
use crate::entities::agent_capability::AgentId;
use crate::entities::department::{DepartmentId, DepartmentRole};
use crate::entities::transport::PrincipalId;
use sqlx::PgPool;

use super::super::action_dispatch::EffectWindow;

/// Where a read or plan answers: the requester, the run's own unit and the unit named, which the
/// requester manages and which is at or below the run's unit.
struct Reach {
    requester: WorkflowActor,
    own_unit: DepartmentId,
    unit: DepartmentId,
}

/// The agent that made the call (05B.8) and the agents its run froze at admission (D1.3).
struct Proposer {
    principal: PrincipalId,
    label: String,
    selected: Vec<AgentKey>,
}

/// A document planned with origin `Agent`, and what the plan read.
struct Planned {
    document_digest: String,
    outcome: Result<ChangePlan, Refusals>,
    inputs: PlanInputs,
}

/// One blueprint tool's effect (the dispatcher's [`ProvisioningEffects::apply`] branches here
/// before its requester gate, D1.2).
pub(super) async fn effect_on(
    tx: &mut Transaction<'_, Postgres>,
    deployment: &ProvisioningDeployment,
    pool: &PgPool,
    action: &FrozenAction,
    subject: &ApprovalSubject,
    window: EffectWindow,
) -> AppResult<Value> {
    let request = action.request();
    let Some(proposer) = proposer_on(tx, request).await? else {
        return Ok(forbidden());
    };
    match ProvisioningKind::parse(request.contract.contract.name.as_str()).ok_or_else(missing)? {
        ProvisioningKind::ReadUnitBlueprint => {
            let arguments = ReadUnitBlueprint::parse(&request.arguments)?;
            match reach_on(tx, request.scope, &arguments.unit).await? {
                Ok(reach) => read_on(tx, deployment, request.scope.company, reach.unit).await,
                Err(refused) => Ok(refused),
            }
        }
        ProvisioningKind::PlanBlueprint => {
            let arguments = PlanBlueprint::parse(&request.arguments)?;
            let reach = match reach_on(tx, request.scope, &arguments.target).await? {
                Ok(reach) => reach,
                Err(refused) => return Ok(refused),
            };
            let planned = match plan_on(
                tx,
                deployment,
                request.scope,
                &reach,
                &proposer,
                &arguments,
            )
            .await?
            {
                Ok(planned) => planned,
                Err(refused) => return Ok(refused),
            };
            let viewer =
                viewer_on(tx, request.scope.company, reach.requester, &planned.inputs).await?;
            tools::plan_result(preview::view(
                planned.outcome,
                planned.document_digest,
                &planned.inputs,
                &viewer,
            )?)
        }
        ProvisioningKind::ApplyBlueprint => {
            let arguments = ApplyBlueprint::parse(&request.arguments)?;
            Box::pin(apply_blueprint_on(
                tx, deployment, pool, action, subject, window, proposer, arguments,
            ))
            .await
        }
        _ => Err(missing()),
    }
}

fn forbidden() -> Value {
    tools::blueprint_error(
        PROVISIONING_FORBIDDEN,
        "Only a person who manages this unit, writing in the app, may ask an agent about it",
    )
}

fn outside_run_unit(message: &str) -> Value {
    tools::blueprint_error(tools::OUTSIDE_RUN_UNIT, message)
}

/// The requester, authorized on the named unit, and the run's own unit at or above it (D1.2).
async fn reach_on(
    db: &mut PgConnection,
    scope: ActionScope,
    slug: &str,
) -> AppResult<Result<Reach, Value>> {
    let Some(requester) = requester_on(db, scope).await? else {
        return Ok(Err(forbidden()));
    };
    let Some(unit) = unit_by_slug_on(db, scope.company, slug).await? else {
        return Ok(Err(forbidden()));
    };
    match super::management::authorize_target_on(
        db,
        scope.company,
        requester,
        ManagementTarget::Unit(unit),
    )
    .await
    {
        Ok(_) => {}
        Err(AppError::NotFound(_)) => return Ok(Err(forbidden())),
        Err(error) => return Err(error),
    }
    let Some(own_unit) = run_unit_on(db, scope).await? else {
        return Ok(Err(outside_run_unit("This run has no unit of its own")));
    };
    if !at_or_below_on(db, scope.company, unit, own_unit).await? {
        return Ok(Err(outside_run_unit(
            "The unit named is not this run's unit or below it",
        )));
    }
    Ok(Ok(Reach {
        requester,
        own_unit,
        unit,
    }))
}

/// The run's own unit: its base scope row with write access (T4, verified against
/// `run_scopes::insert_units_on`: only the own unit gets a write row).
pub(in crate::adapters::persistence::workflow) async fn run_unit_on(
    db: &mut PgConnection,
    scope: ActionScope,
) -> AppResult<Option<DepartmentId>> {
    let unit: Option<Uuid> = sqlx::query_scalar(
        "SELECT unit_id FROM workflow_run_scopes WHERE company_id=$1 AND run_id=$2 \
         AND acting_principal_id IS NULL AND access='write' AND own",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_optional(db)
    .await?;
    Ok(unit.map(DepartmentId::new))
}

async fn unit_by_slug_on(
    db: &mut PgConnection,
    company: CompanyId,
    slug: &str,
) -> AppResult<Option<DepartmentId>> {
    let unit: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND slug=$2")
            .bind(company.as_uuid())
            .bind(slug)
            .fetch_optional(db)
            .await?;
    Ok(unit.map(DepartmentId::new))
}

/// Whether `unit` is `own` or below it.
async fn at_or_below_on(
    db: &mut PgConnection,
    company: CompanyId,
    unit: DepartmentId,
    own: DepartmentId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT unit_reaches($1,$2,$3)")
        .bind(company.as_uuid())
        .bind(unit.as_uuid())
        .bind(own.as_uuid())
        .fetch_one(db)
        .await?)
}

/// The calling agent, from the frozen origin; a workflow-origin call has none and is refused.
async fn proposer_on(
    db: &mut PgConnection,
    request: &ActionRequest,
) -> AppResult<Option<Proposer>> {
    let crate::application::agent::ToolCallOrigin::Agent(origin) = request.context.origin else {
        return Ok(None);
    };
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT principal.id, agent.name FROM principals AS principal \
         JOIN agents AS agent ON agent.company_id=principal.company_id AND agent.id=principal.agent_id \
         WHERE principal.company_id=$1 AND principal.agent_id=$2",
    )
    .bind(request.scope.company.as_uuid())
    .bind(origin.agent.as_uuid())
    .fetch_optional(&mut *db)
    .await?;
    let Some((principal, name)) = row else {
        return Ok(None);
    };
    let mut selected: Vec<AgentKey> = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT DISTINCT principal.agent_id, principal.id FROM workflow_run_scopes AS scope \
         JOIN principals AS principal ON principal.company_id=scope.company_id \
           AND principal.id=scope.acting_principal_id \
         WHERE scope.company_id=$1 AND scope.run_id=$2 AND principal.agent_id IS NOT NULL \
         ORDER BY principal.id",
    )
    .bind(request.scope.company.as_uuid())
    .bind(request.scope.run.as_uuid())
    .fetch_all(&mut *db)
    .await?
    .into_iter()
    .map(|(agent, principal)| AgentKey {
        agent: AgentId::new(agent),
        principal: PrincipalId::new(principal),
    })
    .collect();
    let proposer = AgentKey {
        agent: origin.agent,
        principal: PrincipalId::new(principal),
    };
    if !selected.contains(&proposer) {
        selected.push(proposer);
    }
    Ok(Some(Proposer {
        principal: PrincipalId::new(principal),
        label: label(&name),
        selected,
    }))
}

/// The proposer's name, cut on a character boundary to the application row's bound.
fn label(name: &str) -> String {
    let mut end = name.len().min(tools::MAX_PROPOSER_LABEL_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].to_owned()
}

/// Parse the document and plan it with origin `Agent`, as the requester, on `db`.
async fn plan_on(
    db: &mut PgConnection,
    deployment: &ProvisioningDeployment,
    scope: ActionScope,
    reach: &Reach,
    proposer: &Proposer,
    arguments: &PlanBlueprint,
) -> AppResult<Result<Planned, Value>> {
    let blueprint = match parse::parse(
        &tools::document_bytes(&arguments.document)?,
        parse::Encoding::Json,
    ) {
        Ok(blueprint) => blueprint,
        Err(error) => return tools::refusal_error(error).map(Err),
    };
    let document_digest = canonical::document_digest(&blueprint)?;
    let read = crate::adapters::persistence::blueprint_plan::Scope {
        company: scope.company.as_uuid(),
        target: reach.unit,
        actor: reach.requester.user_id(),
        catalogue: deployment.catalogue(),
        refused_kinds: deployment.refused_kinds(),
        agent_origin: true,
        setup: false,
    };
    let inputs = match crate::adapters::persistence::blueprint_plan::read(
        db,
        &read,
        &plan::names(&blueprint),
    )
    .await
    {
        Ok(inputs) => inputs,
        Err(error) => return tools::refusal_error(error).map(Err),
    };
    let origin = Origin::Agent {
        own_unit: reach.own_unit,
        selected_agents: proposer.selected.clone(),
    };
    let outcome = plan::plan(&blueprint, &inputs, &origin, deployment.catalogue())?;
    Ok(Ok(Planned {
        document_digest,
        outcome,
        inputs,
    }))
}

/// The requester as a preview's viewer: the units they manage and whether they own the company.
async fn viewer_on(
    db: &mut PgConnection,
    company: CompanyId,
    requester: WorkflowActor,
    inputs: &PlanInputs,
) -> AppResult<plan::Viewer> {
    let managed: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id=$2 \
         AND unit_management_role($1,$2,id) IS NOT NULL ORDER BY id",
    )
    .bind(requester.user_id())
    .bind(company.as_uuid())
    .fetch_all(&mut *db)
    .await?;
    let root_role = crate::adapters::persistence::administration::management_role_on(
        db,
        requester.user_id(),
        company,
        ManagementTarget::Root,
    )
    .await?;
    Ok(plan::Viewer {
        managed: managed.into_iter().map(DepartmentId::new).collect(),
        owner: root_role == Some(ManagementRole::Owner),
        company_admin: matches!(
            root_role,
            Some(ManagementRole::Owner | ManagementRole::Admin)
        ),
        principal: inputs.actor,
    })
}

/// `read_unit_blueprint` (05A.4): the unit's export and what a document under it may reference.
async fn read_on(
    db: &mut PgConnection,
    deployment: &ProvisioningDeployment,
    company: CompanyId,
    unit: DepartmentId,
) -> AppResult<Value> {
    let state = crate::adapters::persistence::blueprint::read(
        db,
        company.as_uuid(),
        unit,
        deployment.catalogue(),
        crate::adapters::persistence::blueprint::PrincipalProjection::ConfiguredAddresses,
    )
    .await?;
    let blueprint = match export::export(&state) {
        Ok(blueprint) => blueprint,
        Err(error) => return tools::refusal_error(error),
    };
    let document: Value =
        serde_json::from_slice(&export::encode(&blueprint, parse::Encoding::Json)?)
            .map_err(|_| AppError::Internal("blueprint export is not JSON".into()))?;
    let children = state
        .units
        .iter()
        .filter(|record| record.department.parent_id == Some(unit))
        .map(|record| record.department.slug.to_string())
        .collect();
    let available = available_on(db, deployment, company, unit).await?;
    tools::read_result(document, available, children)
}

/// What a document under `unit` may reference (05A.4), each list bounded.
pub(in crate::adapters::persistence) async fn available_on(
    db: &mut PgConnection,
    deployment: &ProvisioningDeployment,
    company: CompanyId,
    unit: DepartmentId,
) -> AppResult<Value> {
    let company = company.as_uuid();
    let allow_agent_procedures: bool =
        sqlx::query_scalar("SELECT allow_agent_procedures FROM companies WHERE id = $1")
            .bind(company)
            .fetch_one(&mut *db)
            .await?;
    let chain: Vec<Uuid> = sqlx::query_scalar(
        "WITH RECURSIVE up(id, parent_id, depth) AS ( \
           SELECT id, parent_id, 0 FROM departments WHERE company_id=$1 AND id=$2 \
           UNION ALL SELECT d.id, d.parent_id, up.depth + 1 FROM departments AS d \
           JOIN up ON d.company_id=$1 AND d.id=up.parent_id WHERE up.depth < 16) \
         SELECT id FROM up ORDER BY depth",
    )
    .bind(company)
    .bind(unit.as_uuid())
    .fetch_all(&mut *db)
    .await?;
    let limit = (tools::MAX_AVAILABLE_ENTRIES + 1) as i64;
    let models: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT connection.provider, model, unit.slug::text FROM company_model_connections AS connection \
         CROSS JOIN LATERAL unnest(connection.models) AS model \
         JOIN departments AS unit ON unit.company_id=connection.company_id AND unit.id=connection.unit_id \
         WHERE connection.company_id=$1 AND connection.api_key IS NOT NULL \
           AND connection.unit_id = ANY($2) ORDER BY connection.provider, model LIMIT $3",
    )
    .bind(company)
    .bind(&chain)
    .bind(limit)
    .fetch_all(&mut *db)
    .await?;
    let skills: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT skill.slug::text, rev.name, unit.slug::text FROM skills AS skill \
         JOIN skill_revisions AS rev ON rev.skill_id=skill.id AND rev.id=skill.current_revision_id \
         JOIN departments AS unit ON unit.company_id=skill.company_id AND unit.id=skill.unit_id \
         WHERE skill.company_id=$1 AND skill.unit_id = ANY($2) AND rev.access_level = 0 ORDER BY skill.slug LIMIT $3",
    )
    .bind(company)
    .bind(&chain)
    .bind(limit)
    .fetch_all(&mut *db)
    .await?;
    let mcp_rows: Vec<(String, String, i16, Value, Value)> = sqlx::query_as(
        "SELECT connection.slug::text, unit.slug::text, connection.access_level::smallint, \
                connection.discovery_json, \
                COALESCE((SELECT jsonb_agg(jsonb_build_object( \
                    'name', op.name, \
                    'snapshot', op.snapshot \
                  ) ORDER BY op.name) \
                  FROM (SELECT operation.name, operation.snapshot \
                        FROM workflow_mcp_operations AS operation \
                        JOIN company_mcp_tool_grants AS grant_row \
                          ON grant_row.company_id=operation.company_id \
                         AND grant_row.connection_id=operation.connection_id \
                         AND grant_row.tool_name=operation.snapshot -> 'contract' ->> 'name' \
                         AND grant_row.revoked_at IS NULL \
                        WHERE operation.company_id=connection.company_id \
                          AND operation.connection_id=connection.id \
                          AND operation.revoked_at IS NULL \
                        ORDER BY operation.name LIMIT 50) AS op), '[]'::jsonb) \
         FROM company_mcp_connections AS connection \
         JOIN departments AS unit ON unit.company_id=connection.company_id AND unit.id=connection.unit_id \
         WHERE connection.company_id=$1 AND connection.enabled AND connection.deleted_at IS NULL \
           AND connection.google_app_id IS NULL \
           AND connection.unit_id = ANY($2) ORDER BY connection.slug LIMIT $3",
    )
    .bind(company)
    .bind(&chain)
    .bind(limit)
    .fetch_all(&mut *db)
    .await?;
    let http_rows: Vec<(String, String, String, i16, Value)> = sqlx::query_as(
        "SELECT connection.slug::text, unit.slug::text, connection.origin, \
                connection.access_level::smallint, \
                COALESCE((SELECT jsonb_agg(jsonb_build_object( \
                    'name', op.name, \
                    'snapshot', op.snapshot \
                  ) ORDER BY op.name) \
                  FROM (SELECT operation.name, operation.snapshot \
                        FROM workflow_http_operations AS operation \
                        WHERE operation.company_id=connection.company_id \
                          AND operation.connection_id=connection.id \
                          AND operation.revoked_at IS NULL \
                        ORDER BY operation.name LIMIT 50) AS op), '[]'::jsonb) \
         FROM workflow_http_connections AS connection \
         JOIN departments AS unit ON unit.company_id=connection.company_id AND unit.id=connection.unit_id \
         WHERE connection.company_id=$1 AND connection.enabled \
           AND connection.unit_id = ANY($2) ORDER BY connection.slug LIMIT $3",
    )
    .bind(company)
    .bind(&chain)
    .bind(limit)
    .fetch_all(&mut *db)
    .await?;
    let procedures: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT definition.id, definition.title, unit.slug::text FROM workflow_definitions AS definition \
         JOIN departments AS unit ON unit.company_id=definition.company_id \
           AND unit.id=definition.managing_department_id \
         WHERE definition.company_id=$1 AND definition.managing_department_id = ANY($2) \
           AND NOT definition.archived AND definition.owner_agent_id IS NULL \
           AND definition.template_origin IS NULL ORDER BY definition.title, definition.id LIMIT $3",
    )
    .bind(company)
    .bind(&chain)
    .bind(limit)
    .fetch_all(&mut *db)
    .await?;
    let mut truncated = Vec::new();
    let mut bounded = |name: &'static str, entries: Vec<Value>| {
        if entries.len() > tools::MAX_AVAILABLE_ENTRIES {
            truncated.push(name);
        }
        Value::Array(
            entries
                .into_iter()
                .take(tools::MAX_AVAILABLE_ENTRIES)
                .collect(),
        )
    };
    let models = bounded(
        "models",
        models
            .into_iter()
            .map(|(provider, model, unit)| json!({"provider": provider, "model": model, "unit": unit}))
            .collect(),
    );
    let skills = bounded(
        "skills",
        skills
            .into_iter()
            .map(|(slug, name, unit)| json!({"slug": slug, "name": name, "unit": unit}))
            .collect(),
    );
    let mcp_connections = bounded(
        "mcp_connections",
        mcp_rows
            .into_iter()
            .map(|(slug, unit, access_level, discovery, ops)| {
                let operations = summarize_operations(&ops, Some(&discovery));
                json!({
                    "slug": slug,
                    "unit": unit,
                    "access_level": access_level,
                    "operations": operations,
                })
            })
            .collect(),
    );
    let http_connections = bounded(
        "http_connections",
        http_rows
            .into_iter()
            .map(|(slug, unit, origin, access_level, ops)| {
                let operations = summarize_operations(&ops, None);
                json!({
                    "slug": slug,
                    "unit": unit,
                    "origin": origin,
                    "access_level": access_level,
                    "operations": operations,
                })
            })
            .collect(),
    );
    let procedures = bounded(
        "procedures",
        procedures
            .into_iter()
            .map(|(id, title, unit)| json!({"id": id, "title": title, "unit": unit}))
            .collect(),
    );
    let templates = bounded(
        "templates",
        deployment
            .catalogue()
            .entries()
            .iter()
            .map(|template| json!({"id": template.id().as_str(), "title": template.title()}))
            .collect(),
    );
    let mut available = json!({
        "capabilities": {
            "allow_agent_procedures": allow_agent_procedures,
        },
        "models": models,
        "skills": skills,
        "mcp_connections": mcp_connections,
        "http_connections": http_connections,
        "templates": templates,
        "procedures": procedures,
        "roles": DepartmentRole::ALL.map(DepartmentRole::as_str),
        "truncated": truncated,
    });
    if allow_agent_procedures {
        let allowed_steps: Vec<&str> = crate::application::workflow::registry::TYPES
            .iter()
            .copied()
            .filter(|kind| *kind != "local_agent.run" && !deployment.refused_kinds().contains(kind))
            .collect();
        if let Value::Object(map) = &mut available {
            map.insert(
                "workflow_grammar".into(),
                json!({
                    "format_version": 1,
                    "required_top_level_fields": [
                        "format_version",
                        "workflow_id",
                        "input_schema",
                        "parameter_schema",
                        "output_schema",
                        "resources",
                        "entry",
                        "steps",
                        "limits"
                    ],
                    "allowed_step_types": allowed_steps,
                    "resource_slots": {
                        "yaml": "resources: [{slot: <name>, kind: http|mcp}]",
                        "procedure_operations": "procedures[].operations: [{slot: <name>, http: {connection: <slug>, operation: <op>}} | {slot: <name>, mcp: {connection: <slug>, operation: <op>}}]",
                        "binding_resources": "desks[].bindings[].resources: {<slot>: {http: <slug>} | {mcp: <slug>}}"
                    },
                    "expressions": {
                        "literal": "{literal: <json>}",
                        "ref": "{ref: \"/input/<field>\" | \"/steps/<step_id>/output/<field>\" | \"/params/<field>\"}",
                        "object": "{object: {<key>: <expr>}}"
                    },
                    "step_inputs": {
                        "http.request": "{connection: {literal: <slot>}, method: {literal: \"GET\"|\"HEAD\"|\"POST\"|\"PUT\"|\"PATCH\"|\"DELETE\"|\"OPTIONS\"}, path: <expr>, headers?: <expr>, body?: <expr>}",
                        "mcp.call": "{connection: {literal: <slot>}, tool: {literal: <op>}, arguments: <expr>}",
                        "agent.run": "{agent: {literal: <agent_slug>}, context: <expr>, output_schema: {literal: <json_schema>}}"
                    },
                    "routes": {
                        "success": "{success: \"<next_step_id>\" | \"$end\"}",
                        "choices": "{choices: {<choice>: \"<next_step_id>\" | \"$end\"}}"
                    },
                    "limits": {
                        "max_agent_procedures_per_apply": 4,
                        "max_agent_procedure_bytes": 16384
                    }
                }),
            );
        }
    }
    Ok(available)
}

const MAX_OPERATION_SUMMARY_CHARS: usize = 200;

/// Concise `{name, summary}` entries for available HTTP and MCP operations, without secrets.
fn summarize_operations(ops: &Value, discovery: Option<&Value>) -> Vec<Value> {
    let descriptions: std::collections::HashMap<&str, &str> = discovery
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            let name = tool.get("name")?.as_str()?;
            let desc = tool.get("description")?.as_str()?.trim();
            (!desc.is_empty()).then_some((name, desc))
        })
        .collect();
    ops.as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.get("name")?.as_str()?;
            let snapshot = entry.get("snapshot").unwrap_or(&Value::Null);
            let contract_name = snapshot
                .pointer("/contract/name")
                .and_then(Value::as_str)
                .unwrap_or(name);
            let description = descriptions
                .get(contract_name)
                .or_else(|| descriptions.get(name))
                .copied();
            let summary = operation_summary(description, snapshot);
            Some(json!({"name": name, "summary": summary}))
        })
        .collect()
}

fn operation_summary(description: Option<&str>, snapshot: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(desc) = description.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(desc.to_owned());
    }
    if let Some(effect) = snapshot.pointer("/policy/effect").and_then(Value::as_str) {
        parts.push(format!("effect: {effect}"));
    }
    if let Some(props) = snapshot
        .pointer("/contract/input_schema/properties")
        .and_then(Value::as_object)
        && !props.is_empty()
    {
        let required: std::collections::HashSet<&str> = snapshot
            .pointer("/contract/input_schema/required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut keys: Vec<String> = props
            .keys()
            .take(12)
            .map(|key| {
                if required.contains(key.as_str()) {
                    format!("{key}*")
                } else {
                    key.clone()
                }
            })
            .collect();
        if props.len() > 12 {
            keys.push("…".into());
        }
        parts.push(format!("inputs: {}", keys.join(", ")));
    }
    let joined = parts.join(" · ");
    let mut summary: String = joined.chars().take(MAX_OPERATION_SUMMARY_CHARS).collect();
    if joined.chars().count() > MAX_OPERATION_SUMMARY_CHARS {
        summary.push('…');
    }
    summary
}

/// `apply_blueprint` (05B.4–05B.8): as the approver, under the company row this transaction
/// took first, inside a hold bounded by the transaction's own attempt (D1.4a, R7-F2).
#[allow(clippy::too_many_arguments)]
async fn apply_blueprint_on(
    tx: &mut Transaction<'_, Postgres>,
    deployment: &ProvisioningDeployment,
    pool: &PgPool,
    action: &FrozenAction,
    subject: &ApprovalSubject,
    window: EffectWindow,
    proposer: Proposer,
    arguments: ApplyBlueprint,
) -> AppResult<Value> {
    let request = action.request();
    let company = request.scope.company;
    let no_approver = || {
        tools::blueprint_error(
            tools::NO_APPROVER,
            "No current member approved this exact proposal; nothing was applied",
        )
    };
    let Some(approver) = super::decisions::approvals::approver_on(
        tx,
        request.scope,
        subject,
        action.operation_digest().as_str(),
    )
    .await?
    else {
        return Ok(no_approver());
    };
    let Some(own_unit) = run_unit_on(tx, request.scope).await? else {
        return Ok(outside_run_unit("This run has no unit of its own"));
    };
    let Some(target) = unit_by_slug_on(tx, company, &arguments.target).await? else {
        return Ok(tools::blueprint_error(
            "blueprint.unknown_reference",
            "No unit has this slug",
        ));
    };
    // The approver's account is in this transaction's sorted account union (D1.4); this takes
    // what `begin_department_write` takes after its accounts, on the action transaction.
    let team = crate::adapters::persistence::company_invite::authority::TeamScope {
        actor_id: approver.user_id,
        company_id: company.as_uuid(),
    };
    match crate::adapters::persistence::company_invite::authority::lock_team(tx, team, None).await {
        Ok(_) => {}
        Err(AppError::NotFound(_)) => return Ok(no_approver()),
        Err(error) => return Err(error),
    }
    // Under the approver's locks: one who manages nothing here gets a receipt (05B.5).
    if crate::adapters::persistence::administration::management_role_on(
        tx,
        approver.user_id,
        company,
        ManagementTarget::Unit(target),
    )
    .await?
    .is_none()
    {
        return Ok(tools::blueprint_error(
            "blueprint.approver_not_permitted",
            "The approver does not manage this unit; nothing was applied",
        ));
    }
    let blueprint = match parse::parse(
        &tools::document_bytes(&arguments.document)?,
        parse::Encoding::Json,
    ) {
        Ok(blueprint) => blueprint,
        Err(error) => return tools::refusal_error(error),
    };
    let command = ApplyCommand {
        company,
        actor: WorkflowActor::authenticated(approver.user_id)?,
        target,
        document_digest: canonical::document_digest(&blueprint)?,
        blueprint,
        plan_digest: arguments.plan_digest,
        // A replay of this invocation reuses its one application (S1).
        key: format!("agent:{}", subject.invocation.as_uuid()),
        // An agent's plan cannot open public access (D1.3), so public ingress is never needed.
        spam: crate::application::use_cases::agent::SpamScanning::Unavailable,
        origin: ApplyOrigin::Agent(AgentProposal {
            run: request.scope.run.as_uuid(),
            invocation: subject.invocation.as_uuid(),
            proposer: proposer.principal,
            proposer_label: proposer.label,
            own_unit,
            selected_agents: proposer.selected,
        }),
    };
    let hold = Hold::within(window.locked, deployment.hold_limits(), window.until);
    if hold.past_deadline() {
        // Only the wait for this transaction's locks used the time: nothing was done, so the
        // attempt rolls back and the step retries this approved call, rather than committing a
        // deadline that would spend the approval and tell the agent to split a plan that fits
        // (B2-R1-F2).
        return Err(crate::adapters::persistence::company_invite::authority::busy());
    }
    let outcome = Box::pin(apply_on(tx, pool, deployment, &command, hold)).await?;
    // The action transaction's own bound, not the company write's, until its commit (B1-R1-S1).
    super::persistence_bound::set_server_timeouts(
        tx,
        window
            .until
            .saturating_duration_since(std::time::Instant::now()),
    )
    .await?;
    tools::apply_result(outcome)
}

/// The check before an apply proposal may park (D1.8 r2–r3), in its own read transaction.
pub struct PostgresBlueprintProposals {
    persistence: PostgresPersistence,
    deployment: ProvisioningDeployment,
}

impl PostgresBlueprintProposals {
    pub fn new(persistence: PostgresPersistence, deployment: ProvisioningDeployment) -> Self {
        Self {
            persistence,
            deployment,
        }
    }
}

#[async_trait]
impl tools::BlueprintProposals for PostgresBlueprintProposals {
    async fn check_proposal(
        &self,
        request: &ActionRequest,
        subject: &ApprovalSubject,
    ) -> AppResult<Option<Value>> {
        let mut tx = begin_http(&self.persistence).await?;
        let checked = Box::pin(proposal_refusal_on(
            &mut tx,
            &self.deployment,
            request,
            subject,
        ))
        .await;
        tx.rollback().await?;
        checked
    }
}

/// The tool error that keeps a proposal from asking anyone, or `None` (D1.8): a requester who
/// manages the target, the target at or below the run's unit, a document that parses and an
/// Agent-origin plan with no refusals whose digest is the one proposed. Skipped once anything is
/// recorded for the invocation: a reopen or replay answers from what was saved (r3).
async fn proposal_refusal_on(
    db: &mut PgConnection,
    deployment: &ProvisioningDeployment,
    request: &ActionRequest,
    subject: &ApprovalSubject,
) -> AppResult<Option<Value>> {
    let recorded: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_decisions WHERE company_id=$1 AND execution_id=$2 \
           AND action_invocation_id=$3) \
         OR EXISTS(SELECT 1 FROM workflow_action_dispatches WHERE company_id=$1 \
           AND execution_id=$2 AND invocation_id=$3)",
    )
    .bind(request.scope.company.as_uuid())
    .bind(request.scope.execution.as_uuid())
    .bind(subject.invocation.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    if recorded {
        return Ok(None);
    }
    let arguments = ApplyBlueprint::parse(&request.arguments)?;
    let Some(proposer) = proposer_on(db, request).await? else {
        return Ok(Some(forbidden()));
    };
    let reach = match reach_on(db, request.scope, &arguments.target).await? {
        Ok(reach) => reach,
        Err(refused) => return Ok(Some(refused)),
    };
    let planned = match plan_on(
        db,
        deployment,
        request.scope,
        &reach,
        &proposer,
        &arguments.proposal(),
    )
    .await?
    {
        Ok(planned) => planned,
        Err(refused) => return Ok(Some(refused)),
    };
    Ok(match planned.outcome {
        Err(refusals) => tools::apply_result(Err(
            crate::application::ports::blueprint::ApplyRefusal::Refused(refusals),
        ))
        .map(Some)?,
        Ok(change) if change.plan_digest != arguments.plan_digest => tools::apply_result(Err(
            crate::application::ports::blueprint::ApplyRefusal::Stale {
                plan_digest: change.plan_digest,
            },
        ))
        .map(Some)?,
        Ok(_) => None,
    })
}

impl PostgresBlueprintProposals {
    /// The decision page's view of an `apply_blueprint` proposal for `viewer` (05C.3), in its
    /// own read transaction; `None` when the decision approves another action. The caller has
    /// read the decision as `viewer`, which authorized them.
    pub async fn review(
        &self,
        company: CompanyId,
        viewer: WorkflowActor,
        decision: crate::application::workflow::decisions::DecisionId,
    ) -> AppResult<Option<BlueprintReview>> {
        let mut tx = begin_http(&self.persistence).await?;
        let reviewed = Box::pin(review_on(
            &mut tx,
            &self.deployment,
            company,
            viewer,
            decision,
        ))
        .await;
        tx.rollback().await?;
        reviewed
    }
}

/// Plans the frozen document as the apply would if `viewer` approved now: origin `Agent` with the
/// run's own unit and agents, read and marked for `viewer` (D1.7 r9 R8-S1).
async fn review_on(
    db: &mut PgConnection,
    deployment: &ProvisioningDeployment,
    company: CompanyId,
    viewer: WorkflowActor,
    decision: crate::application::workflow::decisions::DecisionId,
) -> AppResult<Option<BlueprintReview>> {
    let operation: Option<Value> = sqlx::query_scalar(
        "SELECT intent.operation FROM workflow_decisions AS decision \
         JOIN workflow_action_intents AS intent ON intent.company_id=decision.company_id \
           AND intent.id=decision.action_invocation_id \
         WHERE decision.company_id=$1 AND decision.id=$2",
    )
    .bind(company.as_uuid())
    .bind(decision.0)
    .fetch_optional(&mut *db)
    .await?;
    let Some(operation) = operation else {
        return Ok(None);
    };
    let action = FrozenAction::restore(operation)?;
    // The same predicate that makes its approver the actor (B3-R1-S1).
    if !super::decisions::approvals::approves_as_actor(&action) {
        return Ok(None);
    }
    let request = action.request();
    let unavailable = |value: Value| BlueprintReview::Unavailable {
        code: value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        message: value["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    };
    // The page must still render if the frozen arguments do not parse; the apply refuses them.
    let Ok(arguments) = ApplyBlueprint::parse(&request.arguments) else {
        return Ok(Some(BlueprintReview::Unavailable {
            code: crate::application::workflow::provisioning::PROVISIONING_INVALID.to_owned(),
            message: "The proposed arguments are not a blueprint apply".to_owned(),
        }));
    };
    let Some(proposer) = proposer_on(db, request).await? else {
        return Ok(Some(unavailable(forbidden())));
    };
    let Some(own_unit) = run_unit_on(db, request.scope).await? else {
        return Ok(Some(unavailable(outside_run_unit(
            "This run has no unit of its own",
        ))));
    };
    let Some(unit) = unit_by_slug_on(db, company, &arguments.target).await? else {
        return Ok(Some(unavailable(tools::blueprint_error(
            "blueprint.unknown_reference",
            "No unit has this slug",
        ))));
    };
    let reach = Reach {
        requester: viewer,
        own_unit,
        unit,
    };
    let planned = match plan_on(
        db,
        deployment,
        request.scope,
        &reach,
        &proposer,
        &arguments.proposal(),
    )
    .await?
    {
        Ok(planned) => planned,
        Err(refused) => return Ok(Some(unavailable(refused))),
    };
    let marks = viewer_on(db, company, viewer, &planned.inputs).await?;
    let archived = match &planned.outcome {
        Ok(change) => archived_agents_on(db, company, change).await?,
        Err(_) => Default::default(),
    };
    blueprint_review::review(
        planned.outcome,
        &planned.inputs,
        &marks,
        arguments.plan_digest,
        &archived,
    )
    .map(Some)
}

/// For each unit `change` archives, the agents placed in its subtree by membership or role,
/// by name, at most [`blueprint_review::MAX_ARCHIVED_AGENTS`] each.
async fn archived_agents_on(
    db: &mut PgConnection,
    company: CompanyId,
    change: &ChangePlan,
) -> AppResult<std::collections::BTreeMap<Uuid, Vec<String>>> {
    let mut archived = std::collections::BTreeMap::new();
    for step in &change.steps {
        let crate::application::blueprint::operation::Operation::ArchiveUnit { unit } =
            step.operation
        else {
            continue;
        };
        let agents: Vec<String> = sqlx::query_scalar(
            "SELECT agent.name FROM principals AS principal \
             JOIN agents AS agent ON agent.company_id=principal.company_id \
               AND agent.id=principal.agent_id \
             WHERE principal.company_id=$1 AND ( \
               EXISTS (SELECT 1 FROM department_members AS member \
                 WHERE member.company_id=$1 AND member.principal_id=principal.id \
                   AND unit_reaches($1, member.department_id, $2)) \
               OR EXISTS (SELECT 1 FROM department_roles AS holder \
                 WHERE holder.company_id=$1 AND holder.principal_id=principal.id \
                   AND unit_reaches($1, holder.department_id, $2))) \
             ORDER BY agent.name, agent.id LIMIT $3",
        )
        .bind(company.as_uuid())
        .bind(unit)
        .bind(blueprint_review::MAX_ARCHIVED_AGENTS as i64)
        .fetch_all(&mut *db)
        .await?;
        archived.insert(unit, agents);
    }
    Ok(archived)
}
