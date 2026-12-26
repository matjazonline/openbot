//! Runtime provenance, per-file/tool grant enforcement, and live desk reach checks
//! for Google Sheets MCP workflow steps (`contract: google-sheets-v1`).
use super::*;
use crate::{
    adapters::persistence::{integrations::PostgresVault, mcp::google_setup},
    application::{
        agent::ToolCallOrigin,
        integrations::{
            manifests::{GoogleMcpTool, SHEETS_MCP_ENDPOINT},
            sheets::{
                GoogleSheetGrant, SheetsInvocationEvidence, sheets_policy_digest,
                sheets_workflow_selection_digest,
            },
        },
        workflow::{actions::ActionRequest, publication::PublishedBundle},
    },
    domain::{
        integrations::{AppPolicyDigest, SpreadsheetId},
        workflow::{CompanyId, RunId},
    },
    entities::mcp::{CompanyMcpConnection, McpAuth, McpToolName},
};
use sqlx::{PgConnection, Postgres, Transaction};
use std::collections::BTreeSet;
use uuid::Uuid;

pub(crate) const GOOGLE_SHEETS_CONTRACT: &str = crate::domain::workflow::GOOGLE_SHEETS_CONTRACT;

/// Shared verification for a `sheets_mcp` connection at publication, binding, readiness,
/// and admission (including pinned children and scheduled starts):
/// - verifies active `sheets_mcp` connection and consumed `activate` proposal matching revision,
///   account, authorization, screening, unit, and recomputed `google_policy_digest`;
/// - verifies live `company_mcp_sheet_grants` (`FOR SHARE` when `CaptureLockMode::ForShare`)
///   matches `google_reviewed_sheets`;
/// - verifies EVERY declared `spreadsheet_id` has at least one active grant on this connection;
/// - verifies EVERY required `(spreadsheet_id, tool)` pair exists in active grants & reviewed sheets;
/// - verifies custody-owned `PostgresVault::account_has_verified_sheets_on` for all declared IDs.
pub(crate) async fn check_slot_grants_on(
    db: &mut PgConnection,
    company: CompanyId,
    connection: &CompanyMcpConnection,
    declared_ids: &BTreeSet<SpreadsheetId>,
    required_pairs: &BTreeSet<GoogleSheetGrant>,
    locks: super::CaptureLockMode,
) -> AppResult<AppPolicyDigest> {
    if connection.endpoint.as_str() != SHEETS_MCP_ENDPOINT {
        return Err(missing());
    }
    let setup = google_setup::on(&mut *db, connection.company_id, connection.id)
        .await?
        .ok_or_else(missing)?;
    if setup.app.as_str() != "sheets_mcp"
        || setup.phase
            != crate::application::use_cases::integration_binding::GoogleSetupPhase::Active
        || !connection.enabled
        || connection.company_id != company.as_uuid()
    {
        return Err(missing());
    }
    let McpAuth::Integration(reference) = &connection.auth else {
        return Err(missing());
    };
    type ProposalRow = (
        sqlx::types::Json<
            Vec<crate::application::use_cases::integration_binding::ReviewedGoogleTool>,
        >,
        sqlx::types::Json<Vec<GoogleSheetGrant>>,
        Option<String>,
        String,
        i64,
    );
    let proposal_row: Option<ProposalRow> = sqlx::query_as(
        "SELECT google_reviewed_tools, google_reviewed_sheets, google_policy_digest, app_policy, connection_revision
         FROM integration_binding_proposals
         WHERE id=$1 AND company_id=$2 AND connection_id=$3
           AND google_consent='activate' AND consumed AND connection_revision+1=$4
           AND confirmed_account_id=$5 AND google_authorization=$6
           AND google_screening_digest=$7 AND google_unit_id=$8",
    )
    .bind(setup.proposal)
    .bind(connection.company_id)
    .bind(connection.id)
    .bind(connection.revision)
    .bind(reference.account.as_uuid())
    .bind(reference.authorization.get())
    .bind(crate::application::integrations::screening::disclosure_digest())
    .bind(connection.unit_id)
    .fetch_optional(&mut *db)
    .await?;
    let Some((
        sqlx::types::Json(reviewed_tools),
        sqlx::types::Json(reviewed_sheets),
        Some(stored_digest),
        app_policy,
        proposal_rev,
    )) = proposal_row
    else {
        return Err(missing());
    };
    let live_query = match locks {
        super::CaptureLockMode::ForShare => {
            "SELECT spreadsheet_id, tool_name FROM company_mcp_sheet_grants
             WHERE company_id=$1 AND connection_id=$2
             ORDER BY spreadsheet_id, tool_name FOR SHARE"
        }
        super::CaptureLockMode::ReadOnly => {
            "SELECT spreadsheet_id, tool_name FROM company_mcp_sheet_grants
             WHERE company_id=$1 AND connection_id=$2
             ORDER BY spreadsheet_id, tool_name"
        }
    };
    let rows: Vec<(String, String)> = sqlx::query_as(live_query)
        .bind(connection.company_id)
        .bind(connection.id)
        .fetch_all(&mut *db)
        .await?;
    let live_sheets: Vec<GoogleSheetGrant> = rows
        .into_iter()
        .map(|(id, tool)| {
            Ok(GoogleSheetGrant {
                spreadsheet_id: SpreadsheetId::parse(id)?,
                tool: McpToolName::try_from(tool).map_err(|_| missing())?,
            })
        })
        .collect::<AppResult<_>>()?;
    if live_sheets != reviewed_sheets {
        return Err(missing());
    }
    let unit_id = connection.unit_id.ok_or_else(missing)?;
    let recomputed = sheets_policy_digest(
        connection.company_id,
        connection.id,
        setup.app.as_str(),
        &app_policy,
        connection.endpoint.as_str(),
        unit_id,
        proposal_rev,
        &reviewed_tools,
        &reviewed_sheets,
    )?;
    let policy_digest = AppPolicyDigest::parse(stored_digest)?;
    if recomputed != policy_digest {
        return Err(missing());
    }
    if declared_ids.is_empty() {
        return Err(missing());
    }
    for declared in declared_ids {
        if !live_sheets.iter().any(|g| &g.spreadsheet_id == declared) {
            return Err(missing());
        }
    }
    for required in required_pairs {
        if !live_sheets.contains(required) {
            return Err(missing());
        }
    }
    let all_ids: Vec<SpreadsheetId> = declared_ids.iter().cloned().collect();
    if !PostgresVault::account_has_verified_sheets_on(
        &mut *db,
        reference.account,
        reference.authorization,
        &all_ids,
    )
    .await?
    {
        return Err(missing());
    }
    Ok(policy_digest)
}

