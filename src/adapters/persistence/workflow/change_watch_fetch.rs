//! Host-side read-only connection/operation preparation and vault-custody-preserving
//! `WatcherDispatchAuthority` for Change-Watchers (`ET-P03-D3`).
//!
//! Never accesses `integration_accounts` / `integration_use_grants` SQL directly — delegates
//! exclusively through `integration_authority::{http_snapshot, mcp_snapshot}` which uses
//! `PostgresVault::grant_metadata_on` (preserving `scripts/integration-boundary.py`).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use secrecy::SecretString;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::*;
use crate::adapters::integrations::owner::client_namespace;
use crate::adapters::persistence::credentials::CredentialContext;
use crate::adapters::persistence::integrations::PostgresVault;
use crate::application::agent::ActionEffect;
use crate::application::integrations::{
    AuthorizedInvocation, BusinessDispatch, CredentialDispatchGate, DispatchAuthority,
    ExecutionContext, OperationArguments, OperationTarget,
};
use crate::application::use_cases::integration_binding::BindingKind;
use crate::application::workflow::change_watch::{ChangeWatchFetchRequest, ChangeWatcherLease};
use crate::application::workflow::http::{HttpConnection, HttpOrigin, HttpRequest};
use crate::application::workflow::mcp::McpOperation;
use crate::application::workflow::publication::ToolSnapshot;
use crate::domain::integrations::{
    self as integration, CancellationId, CorrelationId as IntegrationCorrelationId, DispatchId,
    HostAuthorityReference, OperationId,
    authority::{AuthorizationSnapshot, HostAuthorityFacts},
};
use crate::domain::workflow::change_watch::ResolvedWatchQuery;
use crate::domain::workflow::{ChangeWatchSourceKind, ChangeWatcherId, CompanyId};
use crate::entities::mcp::{CompanyMcpConnection, McpAuth, McpEndpoint, McpToolName};

/// Prepared connection-owned HTTP watcher poll.
pub(crate) struct PreparedWatcherHttp {
    /// The connection whose origin the guarded client was built for; the post-resolution
    /// re-read must name the same one (finding 03 #2).
    pub connection_id: Uuid,
    pub origin: HttpOrigin,
    pub secret: Option<SecretString>,
    pub request: HttpRequest,
}

/// Prepared connection-owned MCP watcher poll.
pub(crate) struct PreparedWatcherMcp {
    pub endpoint: McpEndpoint,
    pub secret: Option<SecretString>,
    pub tool_name: McpToolName,
    pub operation: McpOperation,
    pub arguments: Value,
}

/// Prepared integration-backed HTTP or MCP watcher poll routed through `ExecutionGateway`.
pub(crate) struct PreparedWatcherIntegration {
    pub kind: BindingKind,
    pub invocation: AuthorizedInvocation,
    pub authority: Arc<dyn DispatchAuthority>,
}

/// Prepared read-only watcher fetch plan.
pub(crate) enum PreparedWatcherFetch {
    OwnedHttp(PreparedWatcherHttp),
    OwnedMcp(PreparedWatcherMcp),
    Integration(PreparedWatcherIntegration),
}

async fn require_unit_reach_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    reach: Option<crate::entities::department::DepartmentId>,
    target_unit_id: Option<Uuid>,
) -> AppResult<()> {
    let Some(unit_id) = target_unit_id else {
        return Err(AppError::Forbidden(
            "Connection has no owning unit within watcher reach".into(),
        ));
    };
    let reaches: bool = sqlx::query_scalar(
        "SELECT unit_reaches($1, COALESCE($2, (SELECT id FROM departments WHERE company_id = $1 AND is_root)), $3)",
    )
    .bind(company.as_uuid())
    .bind(reach.map(|u| u.as_uuid()))
    .bind(unit_id)
    .fetch_one(&mut **tx)
    .await?;
    if !reaches {
        return Err(AppError::Forbidden(
            "Connection is outside the watcher's unit reach".into(),
        ));
    }
    Ok(())
}

