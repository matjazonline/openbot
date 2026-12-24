use super::*;
use crate::{
    adapters::persistence::mcp::replace_grants,
    application::{agent::ActionEffect, use_cases::integration_binding::GoogleSetupPhase},
    domain::integrations::AppId,
    entities::mcp::McpToolName,
};

pub(super) fn effect(policy: GoogleMcpTool) -> ActionEffect {
    if policy.read_only() {
        ActionEffect::Read
    } else {
        ActionEffect::Write
    }
}

pub(super) async fn review(
    persistence: &PostgresPersistence,
    company: CompanyId,
    actor: WorkflowActor,
    review: GoogleCatalogReview,
) -> AppResult<()> {
    let mut tx = begin_http(persistence).await?;
    let connection = edit_on(
        &mut tx,
        company,
        actor,
        review.connection,
        review.catalog_revision,
    )
    .await?;
    let setup = google_setup::on(&mut tx, company.as_uuid(), connection.id)
        .await?
        .ok_or_else(missing)?;
    if !matches!(
        setup.phase,
        GoogleSetupPhase::Discovered | GoogleSetupPhase::Reviewed
    ) || connection.enabled
    {
        return Err(conflict());
    }
    let deadline = google_setup::discovery_deadline_on(
        &mut tx,
        company.as_uuid(),
        connection.id,
        setup.proposal,
    )
    .await?;
    let prepared = prepare(company, &connection, &setup.app, review.tools)?;
    let names = prepared
        .iter()
        .map(|(item, _)| item.name.clone())
        .collect::<Vec<_>>();
    replace_grants(&mut tx, company.as_uuid(), connection.id, &names).await?;
    for (item, operation) in prepared {
        register_on(
            &mut tx,
            company,
            connection.id,
            operation,
            item.expected_version,
        )
        .await?;
    }
    let saved = sqlx::query(
        "UPDATE company_mcp_connections SET google_setup_phase='reviewed',revision=revision+1
         WHERE company_id=$1 AND id=$2 AND revision=$3 AND $4>clock_timestamp()",
    )
    .bind(company.as_uuid())
    .bind(connection.id)
    .bind(connection.revision)
    .bind(deadline)
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() != 1 {
        return Err(conflict());
    }
    tx.commit().await?;
    Ok(())
}

fn prepare(
    company: CompanyId,
    connection: &CompanyMcpConnection,
    app: &AppId,
    mut tools: Vec<GoogleToolReview>,
) -> AppResult<Vec<(GoogleToolReview, McpOperation)>> {
    if tools.is_empty() || tools.len() > MAX_MCP_OPERATIONS {
        return Err(invalid());
    }
    tools.sort_by(|a, b| a.name.as_str().cmp(b.name.as_str()));
    if tools.windows(2).any(|pair| pair[0].name == pair[1].name)
        || tools
            .iter()
            .any(|tool| tool.name.as_str() == "create_event")
            && !tools
                .iter()
                .any(|tool| tool.name.as_str() == "suggest_time")
    {
        return Err(invalid());
    }
    let revision = u64::try_from(connection.revision).map_err(|_| invalid())? + 1;
    tools
        .into_iter()
        .map(|item| {
            let policy = GoogleMcpTool::for_app(app, item.name.as_str())?;
            let discovered = exact_tool(connection, &item.name).ok_or_else(invalid)?;
            if !policy.permits_approval(item.approval_required) {
                return Err(invalid());
            }
            let operation = McpOperation::review(
                company,
                discovered,
                effect(policy),
                item.approval_required,
                revision,
            )?;
            Ok((item, operation))
        })
        .collect()
}

fn exact_tool<'a>(
    connection: &'a CompanyMcpConnection,
    name: &McpToolName,
) -> Option<&'a crate::entities::mcp::McpDiscoveredTool> {
    connection
        .discovered_tools
        .iter()
        .find(|tool| tool.name == *name && tool.output_schema.is_some())
}

pub(super) async fn evidence_on(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
    tool: &publication::ToolSnapshot,
    locks: CaptureLockMode,
) -> AppResult<Option<crate::application::workflow::lifecycle::GoogleMcpSelectionEvidence>> {
    use crate::application::workflow::lifecycle::GoogleMcpSelectionEvidence;
    if !reserved_google_mcp(connection.endpoint.as_str()) {
        return Ok(None);
    }
    let authorization = super::super::integration_authority::mcp_snapshot(db, connection)
        .await?
        .ok_or_else(missing)?;
    let policy = policy_for_capture_on(db, connection, tool, locks).await?;
    let version = sqlx::query_scalar(
        "SELECT version FROM workflow_mcp_operations
         WHERE company_id=$1 AND connection_id=$2 AND name=$3 AND revoked_at IS NULL",
    )
    .bind(connection.company_id)
    .bind(connection.id)
    .bind(tool.contract.name.as_str())
    .fetch_optional(db)
    .await?
    .ok_or_else(missing)?;
    Ok(Some(GoogleMcpSelectionEvidence {
        authorization,
        operation_version: version,
        policy_revision: tool.policy.policy_revision,
        approval_required: policy.approval_required,
    }))
}

pub(in crate::adapters::persistence::workflow) async fn check_selection_on(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
    version: VersionId,
    tool: &publication::ToolSnapshot,
) -> AppResult<()> {
    use crate::application::workflow::lifecycle::GoogleMcpSelectionEvidence;
    use sqlx::types::Json;
    let Some(slot) = tool.contract.connection.as_ref() else {
        return if reserved_google_mcp(connection.endpoint.as_str()) {
            Err(missing())
        } else {
            Ok(())
        };
    };
    let frozen: Option<(Option<Uuid>, Json<GoogleMcpSelectionEvidence>)> = sqlx::query_as(
        "SELECT connection_id,google_evidence FROM workflow_version_mcp_selections
         WHERE company_id=$1 AND version_id=$2 AND slot_name=$3 AND tool_name=$4 AND google_evidence IS NOT NULL",
    ).bind(connection.company_id).bind(version.as_uuid()).bind(slot.as_str()).bind(tool.contract.name.as_str())
        .fetch_optional(&mut *db).await?;
    let current = evidence_on(db, connection, tool, CaptureLockMode::ForShare).await?;
    match (frozen, current) {
        (None, None) => Ok(()),
        (Some((Some(id), Json(saved))), Some(current))
            if id == connection.id && saved == current =>
        {
            Ok(())
        }
        _ => Err(missing()),
    }
}

pub(in crate::adapters::persistence::workflow) async fn check_run_selection_on(
    tx: &mut Transaction<'_, Postgres>,
    connection: &CompanyMcpConnection,
    request: &ActionRequest,
) -> AppResult<()> {
    let version: Uuid =
        sqlx::query_scalar("SELECT version_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(request.scope.company.as_uuid())
            .bind(request.scope.run.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
    if reserved_google_mcp(connection.endpoint.as_str()) {
        let source: Option<String> = sqlx::query_scalar(
            "SELECT source_key FROM workflow_admissions WHERE company_id=$1 AND run_id=$2",
        )
        .bind(request.scope.company.as_uuid())
        .bind(request.scope.run.as_uuid())
        .fetch_optional(&mut **tx)
        .await?;
        if !matches!(
            request.context.origin,
            crate::application::agent::ToolCallOrigin::Workflow
        ) || !source
            .as_deref()
            .is_some_and(super::super::admission_binding::SourceKey::is_manual)
        {
            return Err(missing());
        }
    }
    check_selection_on(tx, connection, VersionId::new(version), &request.contract).await
}
