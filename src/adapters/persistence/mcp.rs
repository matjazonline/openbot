//! All catalog mutations serialize on the company row, then the agent row. This single lock order
//! makes selection/grant bounds and revision comparisons atomic even for competing writers.
use super::{PostgresPersistence, credentials::envelope::CredentialContext};
use crate::application::integrations::manifests::reserved_google_mcp;
use crate::{
    app_error::{AppError, AppResult},
    entities::mcp::*,
    use_cases::mcp::*,
};
use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

/// Company classification is independent of the existence of a usable credential.
pub(super) async fn require_mcp_destination_on(
    db: &mut PgConnection,
    company: Uuid,
) -> AppResult<()> {
    if super::company::sandbox::company_is_production_on(db, company).await? {
        return Ok(());
    }
    crate::adapters::mcp::policy::EndpointPolicy::deny_all().validate_scope()
}

#[derive(sqlx::FromRow)]
struct ConnectionRow {
    access_level: i16,
    company_id: Uuid,
    id: Uuid,
    unit_id: Option<Uuid>,
    slug: String,
    endpoint_url: String,
    enabled: bool,
    auth_type: String,
    integration: Option<serde_json::Value>,
    revision: i64,
    credential_revision: i64,
    discovery_json: serde_json::Value,
    secret_set: bool,
    tool_grants: Vec<String>,
}
const CONNECTION_SELECT: &str = "SELECT connection.company_id, connection.id, connection.unit_id, connection.access_level::smallint AS access_level, connection.slug,
    connection.endpoint_url, connection.enabled, connection.auth_type,
    CASE WHEN connection.integration_grant_id IS NOT NULL THEN jsonb_build_object('account',connection.integration_account_id,'grant',connection.integration_grant_id,'authorization',connection.integration_authorization,'grant_revision',connection.integration_grant_revision) END AS integration, connection.revision,
    connection.credential_revision, connection.discovery_json,
    CASE WHEN company_is_production(connection.company_id) THEN EXISTS(SELECT 1 FROM company_mcp_credentials AS credential WHERE credential.company_id = connection.company_id AND credential.connection_id = connection.id) ELSE false END AS secret_set,
    ARRAY(SELECT grant_row.tool_name FROM company_mcp_tool_grants AS grant_row WHERE grant_row.company_id = connection.company_id AND grant_row.connection_id = connection.id AND grant_row.revoked_at IS NULL ORDER BY grant_row.tool_name) AS tool_grants
    FROM company_mcp_connections AS connection";
impl TryFrom<ConnectionRow> for CompanyMcpConnection {
    type Error = AppError;
    fn try_from(row: ConnectionRow) -> AppResult<Self> {
        row.into_connection(None)
    }
}
impl ConnectionRow {
    fn into_connection(self, catalog: Option<ReadCatalog>) -> AppResult<CompanyMcpConnection> {
        let row = self;
        let auth = match row.auth_type.as_str() {
            "none" => McpAuth::None,
            "bearer" => McpAuth::Bearer,
            "integration" => McpAuth::Integration(
                serde_json::from_value(
                    row.integration
                        .ok_or_else(|| invalid("Missing integration reference"))?,
                )
                .map_err(|_| invalid("Invalid integration reference"))?,
            ),
            _ => return Err(invalid("Stored MCP auth is invalid")),
        };
        let mut write = McpConnectionWrite {
            slug: row.slug.into(),
            endpoint: row.endpoint_url.try_into().map_err(AppError::BadRequest)?,
            enabled: row.enabled,
            auth: if matches!(auth, McpAuth::Integration(_)) {
                McpAuth::None
            } else {
                auth.clone()
            },
            discovered_tools: Vec::new(),
            tool_grants: Vec::new(),
        };
        // Validate ordinary settings strictly before the optional catalog is considered.
        write.validate()?;
        let catalog = match catalog {
            Some(catalog) => Ok(catalog),
            None => read_catalog(row.discovery_json, row.tool_grants),
        };
        match catalog {
            Ok(catalog) => {
                write.discovered_tools = catalog.tools;
                write.tool_grants = catalog.grants;
            }
            Err(error) => tracing::warn!(connection_id = %row.id, error,
                "Stored MCP discovery was quarantined"),
        }
        Ok(CompanyMcpConnection {
            access_level: crate::entities::access_level::AccessLevel::try_from(row.access_level)
                .map_err(|_| invalid("Invalid connection access level"))?,
            company_id: row.company_id,
            id: row.id,
            unit_id: row.unit_id,
            slug: write.slug,
            endpoint: write.endpoint,
            enabled: write.enabled,
            auth,
            secret_set: row.secret_set,
            revision: row.revision,
            credential_revision: row.credential_revision,
            discovered_tools: write.discovered_tools,
            tool_grants: write.tool_grants,
        })
    }
}
struct ReadCatalog {
    tools: Vec<McpDiscoveredTool>,
    grants: Vec<McpToolName>,
}