fn watcher_association(channel_id: Option<Uuid>) -> RelatedAssociation {
    match channel_id {
        Some(desk) => RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None => RelatedAssociation::Company,
    }
}

async fn verify_watcher_lease_active_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    lease: ChangeWatcherLease,
) -> AppResult<()> {
    let active = sqlx::query_scalar::<_, Uuid>(
        "SELECT watcher.id \
         FROM workflow_change_watchers AS watcher \
         JOIN workflow_bindings AS binding \
           ON binding.company_id = watcher.company_id \
          AND binding.id = watcher.workflow_binding_id \
         WHERE watcher.company_id = $1 AND watcher.id = $2 \
           AND watcher.status = 'active' \
           AND watcher.lease_owner_worker_id = $3 \
           AND watcher.lease_generation = $4 \
           AND watcher.lease_expires_at > clock_timestamp() \
           AND binding.active = true \
         FOR SHARE OF watcher, binding",
    )
    .bind(company.as_uuid())
    .bind(lease.watcher_id.as_uuid())
    .bind(lease.owner_worker_id.as_uuid())
    .bind(lease.lease_generation)
    .fetch_optional(&mut **tx)
    .await?;
    if active.is_none() {
        return Err(AppError::Conflict(
            "Watcher lease or binding is no longer active".into(),
        ));
    }
    Ok(())
}

async fn resolve_grant_owner_on(
    tx: &mut Transaction<'_, Postgres>,
    grant_id: integration::UseGrantId,
) -> AppResult<Uuid> {
    let grant = PostgresVault::grant_metadata_on(tx, grant_id).await?;
    if grant.client != client_namespace() {
        return Err(AppError::Forbidden(
            "Integration grant client namespace mismatch".into(),
        ));
    }
    Uuid::parse_str(grant.owner.subject.as_str())
        .map_err(|_| AppError::Forbidden("Integration grant owner is not a valid user UUID".into()))
}

fn validate_schema_if_present(schema: &Value, args: &Value) -> AppResult<()> {
    let validator = jsonschema::validator_for(schema)
        .map_err(|_| AppError::BadRequest("Invalid operation input_schema".into()))?;
    if !validator.is_valid(args) {
        return Err(AppError::BadRequest(
            "Watcher query arguments failed operation input_schema validation".into(),
        ));
    }
    Ok(())
}

async fn load_http_connection_by_slug_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    slug: &str,
) -> AppResult<Option<(HttpConnection, Option<Uuid>)>> {
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, unit_id FROM workflow_http_connections \
         WHERE company_id = $1 AND slug = $2 \
         FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(slug)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((id, unit_id)) = row else {
        return Ok(None);
    };
    let Some(connection) = super::http::connection_on(tx, company, id).await? else {
        return Ok(None);
    };
    Ok(Some((connection, Some(unit_id))))
}

async fn load_mcp_connection_by_slug_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    slug: &str,
) -> AppResult<Option<(CompanyMcpConnection, Option<Uuid>)>> {
    let row: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, unit_id FROM company_mcp_connections \
         WHERE company_id = $1 AND slug = $2 AND deleted_at IS NULL \
         FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(slug)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((id, unit_id)) = row else {
        return Ok(None);
    };
    let Some(connection) = super::mcp::connection_on(tx, company, id).await? else {
        return Ok(None);
    };
    Ok(Some((connection, unit_id)))
}

