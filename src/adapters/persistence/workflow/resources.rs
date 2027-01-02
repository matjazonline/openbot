use super::*;
use crate::application::workflow::binding::{ResourceDirectory, ResourceStatus, validate_resource};

/// HTTP connections, company MCP connections and the company's built-in messaging resource
/// (identified by the company itself) are the supported resource owners. Supported contracts
/// are the currently approved operation names; a ready resource still grants nothing by itself.
pub(super) async fn inspect_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    id: RuntimeResourceId,
) -> AppResult<Option<ResourceStatus>> {
    if id.as_uuid() == company.as_uuid() {
        // The caller already holds the company authority this resource is owned by.
        return message::messaging_status(company).map(Some);
    }
    if let Some(connection) = http::connection_on(tx, company, id.as_uuid()).await? {
        return http::status_on(tx, &connection).await.map(Some);
    }
    if let Some(status) = jev::status_on(tx, company, id.as_uuid()).await? {
        return Ok(Some(status));
    }
    match mcp::connection_on(tx, company, id.as_uuid()).await? {
        Some(connection) => mcp::status_on(tx, &connection).await.map(Some),
        None => Ok(None),
    }
}

/// The draft steps that use a selected tool, for naming them in a publication refusal (Plan07
/// 01B.2): steps whose literal `connection` is the selection's slot (and literal `tool`, when
/// they name one, its tool), or for an unslotted tool, whose literal `tool` is its name. A step
/// that picks it through an expression is not named. Empty when none is found.
pub(super) fn steps_using(source: &str, slot: Option<&str>, tool: &str) -> String {
    let Ok(source) = serde_json::from_str::<serde_json::Value>(source) else {
        return String::new();
    };
    let steps: Vec<&str> = source["steps"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, step)| {
            let with = &step["with"];
            match slot {
                Some(slot) => {
                    with["connection"]["literal"] == slot
                        && (with["tool"].is_null() || with["tool"]["literal"] == tool)
                }
                None => with["tool"]["literal"] == tool,
            }
        })
        .map(|(id, _)| id.as_str())
        .collect();
    match steps.as_slice() {
        [] => String::new(),
        [step] => format!(", used by step {step}"),
        steps => format!(", used by steps {}", steps.join(", ")),
    }
}

/// Who may use or inspect a runtime resource (Plan07 decision f; Plan 11 04A.2):
/// - HTTP or MCP connections: any current company member (unit reach is checked separately).
/// - Built-in messaging (`id == company`): any current unit manager (per-run unit management and
///   view are enforced by the reconciliation/action commands themselves).
/// - Company-wide TypeSafe (JEV) connections: company administration (owner or root admin).
pub(super) async fn authorize_use_on(
    db: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    id: Uuid,
) -> AppResult<()> {
    let connection: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_http_connections WHERE company_id=$1 AND id=$2) \
         OR EXISTS(SELECT 1 FROM company_mcp_connections WHERE company_id=$1 AND id=$2 \
         AND deleted_at IS NULL)",
    )
    .bind(company.as_uuid())
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    if connection {
        authority::authorize_person_with_locks(db, company, actor, super::row_locks::RowLocks::Wait)
            .await
            .map(|_| ())
    } else if id == company.as_uuid() {
        authority::authorize_person_with_locks(
            db,
            company,
            actor,
            super::row_locks::RowLocks::Wait,
        )
        .await?;
        super::super::administration::management_role_on(
            db,
            actor.user_id(),
            company,
            crate::application::ports::administration::ManagementTarget::AnyUnit,
        )
        .await?
        .ok_or_else(missing)?;
        Ok(())
    } else {
        authority::authorize_company_admin(db, company, actor)
            .await
            .map(|_| ())
    }
}

#[async_trait]
impl ResourceDirectory for PostgresPersistence {
    async fn inspect(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: RuntimeResourceId,
    ) -> AppResult<Option<ResourceStatus>> {
        let mut tx = self.pool.begin().await?;
        authorize_use_on(&mut tx, company, actor, id.as_uuid()).await?;
        let status = inspect_on(&mut tx, company, id).await?;
        tx.commit().await?;
        Ok(status)
    }
}