/// Resolves and `FOR SHARE`-locks the run's live desk department (`channels.department_id`,
/// falling back to the company's root department when `workflow_runs.channel_id IS NULL`)
/// and verifies `public.unit_reaches(company, live_unit, connection_unit)`.
pub(crate) async fn check_live_desk_reach_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
    connection_unit_id: Option<Uuid>,
) -> AppResult<()> {
    let Some(resource_unit) = connection_unit_id else {
        return Err(missing());
    };
    let channel_id: Option<Uuid> =
        sqlx::query_scalar("SELECT channel_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_optional(&mut **tx)
            .await?
            .flatten();
    let live_desk_unit: Uuid = match channel_id {
        Some(channel_id) => sqlx::query_scalar(
            "SELECT department_id FROM channels WHERE company_id=$1 AND id=$2 FOR SHARE",
        )
        .bind(company.as_uuid())
        .bind(channel_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(missing)?,
        None => sqlx::query_scalar(
            "SELECT id FROM departments WHERE company_id=$1 AND is_root FOR SHARE",
        )
        .bind(company.as_uuid())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(missing)?,
    };
    let reaches: bool = sqlx::query_scalar("SELECT public.unit_reaches($1, $2, $3)")
        .bind(company.as_uuid())
        .bind(live_desk_unit)
        .bind(resource_unit)
        .fetch_one(&mut **tx)
        .await?;
    if !reaches {
        return Err(missing());
    }
    Ok(())
}

/// Proves that a workflow `mcp.call` targeting a Google Sheets MCP connection has:
/// 1. `ToolCallOrigin::Workflow` and an explicit `contract: google-sheets-v1` resource slot;
/// 2. Valid `spreadsheetId` and Sheets tool arguments;
/// 3. A frozen `workflow_version_mcp_selections` entry matching this connection and tool;
/// 4. An active `(spreadsheet_id, tool)` grant in `company_mcp_sheet_grants` (`FOR SHARE`)
///    matching the immutable `integration_binding_proposals` (`google_reviewed_sheets` and
///    recomputed `google_policy_digest`);
/// 5. Live desk department reach (`channels.department_id` -> `public.unit_reaches`);
/// 6. Custody-verified owner access in `integration_account_sheets`.
pub(super) async fn prove_on(
    tx: &mut Transaction<'_, Postgres>,
    bundle: &PublishedBundle,
    connection: &CompanyMcpConnection,
    request: &ActionRequest,
) -> AppResult<Option<Box<SheetsInvocationEvidence>>> {
    if connection.endpoint.as_str() != SHEETS_MCP_ENDPOINT {
        return Ok(None);
    }
    if !matches!(request.context.origin, ToolCallOrigin::Workflow) {
        return Err(missing());
    }
    let Some(slot) = request.contract.contract.connection.as_ref() else {
        return Err(missing());
    };
    let resource = bundle
        .compiled()
        .graph()
        .definition()
        .resources
        .iter()
        .find(|res| res.slot == *slot && res.kind.as_str() == "mcp")
        .ok_or_else(missing)?;
    if resource.contract.as_ref().map(|c| c.as_str()) != Some(GOOGLE_SHEETS_CONTRACT) {
        return Err(missing());
    }
    let setup = google_setup::on(tx, connection.company_id, connection.id)
        .await?
        .ok_or_else(missing)?;
    if setup.app.as_str() != "sheets_mcp"
        || setup.phase
            != crate::application::use_cases::integration_binding::GoogleSetupPhase::Active
        || !connection.enabled
    {
        return Err(missing());
    }
    let tool_name = request.contract.contract.name.as_str();
    let policy = GoogleMcpTool::for_app(&setup.app, tool_name)?;
    policy.validate_arguments(&request.arguments)?;
    let spreadsheet_id = request
        .arguments
        .get("spreadsheetId")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(missing)?;
    let spreadsheet_id = SpreadsheetId::parse(spreadsheet_id)?;
    let version_id: Uuid =
        sqlx::query_scalar("SELECT version_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(request.scope.company.as_uuid())
            .bind(request.scope.run.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
    if bundle.compiled().graph().definition().version_id.as_uuid() != version_id {
        return Err(missing());
    }
    let step_id_raw: String = sqlx::query_scalar(
        "SELECT step_id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3",
    )
    .bind(request.scope.company.as_uuid())
    .bind(request.scope.run.as_uuid())
    .bind(request.scope.execution.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let compiled_target = bundle
        .compiled()
        .sheet_targets()
        .iter()
        .find(|target| target.step.as_str() == step_id_raw)
        .ok_or_else(missing)?;
    let wire_range = request
        .arguments
        .get("range")
        .and_then(serde_json::Value::as_str);
    if compiled_target.slot != *slot
        || compiled_target.tool.as_str() != tool_name
        || compiled_target.spreadsheet_id != spreadsheet_id
        || compiled_target.range.as_deref() != wire_range
    {
        return Err(missing());
    }
    let frozen: Option<(Option<Uuid>, sqlx::types::Json<crate::application::workflow::lifecycle::GoogleMcpSelectionEvidence>)> = sqlx::query_as(
        "SELECT connection_id, google_evidence FROM workflow_version_mcp_selections
         WHERE company_id=$1 AND version_id=$2 AND slot_name=$3 AND tool_name=$4 AND google_evidence IS NOT NULL",
    )
    .bind(connection.company_id)
    .bind(version_id)
    .bind(slot.as_str())
    .bind(tool_name)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((Some(selected_conn), sqlx::types::Json(evidence))) = frozen else {
        return Err(missing());
    };
    if selected_conn != connection.id {
        return Err(missing());
    }
    let declared_ids = BTreeSet::from([spreadsheet_id.clone()]);
    let required_pairs = BTreeSet::from([GoogleSheetGrant {
        spreadsheet_id: spreadsheet_id.clone(),
        tool: McpToolName::try_from(tool_name.to_owned()).map_err(|_| missing())?,
    }]);
    let policy_digest = check_slot_grants_on(
        tx,
        request.scope.company,
        connection,
        &declared_ids,
        &required_pairs,
        super::CaptureLockMode::ForShare,
    )
    .await?;
    check_live_desk_reach_on(
        tx,
        request.scope.company,
        request.scope.run,
        connection.unit_id,
    )
    .await?;
    let workflow_selection_digest = sheets_workflow_selection_digest(
        connection.company_id,
        version_id,
        slot.as_str(),
        connection.id,
        tool_name,
        &spreadsheet_id,
        evidence.operation_version,
        &policy_digest,
    )?;
    Ok(Some(Box::new(SheetsInvocationEvidence {
        spreadsheet_id,
        spreadsheet_name: Some(compiled_target.spreadsheet_name.as_str().to_owned()),
        tool: tool_name.to_owned(),
        policy_digest,
        workflow_selection_digest,
    })))
}