async fn load_read_only_http_op_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    connection_id: Uuid,
    operation_name: &str,
    resolved_query: &ResolvedWatchQuery,
) -> AppResult<HttpRequest> {
    let op_row: Option<(Value, bool)> = sqlx::query_as(
        "SELECT snapshot, approval_required \
         FROM workflow_http_operations \
         WHERE company_id = $1 AND connection_id = $2 AND name = $3 AND revoked_at IS NULL \
         FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(connection_id)
    .bind(operation_name)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((snapshot_val, approval_required)) = op_row else {
        return Err(AppError::NotFound(
            "Registered read-only HTTP operation not found".into(),
        ));
    };
    if approval_required {
        return Err(AppError::Forbidden(
            "Change-watchers cannot invoke approval-required HTTP operations".into(),
        ));
    }
    let snapshot: ToolSnapshot = serde_json::from_value(snapshot_val)
        .map_err(|_| AppError::Database("Invalid workflow_http_operations.snapshot".into()))?;
    if snapshot.policy.effect != ActionEffect::Read {
        return Err(AppError::Forbidden(
            "Change-watchers may only invoke read-only HTTP operations".into(),
        ));
    }
    validate_schema_if_present(&snapshot.contract.input_schema, &resolved_query.values)?;

    if let Some(spec_op) =
        super::http::load_spec_operation_on(tx, company, connection_id, operation_name).await?
    {
        if !spec_op.read_only || spec_op.requires_approval {
            return Err(AppError::Forbidden(
                "HTTP spec operation must be read-only and require no approval".into(),
            ));
        }
        let compiled = crate::application::integrations::spec_import::compile_operation_request(
            &spec_op,
            &resolved_query.values,
        )?;
        let value = serde_json::to_value(&compiled).map_err(|_| invalid())?;
        return HttpRequest::parse(&value);
    }

    // Raw non-spec HTTP operations are strictly restricted to read-only GET or HEAD. Their
    // `path` carries placeholders percent-encoded (finding 03 #13).
    let parsed = HttpRequest::parse(&resolved_query.raw_request)?;
    let method = parsed.method.as_str();
    if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
        return Err(AppError::Forbidden(
            "Raw non-spec HTTP watcher operations must use GET or HEAD".into(),
        ));
    }
    Ok(parsed)
}

