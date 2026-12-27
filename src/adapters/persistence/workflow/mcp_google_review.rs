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
    let is_sheets = crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app);
    let post_active_edit = is_sheets
        && (setup.phase == GoogleSetupPhase::Active
            || (setup.phase == GoogleSetupPhase::Reviewed && setup.proposal.is_none()));
    if post_active_edit {
        // Post-active Sheets policy edit: atomically invalidate active consent, revoke the
        // superseded use grant, keep discovery_json, and transition to reviewed (proposal NULL)
        // so the owner must confirm the new revision & digest before re-enabling.
    } else if !matches!(
        setup.phase,
        GoogleSetupPhase::Discovered | GoogleSetupPhase::Reviewed
    ) || connection.enabled
    {
        return Err(conflict());
    }
    let deadline = if post_active_edit {
        None
    } else {
        Some(
            google_setup::discovery_deadline_on(
                &mut tx,
                company.as_uuid(),
                connection.id,
                setup.proposal,
            )
            .await?,
        )
    };
    let prepared = prepare(company, &connection, &setup.app, review.tools)?;
    let names = prepared
        .iter()
        .map(|(item, _)| item.name.clone())
        .collect::<Vec<_>>();
    let sheet_grants = prepare_sheet_grants(is_sheets, &names, review.sheet_grants)?;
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
    if is_sheets {
        google_setup::replace_sheet_grants_on(
            &mut tx,
            company.as_uuid(),
            connection.id,
            &sheet_grants,
        )
        .await?;
    }
    let saved = if post_active_edit {
        crate::adapters::persistence::integrations::PostgresVault::revoke_binding_grant_on(
            &mut tx,
            company.as_uuid(),
            connection.id,
        )
        .await?;
        sqlx::query(
            "UPDATE company_mcp_connections
             SET google_setup_phase='reviewed', google_proposal_id=NULL, enabled=false,
                 auth_type='none', integration_account_id=NULL, integration_grant_id=NULL,
                 integration_authorization=NULL, integration_grant_revision=NULL,
                 revision=revision+1, credential_revision=credential_revision+1
             WHERE company_id=$1 AND id=$2 AND revision=$3",
        )
        .bind(company.as_uuid())
        .bind(connection.id)
        .bind(connection.revision)
        .execute(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "UPDATE company_mcp_connections SET google_setup_phase='reviewed',revision=revision+1
             WHERE company_id=$1 AND id=$2 AND revision=$3 AND $4>clock_timestamp()",
        )
        .bind(company.as_uuid())
        .bind(connection.id)
        .bind(connection.revision)
        .bind(deadline.expect("discovery deadline required"))
        .execute(&mut *tx)
        .await?
    };
    if saved.rows_affected() != 1 {
        return Err(conflict());
    }
    tx.commit().await?;
    Ok(())
}

fn prepare_sheet_grants(
    is_sheets: bool,
    allowed_tools: &[McpToolName],
    mut grants: Vec<crate::application::integrations::sheets::GoogleSheetGrant>,
) -> AppResult<Vec<crate::application::integrations::sheets::GoogleSheetGrant>> {
    use crate::application::integrations::sheets::{
        MAX_SHEETS_FILES_PER_CONNECTION, MAX_SHEETS_GRANTS_PER_CONNECTION,
    };
    if !is_sheets {
        if !grants.is_empty() {
            return Err(invalid());
        }
        return Ok(Vec::new());
    }
    if grants.is_empty() || grants.len() > MAX_SHEETS_GRANTS_PER_CONNECTION {
        return Err(invalid());
    }
    grants.sort();
    if grants.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid());
    }
    let distinct_files: std::collections::BTreeSet<&str> = grants
        .iter()
        .map(|grant| grant.spreadsheet_id.as_str())
        .collect();
    if distinct_files.len() > MAX_SHEETS_FILES_PER_CONNECTION {
        return Err(invalid());
    }
    for grant in &grants {
        if !allowed_tools.iter().any(|name| name == &grant.tool) {
            return Err(invalid());
        }
    }
    Ok(grants)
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

/// A reserved origin can be selected locally when its inert stub and owning provenance agree.
/// The order excludes production rows and never synthesizes live Google evidence.
async fn inert_reserved_stub_on(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
) -> AppResult<bool> {
    if !reserved_google_mcp(connection.endpoint.as_str())
        || !matches!(connection.auth, McpAuth::None)
    {
        return Ok(false);
    }
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM company_mcp_connections AS connection
         JOIN sandbox_connection_stubs AS stub ON (stub.company_id,stub.mcp_id,stub.unit_id)=(connection.company_id,connection.id,connection.unit_id)
         JOIN sandbox_companies AS setup ON (setup.company_id,setup.source_company_id)=(stub.company_id,stub.source_company_id)
         WHERE connection.company_id=$1 AND connection.id=$2 AND connection.enabled AND connection.deleted_at IS NULL
           AND connection.sandbox_integration_stub AND connection.auth_type='none'
           AND connection.endpoint_url=$3 AND setup.status IN ('creating','ready') AND setup.expires_at>clock_timestamp())",
    ).bind(connection.company_id).bind(connection.id).bind(connection.endpoint.as_str()).fetch_one(db).await.map_err(Into::into)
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
    if inert_reserved_stub_on(db, connection).await? {
        policy_for_capture_on(db, connection, tool, locks).await?;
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
    if reserved_google_mcp(connection.endpoint.as_str())
        && !inert_reserved_stub_on(tx, connection).await?
    {
        if !matches!(
            request.context.origin,
            crate::application::agent::ToolCallOrigin::Workflow
        ) {
            return Err(missing());
        }
        let is_sheets = connection.endpoint.as_str()
            == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT;
        if !is_sheets {
            let source: Option<String> = sqlx::query_scalar(
                "SELECT source_key FROM workflow_admissions WHERE company_id=$1 AND run_id=$2",
            )
            .bind(request.scope.company.as_uuid())
            .bind(request.scope.run.as_uuid())
            .fetch_optional(&mut **tx)
            .await?;
            if !source
                .as_deref()
                .is_some_and(super::super::admission_binding::SourceKey::is_manual)
            {
                return Err(missing());
            }
        }
    }
    check_selection_on(tx, connection, VersionId::new(version), &request.contract).await
}