fn read_catalog(
    value: serde_json::Value,
    grants: Vec<String>,
) -> Result<ReadCatalog, &'static str> {
    let tools: Vec<McpDiscoveredTool> =
        serde_json::from_value(value).map_err(|_| "Malformed stored MCP discovery")?;
    let grants = grants
        .into_iter()
        .map(McpToolName::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Malformed stored MCP grants")?;
    validate_catalog(&tools, &grants).map_err(|_| "Invalid stored MCP discovery catalog")?;
    Ok(ReadCatalog { tools, grants })
}

fn invalid(message: &str) -> AppError {
    AppError::BadRequest(message.into())
}
fn not_found() -> AppError {
    AppError::NotFound("MCP connection not found".into())
}
/// The person locks of company authority, then management of the connection's unit (Plan07).
pub(super) async fn authorize_connection_on(
    db: &mut PgConnection,
    company: crate::domain::workflow::CompanyId,
    actor: crate::application::workflow::WorkflowActor,
    id: Uuid,
) -> AppResult<(
    crate::entities::access_level::LevelActor,
    CompanyMcpConnection,
)> {
    let level = super::unit_resources::authorize_resource_on(
        db,
        actor,
        company,
        crate::application::ports::unit_resources::UnitResourceKind::McpConnection,
        id,
    )
    .await?;
    let connection = connection_on(db, company.as_uuid(), id)
        .await?
        .ok_or_else(not_found)?;
    Ok((level, connection))
}
fn conflict() -> AppError {
    AppError::Conflict("MCP configuration changed or is unavailable; reload before saving".into())
}
pub(super) async fn lock_company(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
) -> AppResult<()> {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM companies WHERE id = $1 FOR UPDATE")
        .bind(company_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(conflict)?;
    Ok(())
}
async fn get_connection(
    db: &mut PgConnection,
    company: Uuid,
    id: Uuid,
) -> AppResult<CompanyMcpConnection> {
    connection_on(db, company, id).await?.ok_or_else(conflict)
}

/// Caller holds the company lock when using these facts as transaction authority.
pub(super) async fn connection_on(
    db: &mut PgConnection,
    company: Uuid,
    id: Uuid,
) -> AppResult<Option<CompanyMcpConnection>> {
    sqlx::query_as::<_, ConnectionRow>(&format!("{CONNECTION_SELECT} WHERE connection.company_id = $1 AND connection.id = $2 AND connection.deleted_at IS NULL"))
        .bind(company).bind(id).fetch_optional(db).await?.map(TryInto::try_into).transpose()
}

/// Strict catalog projection for a coherent, read-only setup capture.
pub(super) async fn setup_connection_on(
    db: &mut PgConnection,
    company: Uuid,
    id: Uuid,
    lock: bool,
) -> AppResult<Option<CompanyMcpConnection>> {
    let scope = if lock { " FOR SHARE OF connection" } else { "" };
    let row = sqlx::query_as::<_, ConnectionRow>(&format!(
        "{CONNECTION_SELECT} WHERE connection.company_id=$1 AND connection.id=$2 AND connection.deleted_at IS NULL{scope}"
    ))
    .bind(company)
    .bind(id)
    .fetch_optional(db)
    .await?;
    row.map(decode_publication_catalog).transpose()
}

fn decode_publication_catalog(row: ConnectionRow) -> AppResult<CompanyMcpConnection> {
    let catalog =
        read_catalog(row.discovery_json.clone(), row.tool_grants.clone()).map_err(invalid)?;
    row.into_connection(Some(catalog))
}

/// Publication cannot quarantine invalid stored discovery into an apparently empty catalogue.
/// Keep the ordinary settings-page projection separate; capture locks and validates the source.
pub(super) async fn publication_connection_on(
    db: &mut PgConnection,
    company: Uuid,
    id: Uuid,
) -> AppResult<Option<CompanyMcpConnection>> {
    publication_connection_with_locks_on(
        db,
        company,
        id,
        super::workflow::row_locks::RowLocks::Wait,
    )
    .await
}

pub(super) async fn publication_connection_with_locks_on(
    db: &mut PgConnection,
    company: Uuid,
    id: Uuid,
    locks: super::workflow::row_locks::RowLocks,
) -> AppResult<Option<CompanyMcpConnection>> {
    let row = sqlx::query_as::<_, ConnectionRow>(&locks.sql(&format!(
        "{CONNECTION_SELECT} WHERE connection.company_id=$1 AND connection.id=$2 \
         AND connection.deleted_at IS NULL FOR SHARE OF connection"
    )))
    .bind(company)
    .bind(id)
    .fetch_optional(db)
    .await?;
    row.map(decode_publication_catalog).transpose()
}

pub(super) async fn replace_grants(
    db: &mut PgConnection,
    company: Uuid,
    id: Uuid,
    grants: &[McpToolName],
) -> AppResult<()> {
    // Only removed permissions retire approvals. Retained keys keep historical binding FKs;
    // regranting a key never restores a reviewed operation or an old agent grant.
    let names: Vec<&str> = grants.iter().map(McpToolName::as_str).collect();
    sqlx::query("UPDATE company_mcp_tool_grants SET revoked_at=clock_timestamp() WHERE company_id = $1 AND connection_id = $2 AND revoked_at IS NULL AND NOT (tool_name = ANY($3::text[]))")
        .bind(company).bind(id).bind(&names).execute(&mut *db).await?;
    sqlx::query("INSERT INTO company_mcp_tool_grants (company_id, connection_id, tool_name) SELECT $1, $2, unnest($3::text[]) ON CONFLICT (company_id, connection_id, tool_name) DO UPDATE SET revoked_at=NULL WHERE company_mcp_tool_grants.revoked_at IS NOT NULL")
        .bind(company).bind(id).bind(&names).execute(&mut *db).await?;
    Ok(())
}
#[async_trait]
impl McpPersistence for PostgresPersistence {
    async fn require_mcp_destination(&self, company: Uuid) -> AppResult<()> {
        require_mcp_destination_on(&mut *self.pool().acquire().await?, company).await
    }

    async fn set_mcp_level(
        &self,
        command: crate::application::workflow::connection_level::ConnectionLevelCommand,
    ) -> AppResult<CompanyMcpConnection> {
        use crate::entities::access_level::may_assign_connection_level;
        let mut tx = super::workflow::http::begin_http(self).await?;
        let (actor, old) =
            authorize_connection_on(&mut tx, command.company, command.actor, command.connection)
                .await?;
        if old.revision != command.expected_revision {
            return Err(conflict());
        }
        // The unit's manager sets it within their own level; above it is a 403 (Plan06 F10).
        may_assign_connection_level(actor, old.access_level, command.access_level)
            .map_err(|e| AppError::Forbidden(e.to_string()))?;
        if crate::application::integrations::manifests::reserved_google_mcp(old.endpoint.as_str()) {
            if old.access_level == command.access_level {
                tx.commit().await?;
                return Ok(old);
            }
            google_setup::reset_on(&mut tx, old.company_id, old.id).await?;
            sqlx::query("UPDATE company_mcp_connections SET access_level=$3::smallint WHERE company_id=$1 AND id=$2")
                .bind(old.company_id).bind(old.id).bind(command.access_level.as_i16()).execute(&mut *tx).await?;
        } else {
            sqlx::query("UPDATE company_mcp_connections SET access_level=$3::smallint,revision=revision+1 WHERE company_id=$1 AND id=$2 AND deleted_at IS NULL")
            .bind(command.company.as_uuid()).bind(command.connection).bind(command.access_level.as_i16()).execute(&mut *tx).await?;
        }
        let result = get_connection(&mut tx, command.company.as_uuid(), command.connection).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn list_mcp_connections(
        &self,
        company_id: Uuid,
        units: &[Uuid],
    ) -> AppResult<Vec<CompanyMcpConnection>> {
        let rows = sqlx::query_as::<_, ConnectionRow>(&format!("{CONNECTION_SELECT} WHERE connection.company_id = $1 AND connection.deleted_at IS NULL AND connection.unit_id = ANY($2) ORDER BY connection.slug LIMIT 65"))
            .bind(company_id).bind(units).fetch_all(&self.pool).await?;
        if rows.len() > MAX_MCP_CONNECTIONS {
            return Err(invalid("Stored MCP catalog exceeds 64 definitions"));
        }
        rows.into_iter().map(TryInto::try_into).collect()
    }
    async fn create_mcp_connection(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        write: McpConnectionWrite,
    ) -> AppResult<CompanyMcpConnection> {
        write.validate()?;
        if reserved_google_mcp(write.endpoint.as_str()) {
            return Err(google_setup_required());
        }
        if matches!(write.auth, McpAuth::Integration(_)) {
            return Err(invalid("Confirm an integration binding through its owner"));
        }
        let mut tx = self.pool.begin().await?;
        lock_company(&mut tx, company_id).await?;
        let result = insert_connection_on(&mut tx, company_id, unit_id, None, write).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn create_google_mcp_connection(
        &self,
        user: Uuid,
        company_id: Uuid,
        unit_id: Uuid,
        app: crate::domain::integrations::AppId,
        write: McpConnectionWrite,
    ) -> AppResult<CompanyMcpConnection> {
        use crate::application::ports::administration::ManagementTarget;
        use crate::application::workflow::WorkflowActor;
        use crate::domain::workflow::CompanyId;
        use crate::entities::department::DepartmentId;

        write.validate()?;
        if write.enabled
            || write.auth != McpAuth::None
            || !write.discovered_tools.is_empty()
            || !write.tool_grants.is_empty()
        {
            return Err(invalid("Google MCP connections start with setup pending"));
        }
        let company = CompanyId::new(company_id);
        let unit = DepartmentId::new(unit_id);
        let mut tx = self.pool.begin().await?;
        super::integration_bindings::users_on(&mut tx, vec![user]).await?;
        lock_company(&mut tx, company_id).await?;
        super::workflow::authority::authorize_person_with_locks(
            &mut tx,
            company,
            WorkflowActor::authenticated(user)?,
            super::workflow::row_locks::RowLocks::Wait,
        )
        .await?;
        super::administration::management_role_on(
            &mut tx,
            user,
            company,
            ManagementTarget::Unit(unit),
        )
        .await?
        .ok_or_else(not_found)?;
        super::department::require_active_unit_on(&mut tx, company, unit).await?;
        let result = insert_connection_on(&mut tx, company_id, unit_id, Some(app), write).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn update_mcp_connection(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        id: Uuid,
        expected_revision: i64,
        write: McpConnectionWrite,
    ) -> AppResult<CompanyMcpConnection> {
        let mut tx = self.pool.begin().await?;
        lock_company(&mut tx, company_id).await?;
        let result = Box::pin(update_on(
            &mut tx,
            company_id,
            unit_id,
            id,
            expected_revision,
            write,
        ))
        .await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn move_mcp_connection(
        &self,
        actor: Uuid,
        company_id: Uuid,
        id: Uuid,
        target: Uuid,
    ) -> AppResult<crate::application::ports::unit_resources::MovedResource> {
        let mut tx = self.pool.begin().await?;
        let moved = super::unit_resources::move_resource_on(
            &mut tx,
            crate::application::workflow::WorkflowActor::authenticated(actor)?,
            crate::domain::workflow::CompanyId::new(company_id),
            crate::application::ports::unit_resources::UnitResourceKind::McpConnection,
            id,
            crate::entities::department::DepartmentId::new(target),
        )
        .await?;
        tx.commit().await?;
        Ok(moved)
    }
    async fn delete_mcp_connection(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        id: Uuid,
        expected_revision: i64,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        lock_company(&mut tx, company_id).await?;
        let mut expected_revision = expected_revision;
        if let Some(current) = connection_on(&mut tx, company_id, id).await?
            && current.revision == expected_revision
            && current.unit_id == Some(unit_id)
            && reserved_google_mcp(current.endpoint.as_str())
        {
            google_setup::reset_on(&mut tx, company_id, id).await?;
            expected_revision += 1;
        }
        // A deleted connection releases its unit, so it never pins a department (Plan07).
        let changed = sqlx::query("UPDATE company_mcp_connections SET deleted_at = CURRENT_TIMESTAMP, enabled = false, unit_id = NULL, revision = revision + 1, credential_revision = credential_revision + 1 WHERE company_id = $1 AND id = $2 AND revision = $3 AND unit_id = $4 AND deleted_at IS NULL")
            .bind(company_id).bind(id).bind(expected_revision).bind(unit_id).execute(&mut *tx).await?.rows_affected();
        if changed != 1 {
            return Err(conflict());
        }
        sqlx::query(
            "DELETE FROM company_mcp_credentials WHERE company_id = $1 AND connection_id = $2",
        )
        .bind(company_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        // The soft-deleted row stays for audit; its workflow approvals do not.
        sqlx::query(
            "UPDATE workflow_mcp_operations SET revoked_at=coalesce(revoked_at,clock_timestamp()) WHERE company_id = $1 AND connection_id = $2",
        )
        .bind(company_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[async_trait]
impl McpCredentialPersistence for PostgresPersistence {
    async fn replace_mcp_token(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        id: Uuid,
        expected_revision: i64,
        token: Option<SecretString>,
    ) -> AppResult<i64> {
        if token.as_ref().is_some_and(|token| {
            token.expose_secret().is_empty()
                || token.expose_secret().len() > MAX_MCP_SECRET_BYTES
                || token.expose_secret().chars().any(char::is_control)
        }) {
            return Err(invalid(
                "MCP bearer token must contain 1–16384 bytes without control characters",
            ));
        }
        let mut tx = self.pool.begin().await?;
        lock_company(&mut tx, company_id).await?;
        super::company::sandbox::require_production_on(&mut tx, company_id).await?;
        let connection = get_connection(&mut tx, company_id, id).await?;
        if connection.unit_id != Some(unit_id) {
            return Err(not_found());
        }
        if reserved_google_mcp(connection.endpoint.as_str()) {
            return Err(google_setup_required());
        }
        if connection.revision != expected_revision {
            return Err(conflict());
        }
        if token.is_some() && connection.auth != McpAuth::Bearer {
            return Err(invalid(
                "Select bearer authentication before setting a token",
            ));
        }
        match token {
            Some(token) => {
                let envelope = self.credential_cipher()?.seal_envelope(
                    &CredentialContext::company_mcp_credential(company_id, id),
                    &token,
                )?;
                sqlx::query("INSERT INTO company_mcp_credentials (company_id, connection_id, envelope) VALUES ($1, $2, $3) ON CONFLICT (company_id, connection_id) DO UPDATE SET envelope = EXCLUDED.envelope")
                    .bind(company_id).bind(id).bind(envelope).execute(&mut *tx).await?;
            }
            None => {
                sqlx::query("DELETE FROM company_mcp_credentials WHERE company_id = $1 AND connection_id = $2").bind(company_id).bind(id).execute(&mut *tx).await?;
            }
        }
        let revision = sqlx::query_scalar("UPDATE company_mcp_connections SET revision = revision + 1, credential_revision = credential_revision + 1 WHERE company_id = $1 AND id = $2 RETURNING revision")
            .bind(company_id).bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(revision)
    }
    async fn mcp_token(
        &self,
        company_id: Uuid,
        id: Uuid,
        expected_revision: i64,
    ) -> AppResult<Option<SecretString>> {
        let mut tx = self.pool.begin().await?;
        super::company::sandbox::require_live_credentials_on(&mut tx, company_id).await?;
        lock_company(&mut tx, company_id).await?;
        let connection = get_connection(&mut tx, company_id, id).await?;
        if connection.revision != expected_revision {
            return Err(conflict());
        }
        if matches!(connection.auth, McpAuth::Integration(_)) {
            return Err(AppError::ServiceUnavailable(
                "Integration discovery requires its owner configuration context".into(),
            ));
        }
        let envelope: Option<String> = sqlx::query_scalar("SELECT envelope FROM company_mcp_credentials WHERE company_id = $1 AND connection_id = $2")
            .bind(company_id).bind(id).fetch_optional(&mut *tx).await?;
        let token = envelope
            .map(|envelope| {
                self.credential_cipher()?.open_envelope(
                    &CredentialContext::company_mcp_credential(company_id, id),
                    &envelope,
                )
            })
            .transpose()?;
        tx.commit().await?;
        Ok(token)
    }
}

fn google_setup_required() -> AppError {
    AppError::Forbidden("Use the first-party Google MCP setup in Integrations".into())
}

async fn insert_connection_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    unit: Uuid,
    app: Option<crate::domain::integrations::AppId>,
    write: McpConnectionWrite,
) -> AppResult<CompanyMcpConnection> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM company_mcp_connections WHERE company_id=$1 AND deleted_at IS NULL",
    )
    .bind(company)
    .fetch_one(&mut **tx)
    .await?;
    if count >= MAX_MCP_CONNECTIONS as i64 {
        return Err(invalid(
            "A company may configure at most 64 MCP connections",
        ));
    }
    let id = Uuid::new_v4();
    let discovery =
        serde_json::to_value(&write.discovered_tools).map_err(|_| invalid("Invalid discovery"))?;
    let inserted = sqlx::query(
        "INSERT INTO company_mcp_connections (company_id,id,unit_id,slug,endpoint_url,enabled,auth_type,discovery_json,google_app_id,google_setup_phase) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,CASE WHEN $9::text IS NOT NULL THEN 'pending' END) \
         ON CONFLICT DO NOTHING",
    ).bind(company).bind(id).bind(unit).bind(write.slug.as_str()).bind(write.endpoint.as_str())
        .bind(write.enabled).bind(write.auth.as_str()).bind(discovery)
        .bind(app.as_ref().map(|app| app.as_str())).execute(&mut **tx).await?;
    if inserted.rows_affected() != 1 {
        return Err(conflict());
    }
    replace_grants(tx, company, id, &write.tool_grants).await?;
    get_connection(tx, company, id).await
}

async fn update_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    unit_id: Uuid,
    id: Uuid,
    expected_revision: i64,
    write: McpConnectionWrite,
) -> AppResult<CompanyMcpConnection> {
    write.validate()?;
    let old = get_connection(tx, company_id, id).await?;
    // The company lock excludes a concurrent move, so the unit authorized is still the owner.
    if old.unit_id != Some(unit_id) {
        return Err(not_found());
    }
    if reserved_google_mcp(old.endpoint.as_str()) || reserved_google_mcp(write.endpoint.as_str()) {
        return Err(google_setup_required());
    }
    if matches!(write.auth, McpAuth::Integration(_)) && write.auth != old.auth {
        return Err(invalid("Confirm an integration binding through its owner"));
    }
    if old.revision != expected_revision {
        return Err(conflict());
    }
    if old.endpoint != write.endpoint {
        return Err(crate::use_cases::mcp::endpoint_fixed());
    }
    let rebind = old.auth != write.auth;
    if rebind {
        sqlx::query(
            "DELETE FROM company_mcp_credentials WHERE company_id = $1 AND connection_id = $2",
        )
        .bind(company_id)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query("UPDATE company_mcp_connections SET slug = $3, endpoint_url = $4, enabled = $5, auth_type = $6, integration_account_id=CASE WHEN $6='integration' THEN integration_account_id ELSE NULL END,integration_grant_id=CASE WHEN $6='integration' THEN integration_grant_id ELSE NULL END,integration_authorization=CASE WHEN $6='integration' THEN integration_authorization ELSE NULL END,integration_grant_revision=CASE WHEN $6='integration' THEN integration_grant_revision ELSE NULL END, discovery_json = $7, revision = revision + 1, credential_revision = credential_revision + $8 WHERE company_id = $1 AND id = $2")
            .bind(company_id).bind(id).bind(write.slug.as_str()).bind(write.endpoint.as_str()).bind(write.enabled).bind(write.auth.as_str())
            .bind(serde_json::to_value(&write.discovered_tools).map_err(|_| invalid("Invalid discovery"))?).bind(i64::from(rebind)).execute(&mut **tx).await?;
    replace_grants(tx, company_id, id, &write.tool_grants).await?;
    let result = get_connection(tx, company_id, id).await?;
    Ok(result)
}

pub(crate) mod discovery;
pub(crate) mod google_setup;
