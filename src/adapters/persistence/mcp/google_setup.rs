use super::*;
use crate::{
    application::{
        integrations::manifests::GoogleMcpTool,
        use_cases::integration_binding::{GoogleSetupPhase, ReviewedGoogleTool},
        workflow::mcp::McpOperation,
    },
    domain::integrations::AppId,
};
use chrono::{DateTime, Utc};

#[derive(sqlx::FromRow)]
struct SetupRow {
    google_app_id: String,
    google_setup_phase: String,
    google_proposal_id: Option<Uuid>,
}

pub(crate) struct GoogleSetup {
    pub app: AppId,
    pub phase: GoogleSetupPhase,
    pub proposal: Option<Uuid>,
}

pub(crate) async fn on(
    db: &mut PgConnection,
    company: Uuid,
    connection: Uuid,
) -> AppResult<Option<GoogleSetup>> {
    sqlx::query_as::<_, SetupRow>(
        "SELECT google_app_id,google_setup_phase,google_proposal_id
         FROM company_mcp_connections
         WHERE company_id=$1 AND id=$2 AND deleted_at IS NULL AND google_app_id IS NOT NULL",
    )
    .bind(company)
    .bind(connection)
    .fetch_optional(db)
    .await?
    .map(|row| {
        Ok(GoogleSetup {
            app: AppId::parse(row.google_app_id)?,
            phase: GoogleSetupPhase::parse(&row.google_setup_phase)?,
            proposal: row.google_proposal_id,
        })
    })
    .transpose()
}

/// The next setup request retires an expired discovery, including its reviewed
/// projection. An active install supersedes the expiring discovery proposal.
pub(crate) async fn reset_expired_on(
    db: &mut PgConnection,
    company: Uuid,
    connection: Uuid,
) -> AppResult<bool> {
    let expired: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM company_mcp_connections AS connection
         WHERE company_id=$1 AND id=$2 AND google_setup_phase IN ('discovering','discovered','reviewed')
           AND google_proposal_id IS NOT NULL
           AND NOT EXISTS(SELECT 1 FROM integration_binding_proposals AS proposal
               WHERE proposal.id=connection.google_proposal_id AND proposal.expires_at>clock_timestamp()))",
    ).bind(company).bind(connection).fetch_one(&mut *db).await?;
    if expired {
        reset_on(db, company, connection).await?;
    }
    Ok(expired)
}

pub(crate) async fn discovery_deadline_on(
    db: &mut PgConnection,
    company: Uuid,
    connection: Uuid,
    proposal: Option<Uuid>,
) -> AppResult<DateTime<Utc>> {
    sqlx::query_scalar(
        "SELECT expires_at FROM integration_binding_proposals
         WHERE id=$1 AND company_id=$2 AND connection_id=$3 AND google_consent='discover'
           AND consumed AND google_screening_digest=$4 AND expires_at>clock_timestamp()",
    )
    .bind(proposal)
    .bind(company)
    .bind(connection)
    .bind(crate::application::integrations::screening::disclosure_digest())
    .fetch_optional(db)
    .await?
    .ok_or_else(conflict)
}

pub(crate) async fn reset_on(
    db: &mut PgConnection,
    company: Uuid,
    connection: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE company_mcp_connections SET google_setup_phase='pending',google_proposal_id=NULL,google_discovery_started=false,
             enabled=false,auth_type='none',discovery_json='[]'::jsonb,integration_account_id=NULL,
             integration_grant_id=NULL,integration_authorization=NULL,integration_grant_revision=NULL,
             revision=revision+1,credential_revision=credential_revision+1
         WHERE company_id=$1 AND id=$2 AND google_app_id IS NOT NULL",
    )
    .bind(company)
    .bind(connection)
    .execute(&mut *db)
    .await?;
    sqlx::query("DELETE FROM company_mcp_sheet_grants WHERE company_id=$1 AND connection_id=$2")
        .bind(company)
        .bind(connection)
        .execute(&mut *db)
        .await?;
    replace_grants(db, company, connection, &[]).await
}

pub(crate) async fn sheet_grants_on(
    db: &mut PgConnection,
    company: Uuid,
    connection: Uuid,
) -> AppResult<Vec<crate::application::integrations::sheets::GoogleSheetGrant>> {
    use crate::application::integrations::sheets::GoogleSheetGrant;
    use crate::domain::integrations::SpreadsheetId;
    use crate::entities::mcp::McpToolName;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT spreadsheet_id, tool_name FROM company_mcp_sheet_grants
         WHERE company_id=$1 AND connection_id=$2
         ORDER BY spreadsheet_id, tool_name",
    )
    .bind(company)
    .bind(connection)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(id, tool)| {
            Ok(GoogleSheetGrant {
                spreadsheet_id: SpreadsheetId::parse(id)?,
                tool: McpToolName::try_from(tool).map_err(|_| conflict())?,
            })
        })
        .collect()
}

pub(crate) async fn replace_sheet_grants_on(
    db: &mut PgConnection,
    company: Uuid,
    connection: Uuid,
    grants: &[crate::application::integrations::sheets::GoogleSheetGrant],
) -> AppResult<()> {
    sqlx::query("DELETE FROM company_mcp_sheet_grants WHERE company_id=$1 AND connection_id=$2")
        .bind(company)
        .bind(connection)
        .execute(&mut *db)
        .await?;
    for grant in grants {
        sqlx::query(
            "INSERT INTO company_mcp_sheet_grants (company_id, connection_id, spreadsheet_id, tool_name)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(company)
        .bind(connection)
        .bind(grant.spreadsheet_id.as_str())
        .bind(grant.tool.as_str())
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

pub(crate) async fn review_summary_on(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
    app: &AppId,
) -> AppResult<Vec<ReviewedGoogleTool>> {
    use crate::application::agent::{ActionEffect, ActionRecovery};
    let versions: Vec<(Uuid, serde_json::Value, bool)> = sqlx::query_as(
        "SELECT version,snapshot,approval_required FROM workflow_mcp_operations
         WHERE company_id=$1 AND connection_id=$2 AND revoked_at IS NULL ORDER BY name",
    )
    .bind(connection.company_id)
    .bind(connection.id)
    .fetch_all(db)
    .await?;
    if versions.len() != connection.tool_grants.len() {
        return Err(conflict());
    }
    connection
        .tool_grants
        .iter()
        .zip(versions)
        .map(|(name, (version, snapshot, approval_required))| {
            let policy = GoogleMcpTool::for_app(app, name.as_str())?;
            let tool: crate::application::workflow::publication::ToolSnapshot =
                serde_json::from_value(snapshot).map_err(|_| conflict())?;
            let discovered = connection
                .discovered_tools
                .iter()
                .find(|entry| entry.name == *name);
            let effect = if policy.read_only() {
                ActionEffect::Read
            } else {
                ActionEffect::Write
            };
            if tool.contract.name.as_str() != name.as_str()
                || tool.policy.effect != effect
                || tool.policy.recovery != ActionRecovery::Reconcile
                || !policy.permits_approval(approval_required)
                || discovered.is_none_or(|entry| entry.output_schema.is_none())
            {
                return Err(conflict());
            }
            let policy_revision = tool.policy.policy_revision;
            McpOperation {
                tool,
                approval_required,
            }
            .validate(
                crate::domain::workflow::CompanyId::new(connection.company_id),
                discovered,
                true,
            )?;
            Ok(ReviewedGoogleTool {
                name: name.clone(),
                version,
                policy_revision,
                approval_required,
            })
        })
        .collect()
}