async fn load_read_only_mcp_op_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    connection: &CompanyMcpConnection,
    operation_name: &str,
    resolved_query: &Value,
) -> AppResult<(McpOperation, McpToolName)> {
    if crate::application::integrations::manifests::reserved_google_mcp(
        connection.endpoint.as_str(),
    ) {
        return Err(AppError::Forbidden(
            "Google MCP connections require a manually started workflow".into(),
        ));
    }
    let op_row: Option<(Value, bool)> = sqlx::query_as(
        "SELECT snapshot, approval_required \
         FROM workflow_mcp_operations \
         WHERE company_id = $1 AND connection_id = $2 AND name = $3 AND revoked_at IS NULL \
         FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(connection.id)
    .bind(operation_name)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((snapshot_val, approval_required)) = op_row else {
        return Err(AppError::NotFound(
            "Registered read-only MCP operation not found".into(),
        ));
    };
    if approval_required {
        return Err(AppError::Forbidden(
            "Change-watchers cannot invoke approval-required MCP tools".into(),
        ));
    }
    let snapshot: ToolSnapshot = serde_json::from_value(snapshot_val)
        .map_err(|_| AppError::Database("Invalid workflow_mcp_operations.snapshot".into()))?;
    if snapshot.policy.effect != ActionEffect::Read {
        return Err(AppError::Forbidden(
            "Change-watchers may only invoke read-only MCP tools".into(),
        ));
    }
    let op = McpOperation {
        tool: snapshot,
        approval_required,
    };
    op.validate(
        company,
        connection
            .discovered_tools
            .iter()
            .find(|reviewed| reviewed.name.as_str() == operation_name),
        connection
            .tool_grants
            .iter()
            .any(|grant| grant.as_str() == operation_name),
    )
    .map_err(|_| {
        AppError::Forbidden("MCP tool is not granted or discovered schema drifted".into())
    })?;
    validate_schema_if_present(&op.tool.contract.input_schema, resolved_query)?;
    let tool_name = McpToolName::try_from(operation_name.to_owned())
        .map_err(|_| AppError::BadRequest("Invalid MCP tool name".into()))?;
    Ok((op, tool_name))
}

fn build_watcher_invocation(
    authorization: AuthorizationSnapshot,
    operation_name: &str,
    target: OperationTarget,
    wire_args: Value,
    watcher_id: Uuid,
) -> AppResult<AuthorizedInvocation> {
    let arguments = OperationArguments::new(wire_args).map_err(|_| {
        AppError::BadRequest("Watcher arguments rejected by integration policy".into())
    })?;
    let digest_bytes = serde_json::to_vec(arguments.value()).map_err(|_| invalid())?;
    let request_digest: [u8; 32] = Sha256::digest(&digest_bytes).into();
    let operation = OperationId::parse(operation_name.to_owned())
        .map_err(|_| AppError::BadRequest("Invalid integration operation name".into()))?;
    let correlation =
        IntegrationCorrelationId::parse(Uuid::new_v4().to_string()).map_err(|_| invalid())?;
    let host_authority =
        HostAuthorityReference::parse(format!("watcher:{watcher_id}")).map_err(|_| invalid())?;
    let cancellation = CancellationId::parse(Uuid::new_v4().to_string()).map_err(|_| invalid())?;
    Ok(AuthorizedInvocation {
        calendar: None,
        sheets: None,
        authorization,
        operation,
        target,
        arguments,
        request_digest,
        correlation,
        dispatch: DispatchId::new(Uuid::new_v4()),
        deadline: Utc::now() + chrono::Duration::seconds(30),
        cancellation,
        host_authority,
    })
}

/// Fetch mode distinguishing leased background polling from lease-free dry-run inspection (`ET-P04-D2`).
#[derive(Clone)]
pub(crate) enum WatcherFetchMode {
    Leased(ChangeWatchFetchRequest),
    DryRun {
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        resolved_query: ResolvedWatchQuery,
    },
}

#[derive(Clone)]
struct ResolvedWatcherTarget {
    company_id: CompanyId,
    watcher_id: ChangeWatcherId,
    channel_id: Option<Uuid>,
    workflow_binding_id: Option<Uuid>,
    source_kind: ChangeWatchSourceKind,
    connection_slug: String,
    operation_name: String,
    resolved_query: ResolvedWatchQuery,
    lease: Option<ChangeWatcherLease>,
}

async fn load_dry_run_watcher_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    watcher_id: ChangeWatcherId,
    resolved_query: ResolvedWatchQuery,
) -> AppResult<ResolvedWatcherTarget> {
    let row: Option<(Option<Uuid>, Uuid, String, String, String)> = sqlx::query_as(
        "SELECT watcher.channel_id, watcher.workflow_binding_id, watcher.source_kind, \
                watcher.connection_slug, watcher.operation_name \
         FROM workflow_change_watchers AS watcher \
         JOIN workflow_bindings AS binding \
           ON binding.company_id = watcher.company_id \
          AND binding.id = watcher.workflow_binding_id \
         WHERE watcher.company_id = $1 AND watcher.id = $2 \
         FOR SHARE OF watcher, binding",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    let Some((channel_id, workflow_binding_id, source_kind_raw, connection_slug, operation_name)) =
        row
    else {
        return Err(AppError::NotFound("Change-watcher not found".into()));
    };
    let source_kind: ChangeWatchSourceKind = source_kind_raw
        .parse()
        .map_err(|_| AppError::Database("Invalid watcher source_kind".into()))?;
    Ok(ResolvedWatcherTarget {
        company_id,
        watcher_id,
        channel_id,
        workflow_binding_id: Some(workflow_binding_id),
        source_kind,
        connection_slug,
        operation_name,
        resolved_query,
        lease: None,
    })
}

struct WatcherDispatchAuthority {
    persistence: PostgresPersistence,
    target: ResolvedWatcherTarget,
    kind: BindingKind,
    grant_owner: Uuid,
    expected: AuthorizedInvocation,
}

#[async_trait]
impl DispatchAuthority for WatcherDispatchAuthority {
    async fn check(
        &self,
        invocation: &AuthorizedInvocation,
        gate: &dyn CredentialDispatchGate,
    ) -> integration::IntegrationResult<()> {
        if serde_json::to_value(invocation).map_err(|_| integration::IntegrationError::Invalid)?
            != serde_json::to_value(&self.expected)
                .map_err(|_| integration::IntegrationError::Invalid)?
            || invocation.deadline <= Utc::now()
        {
            return Err(integration::IntegrationError::Denied);
        }

        let mut tx = super::http::begin_http(&self.persistence)
            .await
            .map_err(|_| integration::IntegrationError::Storage)?;
        super::super::company::sandbox::require_business_destination_on(
            &mut tx,
            self.target.company_id.as_uuid(),
        )
        .await
        .map_err(super::integration_authority::host_error)?;
        if let Some(lease) = self.target.lease {
            verify_watcher_lease_active_on(&mut tx, self.target.company_id, lease)
                .await
                .map_err(|_| integration::IntegrationError::Denied)?;
        } else {
            // Lease-free dry run: re-verify the stored watcher row still matches the authorized
            // binding, channel, source kind, connection, and operation (permitting paused watchers).
            let current = load_dry_run_watcher_on(
                &mut tx,
                self.target.company_id,
                self.target.watcher_id,
                self.target.resolved_query.clone(),
            )
            .await
            .map_err(|_| integration::IntegrationError::Denied)?;
            if current.workflow_binding_id != self.target.workflow_binding_id
                || current.channel_id != self.target.channel_id
                || current.source_kind != self.target.source_kind
                || current.connection_slug != self.target.connection_slug
                || current.operation_name != self.target.operation_name
            {
                return Err(integration::IntegrationError::Denied);
            }
        }

        let assoc = watcher_association(self.target.channel_id);
        let reach = super::resources::association_reach_on(&mut tx, self.target.company_id, assoc)
            .await
            .map_err(|_| integration::IntegrationError::Denied)?;

        let current_snapshot = match self.kind {
            BindingKind::Http => {
                let (conn, dept) = load_http_connection_by_slug_on(
                    &mut tx,
                    self.target.company_id,
                    self.target.connection_slug.as_str(),
                )
                .await
                .map_err(|_| integration::IntegrationError::Storage)?
                .ok_or(integration::IntegrationError::Denied)?;
                if !conn.enabled {
                    return Err(integration::IntegrationError::Denied);
                }
                require_unit_reach_on(&mut tx, self.target.company_id, reach, dept)
                    .await
                    .map_err(|_| integration::IntegrationError::Denied)?;
                let _ = load_read_only_http_op_on(
                    &mut tx,
                    self.target.company_id,
                    conn.id,
                    self.target.operation_name.as_str(),
                    &self.target.resolved_query,
                )
                .await
                .map_err(|_| integration::IntegrationError::Denied)?;
                super::integration_authority::http_snapshot(&mut tx, &conn)
                    .await
                    .map_err(|_| integration::IntegrationError::Denied)?
                    .ok_or(integration::IntegrationError::Denied)?
            }
            BindingKind::Mcp => {
                let (conn, dept) = load_mcp_connection_by_slug_on(
                    &mut tx,
                    self.target.company_id,
                    self.target.connection_slug.as_str(),
                )
                .await
                .map_err(|_| integration::IntegrationError::Storage)?
                .ok_or(integration::IntegrationError::Denied)?;
                if !conn.enabled {
                    return Err(integration::IntegrationError::Denied);
                }
                require_unit_reach_on(&mut tx, self.target.company_id, reach, dept)
                    .await
                    .map_err(|_| integration::IntegrationError::Denied)?;
                let _ = load_read_only_mcp_op_on(
                    &mut tx,
                    self.target.company_id,
                    &conn,
                    self.target.operation_name.as_str(),
                    &self.target.resolved_query.values,
                )
                .await
                .map_err(|_| integration::IntegrationError::Denied)?;
                super::integration_authority::mcp_snapshot(&mut tx, &conn)
                    .await
                    .map_err(|_| integration::IntegrationError::Denied)?
                    .ok_or(integration::IntegrationError::Denied)?
            }
        };

        if current_snapshot != invocation.authorization {
            return Err(integration::IntegrationError::Denied);
        }

        // Verify the integration grant owner is still an active person member in this company.
        let owner_member: Option<Uuid> = sqlx::query_scalar(
            "SELECT member.root_user_id \
             FROM department_members AS member \
             JOIN principals AS principal \
               ON principal.company_id = member.company_id \
              AND principal.user_id = member.root_user_id \
             WHERE member.company_id = $1 \
               AND member.root_user_id = $2 \
               AND principal.kind = 'person' \
             FOR SHARE OF member, principal",
        )
        .bind(self.target.company_id.as_uuid())
        .bind(self.grant_owner)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| integration::IntegrationError::Storage)?;
        if owner_member.is_none() {
            return Err(integration::IntegrationError::Denied);
        }

        gate.check(
            invocation,
            HostAuthorityFacts {
                owner_is_member: true,
                connection_enabled: true,
                action_authorized: true,
                server_created_provenance: true,
                kind: self.kind.purpose(),
                connection_revision: invocation.authorization.connection_revision,
                catalog_revision: invocation.authorization.catalog_revision,
            },
        )
        .await?;

        tx.rollback()
            .await
            .map_err(|_| integration::IntegrationError::Storage)?;
        Ok(())
    }
}