pub(super) struct ReadinessSelection<'a> {
    pub company: CompanyId,
    pub bundle: &'a PublishedBundle,
    pub resources:
        &'a std::collections::BTreeMap<crate::domain::workflow::ResourceName, RuntimeResourceId>,
    pub params: &'a serde_json::Value,
    /// Where workflow-level connections must be reachable from (Plan07): the association's base
    /// department, the root when `None`.
    pub reach: Option<crate::entities::department::DepartmentId>,
    pub stage: crate::app_error::UnitCheckStage,
}

impl<'a> ReadinessSelection<'a> {
    pub(super) fn of(
        binding: &'a binding::ConfiguredBinding,
        reach: Option<crate::entities::department::DepartmentId>,
        stage: crate::app_error::UnitCheckStage,
    ) -> Self {
        Self {
            company: binding.company_id(),
            bundle: binding.bundle(),
            resources: binding.resources(),
            params: binding.params(),
            reach,
            stage,
        }
    }
}

/// The start of a run's reach for workflow-level connections (Plan07 decision d): the
/// association's base department, which equals the run's base read set; the root when none.
pub(super) async fn association_reach_on(
    tx: &mut PgConnection,
    company: CompanyId,
    association: crate::application::workflow::RelatedAssociation,
) -> AppResult<Option<crate::entities::department::DepartmentId>> {
    Ok(super::role_binding::context_on(tx, company, association)
        .await?
        .ok())
}