impl PostgresPersistence {
    /// Prepare a read-only watcher fetch for either a leased background poll or a lease-free
    /// dry-run preview (`ET-P03-D3`, `ET-P04-D2`).
    pub(crate) async fn prepare_watcher_fetch_mode(
        &self,
        mode: &WatcherFetchMode,
    ) -> AppResult<PreparedWatcherFetch> {
        let mut tx = super::http::begin_http(self).await?;
        let target = match mode {
            WatcherFetchMode::Leased(request) => {
                verify_watcher_lease_active_on(&mut tx, request.company_id, request.lease).await?;
                ResolvedWatcherTarget {
                    company_id: request.company_id,
                    watcher_id: request.watcher_id,
                    channel_id: request.channel_id,
                    workflow_binding_id: None,
                    source_kind: request.source_kind,
                    connection_slug: request.connection_slug.as_str().to_owned(),
                    operation_name: request.operation_name.as_str().to_owned(),
                    resolved_query: request.resolved_query.clone(),
                    lease: Some(request.lease),
                }
            }
            WatcherFetchMode::DryRun {
                company_id,
                watcher_id,
                resolved_query,
            } => {
                load_dry_run_watcher_on(&mut tx, *company_id, *watcher_id, resolved_query.clone())
                    .await?
            }
        };

        super::super::company::sandbox::require_business_destination_on(
            &mut tx,
            target.company_id.as_uuid(),
        )
        .await?;
        let assoc = watcher_association(target.channel_id);
        let reach =
            super::resources::association_reach_on(&mut tx, target.company_id, assoc).await?;

        match target.source_kind {
            ChangeWatchSourceKind::HttpOperation => {
                let prepared = self.prepare_http_on(&mut tx, &target, reach, false).await?;
                tx.rollback().await?;
                Ok(prepared)
            }
            ChangeWatchSourceKind::McpTool => {
                let prepared = self.prepare_mcp_on(&mut tx, &target, reach, false).await?;
                tx.rollback().await?;
                Ok(prepared)
            }
            ChangeWatchSourceKind::ConnectedAppEvent => {
                // ConnectedAppEvent resolves ONLY integration-backed HTTP or MCP connections!
                if let Some((conn, dept)) = load_http_connection_by_slug_on(
                    &mut tx,
                    target.company_id,
                    target.connection_slug.as_str(),
                )
                .await?
                {
                    let prepared = self
                        .finish_http_on(&mut tx, &target, reach, conn, dept, true)
                        .await?;
                    tx.rollback().await?;
                    return Ok(prepared);
                }
                if let Some((conn, dept)) = load_mcp_connection_by_slug_on(
                    &mut tx,
                    target.company_id,
                    target.connection_slug.as_str(),
                )
                .await?
                {
                    let prepared = self
                        .finish_mcp_on(&mut tx, &target, reach, conn, dept, true)
                        .await?;
                    tx.rollback().await?;
                    return Ok(prepared);
                }
                tx.rollback().await?;
                Err(AppError::NotFound(
                    "Connected-app integration connection not found".into(),
                ))
            }
        }
    }