/// A run's reach once it exists: its base scope rows' own unit (the root when the chain was
/// empty), the same start admission used.
pub(super) async fn run_reach_on(
    tx: &mut PgConnection,
    company: CompanyId,
    run: crate::domain::workflow::RunId,
) -> AppResult<Option<crate::entities::department::DepartmentId>> {
    let unit: Option<Uuid> = sqlx::query_scalar(
        "SELECT unit_id FROM workflow_run_scopes WHERE company_id=$1 AND run_id=$2 \
         AND acting_principal_id IS NULL AND access='read' AND own LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(tx)
    .await?;
    Ok(unit.map(crate::entities::department::DepartmentId::new))
}

/// A slot's HTTP or MCP connection must belong to a unit in reach (Plan07 01B.3, D8).
async fn check_connection_unit_on(
    tx: &mut PgConnection,
    configuration: &ReadinessSelection<'_>,
    slot: &crate::domain::workflow::ResourceName,
    id: Uuid,
) -> AppResult<()> {
    use crate::application::ports::unit_resources::UnitResourceKind;
    let owner: Option<(String, bool)> = sqlx::query_as(
        "SELECT kind, unit_reaches($1, COALESCE($3, (SELECT id FROM departments \
            WHERE company_id=$1 AND is_root)), unit_id) FROM ( \
            SELECT 'http' AS kind, unit_id FROM workflow_http_connections \
                WHERE company_id=$1 AND id=$2 \
            UNION ALL SELECT 'mcp', unit_id FROM company_mcp_connections \
                WHERE company_id=$1 AND id=$2 AND unit_id IS NOT NULL) AS owner",
    )
    .bind(configuration.company.as_uuid())
    .bind(id)
    .bind(configuration.reach.map(|unit| unit.as_uuid()))
    .fetch_optional(&mut *tx)
    .await?;
    match owner {
        Some((kind, false)) => Err(AppError::ResourceOutsideUnit(
            crate::app_error::ResourceOutsideUnit {
                stage: configuration.stage,
                kind: if kind == "http" {
                    UnitResourceKind::HttpConnection
                } else {
                    UnitResourceKind::McpConnection
                },
                resource: id,
                name: slot.as_str().to_owned(),
            },
        )),
        _ => Ok(()),
    }
}

pub(super) async fn check_readiness(
    tx: &mut Transaction<'_, Postgres>,
    configuration: ReadinessSelection<'_>,
) -> AppResult<()> {
    let company = configuration.company;
    use crate::application::workflow::meta_review;
    if meta_review::applies(configuration.bundle) {
        let pins = meta_review::connection_pins(configuration.resources, configuration.params)?;
        mcp::verify_review_pins_on(tx, company, &pins).await?;
    }
    let definition = configuration.bundle.compiled().graph().definition();
    for tool in &configuration.bundle.snapshots().tools {
        let slot = match tool.kind() {
            ToolKind::LocalAgent => {
                if !crate::application::local_agents::workflow::is_trusted_snapshot(tool)? {
                    return Err(missing());
                }
                continue;
            }
            ToolKind::Message => {
                authority::builtin_message_tool(tool)?;
                continue;
            }
            ToolKind::Provisioning => {
                authority::builtin_provisioning_tool(tool)?;
                continue;
            }
            ToolKind::Escalation => {
                authority::builtin_escalation_tool(tool)?;
                continue;
            }
            ToolKind::Knowledge => {
                authority::builtin_knowledge_tool(tool)?;
                continue;
            }
            ToolKind::ChannelCall => {
                authority::builtin_channel_call_tool(tool)?;
                continue;
            }
            ToolKind::GoalStatus => {
                authority::builtin_goal_status_tool(tool)?;
                continue;
            }
            ToolKind::RunDiagnostics => {
                authority::builtin_run_diagnostics_tool(tool)?;
                continue;
            }
            ToolKind::Learning => {
                authority::builtin_propose_learning_tool(tool)?;
                continue;
            }
            ToolKind::Memory => {
                authority::builtin_memory_tool(tx, tool, super::workflow_tools::ToolCheck::Run)
                    .await?;
                continue;
            }
            ToolKind::Http => {
                http::registered_on(
                    tx,
                    company,
                    tool,
                    http::ConnectionReach::From(configuration.reach),
                )
                .await?;
                continue;
            }
            // A frozen pin runs while its name is registered for the same workflow (P07-Q2).
            ToolKind::Workflow(_) => {
                super::workflow_tools::registered_on(
                    tx,
                    company,
                    tool,
                    super::workflow_tools::ToolCheck::Run,
                )
                .await?;
                continue;
            }
            ToolKind::Slot(slot) => slot,
        };
        let id = match configuration.resources.get(slot) {
            Some(id) => id.as_uuid(),
            None if definition
                .resources
                .iter()
                .any(|resource| &resource.slot == slot && resource.optional) =>
            {
                continue;
            }
            None => return Err(missing()),
        };
        match slot_kind(definition, slot) {
            Some("http") => {
                let connection = http::connection_on(tx, company, id)
                    .await?
                    .ok_or_else(missing)?;
                http::policy_on(tx, connection.company, connection.id, tool).await?;
            }
            Some("mcp") => {
                let connection = mcp::connection_on(tx, company, id)
                    .await?
                    .ok_or_else(missing)?;
                mcp::check_selection_on(tx, &connection, definition.version_id, tool).await?;
                mcp::policy_on(tx, &connection, tool).await?;
            }
            _ => return Err(missing()),
        }
    }
    for requirement in &configuration
        .bundle
        .compiled()
        .graph()
        .definition()
        .resources
    {
        let id = match configuration.resources.get(&requirement.slot) {
            Some(id) => *id,
            None if requirement.optional => continue,
            None => return Err(missing()),
        };
        check_connection_unit_on(tx, &configuration, &requirement.slot, id.as_uuid()).await?;
        let status = inspect_on(tx, configuration.company, id)
            .await?
            .ok_or_else(missing)?;
        if status.kind.as_str() == "mcp"
            && status
                .supported_contracts
                .iter()
                .any(|c| c.as_str() == super::sheets_runtime::GOOGLE_SHEETS_CONTRACT)
            && requirement.contract.as_ref().map(|c| c.as_str())
                != Some(super::sheets_runtime::GOOGLE_SHEETS_CONTRACT)
        {
            return Err(AppError::BadRequest(format!(
                "Resource slot {} must declare contract {}",
                requirement.slot,
                super::sheets_runtime::GOOGLE_SHEETS_CONTRACT
            )));
        }
        validate_resource(configuration.company, id, requirement, &status)?;
    }
    check_pinned_children_and_sheets_on(tx, &configuration).await?;
    jev_binding_models(tx, &configuration).await
}

/// Validates root AND every pinned child bundle's slotted MCP tool selections/policies
/// and `google-sheets-v1` declared files + step `(spreadsheet_id, tool)` grants against
/// the bound connections. Pinned children use their own `spreadsheets` declarations on
/// the parent's bound connection for each slot.
async fn check_pinned_children_and_sheets_on(
    tx: &mut Transaction<'_, Postgres>,
    configuration: &ReadinessSelection<'_>,
) -> AppResult<()> {
    let company = configuration.company;
    let root_version = configuration
        .bundle
        .compiled()
        .graph()
        .definition()
        .version_id;
    let mut visited = std::collections::BTreeSet::new();
    let mut pending = vec![configuration.bundle];
    while let Some(bundle) = pending.pop() {
        let definition = bundle.compiled().graph().definition();
        if !visited.insert(definition.version_id) {
            continue;
        }
        // Check slotted MCP tool selections & policies on pinned children (root's tools were
        // already checked above).
        if definition.version_id != root_version {
            for tool in &bundle.snapshots().tools {
                let ToolKind::Slot(slot) = tool.kind() else {
                    continue;
                };
                if slot_kind(definition, slot) == Some("mcp") {
                    let id = configuration
                        .resources
                        .get(slot)
                        .ok_or_else(missing)?
                        .as_uuid();
                    let connection = mcp::connection_on(tx, company, id)
                        .await?
                        .ok_or_else(missing)?;
                    mcp::check_selection_on(tx, &connection, definition.version_id, tool).await?;
                    mcp::policy_on(tx, &connection, tool).await?;
                }
            }
        }
        // For every `google-sheets-v1` resource slot in root or pinned child, verify every
        // declared file AND every step `(spreadsheet_id, tool)` pair against the bound connection.
        for requirement in &definition.resources {
            if requirement.kind.as_str() != "mcp"
                || requirement.contract.as_ref().map(|c| c.as_str())
                    != Some(super::sheets_runtime::GOOGLE_SHEETS_CONTRACT)
            {
                continue;
            }
            let id = configuration
                .resources
                .get(&requirement.slot)
                .ok_or_else(missing)?
                .as_uuid();
            let connection = mcp::connection_on(tx, company, id)
                .await?
                .ok_or_else(missing)?;
            let declared_ids: std::collections::BTreeSet<_> =
                requirement.spreadsheets.values().cloned().collect();
            let required_pairs: std::collections::BTreeSet<_> = bundle
                .compiled()
                .sheet_targets()
                .iter()
                .filter(|target| target.slot == requirement.slot)
                .map(|target| {
                    Ok(crate::application::integrations::sheets::GoogleSheetGrant {
                        spreadsheet_id: target.spreadsheet_id.clone(),
                        tool: crate::entities::mcp::McpToolName::try_from(
                            target.tool.as_str().to_owned(),
                        )
                        .map_err(|_| missing())?,
                    })
                })
                .collect::<AppResult<_>>()?;
            super::sheets_runtime::check_slot_grants_on(
                tx,
                company,
                &connection,
                &declared_ids,
                &required_pairs,
                super::CaptureLockMode::ForShare,
            )
            .await?;
        }
        pending.extend(bundle.children().values().map(AsRef::as_ref));
    }
    Ok(())
}

async fn jev_binding_models(
    tx: &mut Transaction<'_, Postgres>,
    configuration: &ReadinessSelection<'_>,
) -> AppResult<()> {
    for (slot, models) in crate::application::workflow::jev::required_models(configuration.bundle)?
    {
        let id = configuration.resources.get(&slot).ok_or_else(missing)?;
        let connection = jev::connection_on(tx, configuration.company, id.as_uuid())
            .await?
            .ok_or_else(jev::revoked)?;
        if !connection.enabled || !models.is_subset(&connection.models) {
            return Err(jev::revoked());
        }
    }
    Ok(())
}

/// The declared resource kind of a tool's slot in this exact workflow definition.
pub(super) fn slot_kind<'a>(
    definition: &'a crate::domain::workflow::WorkflowDefinition,
    slot: &crate::domain::workflow::ResourceName,
) -> Option<&'a str> {
    definition
        .resources
        .iter()
        .find(|resource| &resource.slot == slot)
        .map(|resource| resource.kind.as_str())
}