    async fn prepare_http_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        target: &ResolvedWatcherTarget,
        reach: Option<crate::entities::department::DepartmentId>,
        require_integration: bool,
    ) -> AppResult<PreparedWatcherFetch> {
        let Some((conn, dept)) =
            load_http_connection_by_slug_on(tx, target.company_id, target.connection_slug.as_str())
                .await?
        else {
            return Err(AppError::NotFound("HTTP connection not found".into()));
        };
        self.finish_http_on(tx, target, reach, conn, dept, require_integration)
            .await
    }

    async fn finish_http_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        target: &ResolvedWatcherTarget,
        reach: Option<crate::entities::department::DepartmentId>,
        conn: HttpConnection,
        dept: Option<Uuid>,
        require_integration: bool,
    ) -> AppResult<PreparedWatcherFetch> {
        if !conn.enabled {
            return Err(AppError::Forbidden("HTTP connection is disabled".into()));
        }
        require_unit_reach_on(tx, target.company_id, reach, dept).await?;
        let http_request = load_read_only_http_op_on(
            tx,
            target.company_id,
            conn.id,
            target.operation_name.as_str(),
            &target.resolved_query,
        )
        .await?;

        if let Some(auth_snap) = super::integration_authority::http_snapshot(tx, &conn).await? {
            let mut wire = serde_json::Map::new();
            wire.insert(
                "method".into(),
                Value::String(http_request.method.as_str().to_owned()),
            );
            wire.insert(
                "path".into(),
                Value::String(http_request.path.as_str().to_owned()),
            );
            if !http_request.headers.is_empty() {
                wire.insert(
                    "headers".into(),
                    serde_json::to_value(&http_request.headers).map_err(|_| invalid())?,
                );
            }
            if let Some(body) = &http_request.body {
                wire.insert("body".into(), body.clone());
            }
            let wire_args = Value::Object(wire);
            let grant_owner = resolve_grant_owner_on(tx, auth_snap.grant).await?;
            let invocation = build_watcher_invocation(
                auth_snap,
                target.operation_name.as_str(),
                OperationTarget::Http,
                wire_args,
                target.watcher_id.as_uuid(),
            )?;
            let authority = Arc::new(WatcherDispatchAuthority {
                persistence: self.clone(),
                target: target.clone(),
                kind: BindingKind::Http,
                grant_owner,
                expected: invocation.clone(),
            });
            return Ok(PreparedWatcherFetch::Integration(
                PreparedWatcherIntegration {
                    kind: BindingKind::Http,
                    invocation,
                    authority,
                },
            ));
        }

        if require_integration {
            return Err(AppError::Forbidden(
                "connected_app_event requires an integration-backed connection".into(),
            ));
        }

        let envelope: Option<String> = sqlx::query_scalar(
            "SELECT envelope FROM workflow_http_credentials \
             WHERE company_id = $1 AND connection_id = $2",
        )
        .bind(target.company_id.as_uuid())
        .bind(conn.id)
        .fetch_optional(&mut **tx)
        .await?;
        let secret = envelope
            .map(|env| {
                self.credential_cipher()?.open_envelope(
                    &CredentialContext::workflow_http_credential(
                        target.company_id.as_uuid(),
                        conn.id,
                    ),
                    &env,
                )
            })
            .transpose()?;
        if conn.uses_owned_bearer() != secret.is_some() {
            return Err(AppError::Forbidden(
                "HTTP connection bearer credential is missing".into(),
            ));
        }

        Ok(PreparedWatcherFetch::OwnedHttp(PreparedWatcherHttp {
            connection_id: conn.id,
            origin: conn.origin,
            secret,
            request: http_request,
        }))
    }

    async fn prepare_mcp_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        target: &ResolvedWatcherTarget,
        reach: Option<crate::entities::department::DepartmentId>,
        require_integration: bool,
    ) -> AppResult<PreparedWatcherFetch> {
        let Some((conn, dept)) =
            load_mcp_connection_by_slug_on(tx, target.company_id, target.connection_slug.as_str())
                .await?
        else {
            return Err(AppError::NotFound("MCP connection not found".into()));
        };
        self.finish_mcp_on(tx, target, reach, conn, dept, require_integration)
            .await
    }

    async fn finish_mcp_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        target: &ResolvedWatcherTarget,
        reach: Option<crate::entities::department::DepartmentId>,
        conn: CompanyMcpConnection,
        dept: Option<Uuid>,
        require_integration: bool,
    ) -> AppResult<PreparedWatcherFetch> {
        if !conn.enabled {
            return Err(AppError::Forbidden("MCP connection is disabled".into()));
        }
        require_unit_reach_on(tx, target.company_id, reach, dept).await?;
        let (operation, tool_name) = load_read_only_mcp_op_on(
            tx,
            target.company_id,
            &conn,
            target.operation_name.as_str(),
            &target.resolved_query.values,
        )
        .await?;

        if let Some(auth_snap) = super::integration_authority::mcp_snapshot(tx, &conn).await? {
            let op_target = OperationTarget::Mcp {
                tool: tool_name,
                input_schema: operation.tool.contract.input_schema.clone(),
                output_schema: Some(operation.tool.contract.output_schema.clone()),
            };
            let grant_owner = resolve_grant_owner_on(tx, auth_snap.grant).await?;
            let invocation = build_watcher_invocation(
                auth_snap,
                target.operation_name.as_str(),
                op_target,
                target.resolved_query.values.clone(),
                target.watcher_id.as_uuid(),
            )?;
            let authority = Arc::new(WatcherDispatchAuthority {
                persistence: self.clone(),
                target: target.clone(),
                kind: BindingKind::Mcp,
                grant_owner,
                expected: invocation.clone(),
            });
            return Ok(PreparedWatcherFetch::Integration(
                PreparedWatcherIntegration {
                    kind: BindingKind::Mcp,
                    invocation,
                    authority,
                },
            ));
        }

        if require_integration {
            return Err(AppError::Forbidden(
                "connected_app_event requires an integration-backed connection".into(),
            ));
        }

        let secret = match conn.auth {
            McpAuth::None => None,
            McpAuth::Bearer => {
                let env: Option<String> = sqlx::query_scalar(
                    "SELECT envelope FROM company_mcp_credentials \
                     WHERE company_id = $1 AND connection_id = $2",
                )
                .bind(target.company_id.as_uuid())
                .bind(conn.id)
                .fetch_optional(&mut **tx)
                .await?;
                let Some(env) = env else {
                    return Err(AppError::Forbidden(
                        "MCP bearer credential is missing".into(),
                    ));
                };
                Some(self.credential_cipher()?.open_envelope(
                    &CredentialContext::company_mcp_credential(
                        target.company_id.as_uuid(),
                        conn.id,
                    ),
                    &env,
                )?)
            }
            McpAuth::Integration(_) => {
                return Err(AppError::Forbidden(
                    "MCP integration grant is no longer active".into(),
                ));
            }
        };

        Ok(PreparedWatcherFetch::OwnedMcp(PreparedWatcherMcp {
            endpoint: conn.endpoint,
            secret,
            tool_name,
            operation,
            arguments: target.resolved_query.values.clone(),
        }))
    }
}

/// Helper to build an `ExecutionContext` for integration-backed watcher execution.
pub(crate) fn watcher_execution_context(
    authority: Arc<dyn DispatchAuthority>,
    dispatch: Arc<dyn BusinessDispatch>,
    cancellation: CancellationToken,
) -> ExecutionContext {
    ExecutionContext {
        authority,
        dispatch,
        cancellation,
        // Finding 03 #6: a watcher's reply feeds only the bounded diff engine, so it may be as
        // large as an owned-connection watcher's (1 MiB).
        response_bound: crate::application::integrations::ResponseBound::Extended,
    }
}
