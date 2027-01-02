//! Workflow use of company MCP connections. The company MCP catalog (`persistence::mcp`)
//! owns connections, credentials, reviewed discovery and grants; this module owns trusted
//! workflow approvals (`workflow_mcp_operations`) and every current-authority read of them.
//! Lock order: company (authorize_company) → run/attempt where applicable → connection
//! FOR SHARE/UPDATE → operation. Catalog writers lock the company first and never a run.
use super::http::{begin_http, live_run_with_locks_on};
use super::invalid;
use super::*;
use crate::adapters::persistence::credentials::envelope::CredentialContext;
use crate::application::workflow::{
    actions::*,
    binding::{ResourceReadiness, ResourceStatus},
    lease::WorkflowFence,
    mcp::*,
};
use crate::entities::mcp::{CompanyMcpConnection, McpAuth};
use crate::{
    adapters::persistence::mcp::google_setup,
    application::{
        agent::{ActionEffect, ActionRecovery},
        integrations::manifests::{GoogleMcpTool, reserved_google_mcp},
    },
};
use serde_json::Value;
use std::collections::BTreeSet;
#[path = "mcp_publication.rs"]
mod publication_owner;
pub(super) use publication_owner::capture_on as capture_publication_on;
pub use publication_owner::{McpPublicationDirectory, McpPublicationSelection};
#[path = "mcp_google_review.rs"]
mod google_review;
pub(super) use google_review::{check_run_selection_on, check_selection_on};
#[path = "mcp_review_permits.rs"]
pub(in crate::adapters::persistence) mod review_permits;

pub(super) async fn verify_review_pins_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    pins: &[crate::application::workflow::meta_review::ConnectionPin; 2],
) -> AppResult<()> {
    let ids = [pins[0].resource, pins[1].resource];
    let live: Vec<(Uuid, i64, i64)> = sqlx::query_as(
        "SELECT id,revision,credential_revision FROM company_mcp_connections
         WHERE company_id=$1 AND id=ANY($2) AND enabled AND auth_type='bearer' AND deleted_at IS NULL
         ORDER BY id FOR SHARE",
    ).bind(company.as_uuid()).bind(&ids[..]).fetch_all(&mut **tx).await?;
    if !pins
        .iter()
        .all(|pin| live.contains(&(pin.resource, pin.revision, pin.credential_revision)))
    {
        return Err(AppError::Conflict(
            "A scheduled review connection or credential changed".into(),
        ));
    }
    Ok(())
}
#[path = "mcp_reviews.rs"]
mod reviews;
#[path = "mcp_runtime.rs"]
mod runtime;
pub(super) use runtime::step_request;

/// A current (not deleted) company MCP connection, row-locked FOR SHARE so catalog writers
/// cannot change it before this transaction ends.
pub(super) async fn connection_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    id: Uuid,
) -> AppResult<Option<CompanyMcpConnection>> {
    connection_for_capture_on(tx, company, id, CaptureLockMode::ForShare).await
}

pub(super) async fn connection_for_capture_on(
    db: &mut PgConnection,
    company: CompanyId,
    id: Uuid,
    locks: CaptureLockMode,
) -> AppResult<Option<CompanyMcpConnection>> {
    if locks == CaptureLockMode::ForShare {
        let locked: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM company_mcp_connections WHERE company_id=$1 AND id=$2 AND deleted_at IS NULL FOR SHARE",
        )
        .bind(company.as_uuid())
        .bind(id)
        .fetch_optional(&mut *db)
        .await?;
        if locked.is_none() {
            return Ok(None);
        }
    }
    crate::adapters::persistence::mcp::connection_on(db, company.as_uuid(), id).await
}

pub(super) async fn status_on(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
) -> AppResult<ResourceStatus> {
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM workflow_mcp_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 ORDER BY name LIMIT 257")
        .bind(connection.company_id).bind(connection.id).fetch_all(&mut *db).await?;
    if names.len() > MAX_MCP_OPERATIONS {
        return Err(invalid());
    }
    let is_sheets = connection.endpoint.as_str()
        == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT;
    let mut supported_contracts = names
        .into_iter()
        .map(|name| TypeName::parse(name).map_err(|_| invalid()))
        .collect::<AppResult<BTreeSet<_>>>()?;
    let has_sheet_grants = if is_sheets {
        supported_contracts.insert(
            TypeName::parse(super::sheets_runtime::GOOGLE_SHEETS_CONTRACT)
                .map_err(|_| invalid())?,
        );
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM company_mcp_sheet_grants WHERE company_id=$1 AND connection_id=$2",
        )
        .bind(connection.company_id)
        .bind(connection.id)
        .fetch_one(&mut *db)
        .await?;
        if count == 0 {
            supported_contracts.clear();
        }
        count > 0
    } else {
        true
    };
    Ok(ResourceStatus {
        id: RuntimeResourceId::new(connection.id),
        company_id: CompanyId::new(connection.company_id),
        kind: TypeName::parse("mcp").map_err(|_| invalid())?,
        authorized: true,
        readiness: if !connection.enabled || connection.tool_grants.is_empty() || !has_sheet_grants
        {
            ResourceReadiness::Revoked
        } else if connection.auth == McpAuth::Bearer && !connection.secret_set {
            ResourceReadiness::Unavailable
        } else {
            ResourceReadiness::Ready
        },
        supported_contracts,
    })
}

/// The stored approval re-validated against the connection's current grant and reviewed
/// discovery. Drift or a removed grant makes the approval unusable (missing).
fn approved(
    connection: &CompanyMcpConnection,
    tool: &publication::ToolSnapshot,
    approval_required: bool,
) -> AppResult<()> {
    let name = tool.contract.name.as_str();
    McpOperation {
        tool: tool.clone(),
        approval_required,
    }
    .validate(
        CompanyId::new(connection.company_id),
        connection
            .discovered_tools
            .iter()
            .find(|reviewed| reviewed.name.as_str() == name),
        connection
            .tool_grants
            .iter()
            .any(|grant| grant.as_str() == name),
    )
    .map_err(|_| missing())
}

/// Current approval for `wanted` on exactly this connection; only the slot may differ.
pub(super) async fn policy_on(
    tx: &mut Transaction<'_, Postgres>,
    connection: &CompanyMcpConnection,
    wanted: &publication::ToolSnapshot,
) -> AppResult<CurrentActionPolicy> {
    policy_for_capture_on(tx, connection, wanted, CaptureLockMode::ForShare).await
}

pub(super) async fn policy_for_capture_on(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
    wanted: &publication::ToolSnapshot,
    locks: CaptureLockMode,
) -> AppResult<CurrentActionPolicy> {
    let query = match locks {
        CaptureLockMode::ForShare => {
            "SELECT snapshot,approval_required FROM workflow_mcp_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3 FOR SHARE"
        }
        CaptureLockMode::ReadOnly => {
            "SELECT snapshot,approval_required FROM workflow_mcp_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3"
        }
    };
    let (snapshot, approval_required): (Value, bool) = sqlx::query_as(query)
        .bind(connection.company_id)
        .bind(connection.id)
        .bind(wanted.contract.name.as_str())
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(missing)?;
    let mut tool: publication::ToolSnapshot =
        serde_json::from_value(snapshot).map_err(|_| invalid())?;
    approved(connection, &tool, approval_required)?;
    if let Some(setup) = google_setup::on(db, connection.company_id, connection.id).await? {
        let policy = GoogleMcpTool::for_app(&setup.app, tool.contract.name.as_str())?;
        let offered = connection
            .discovered_tools
            .iter()
            .find(|item| item.name.as_str() == tool.contract.name.as_str());
        if tool.policy.effect != google_review::effect(policy)
            || tool.policy.recovery != ActionRecovery::Reconcile
            || !policy.permits_approval(approval_required)
            || offered.is_none_or(|item| item.output_schema.is_none())
        {
            return Err(missing());
        }
    }
    tool.contract.connection = wanted.contract.connection.clone();
    if serde_json::to_value(&tool).map_err(|_| invalid())?
        != serde_json::to_value(wanted).map_err(|_| invalid())?
    {
        return Err(missing());
    }
    Ok(CurrentActionPolicy {
        tool,
        approval_required,
    })
}

/// Publication: some ready company connection currently approves exactly this tool.
/// Binding and admission later check the exact bound connection with `policy_on`.
pub(super) async fn registered_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    wanted: &publication::ToolSnapshot,
) -> AppResult<Uuid> {
    let mut normalized = wanted.clone();
    normalized.contract.connection = None;
    let snapshot = serde_json::to_value(&normalized).map_err(|_| invalid())?;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT operation.connection_id FROM workflow_mcp_operations AS operation JOIN company_mcp_connections AS connection ON connection.company_id=operation.company_id AND connection.id=operation.connection_id WHERE operation.revoked_at IS NULL AND operation.company_id=$1 AND operation.name=$2 AND operation.snapshot=$3 AND connection.deleted_at IS NULL AND connection.enabled ORDER BY operation.connection_id LIMIT 65")
        .bind(company.as_uuid()).bind(wanted.contract.name.as_str()).bind(snapshot).fetch_all(&mut **tx).await?;
    for id in ids {
        let Some(connection) = connection_on(tx, company, id).await? else {
            continue;
        };
        if status_on(tx, &connection).await?.readiness == ResourceReadiness::Ready {
            policy_on(tx, &connection, &normalized).await?;
            return Ok(id);
        }
    }
    Err(missing())
}

pub(super) fn mcp_target(target: &ActionTarget) -> AppResult<Uuid> {
    match target {
        ActionTarget::Connection {
            resource,
            resource_kind,
        } if resource_kind.as_str() == "mcp" => Ok(*resource),
        _ => Err(missing()),
    }
}

/// The same readiness and approval checks reservation enforces, for preparation and use.
pub(super) async fn current_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionRequest,
) -> AppResult<(CompanyMcpConnection, ActionAccessDecision)> {
    let connection = connection_on(tx, request.scope.company, mcp_target(&request.target)?)
        .await?
        .ok_or_else(missing)?;
    google_review::check_run_selection_on(tx, &connection, request).await?;
    validate_resource(request, &status_on(tx, &connection).await?)?;
    let decision = validate_current_authority(
        request,
        &policy_on(tx, &connection, &request.contract).await?,
    )?;
    Ok((connection, decision))
}

pub struct McpActionAuthority;
#[async_trait]
impl action_dispatch::SqlActionAuthority for McpActionAuthority {
    async fn lock_current(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        authority: &ActionRunAuthority,
    ) -> AppResult<action_dispatch::LockedActionAuthority> {
        let request = authority.action.request();
        Box::pin(super::meta_review_rerun::filing_on(tx, request)).await?;
        super::native_mcp::live_on(tx, request).await?;
        let connection = connection_on(tx, request.scope.company, mcp_target(&request.target)?)
            .await?
            .ok_or_else(missing)?;
        google_review::check_run_selection_on(tx, &connection, request).await?;
        let current = super::integration_authority::mcp_snapshot(tx, &connection).await?;
        super::integration_authority::check_snapshot(request, current)?;
        let policy = policy_on(tx, &connection, &request.contract).await?;
        let calendar = super::calendar_runtime::prove_on(tx, &connection, request).await?;
        if calendar != request.context.calendar {
            return Err(missing());
        }
        if connection.endpoint.as_str()
            == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT
            || request.context.sheets.is_some()
        {
            let facts = super::http::runtime::facts(tx, request.scope).await?;
            let sheets =
                super::sheets_runtime::prove_on(tx, &facts.bundle, &connection, request).await?;
            if sheets != request.context.sheets {
                return Err(missing());
            }
        }
        Ok(action_dispatch::LockedActionAuthority {
            resource: status_on(tx, &connection).await?,
            policy,
        })
    }
}

/// Registration and revocation lock the company and person, require managing the connection's
/// unit (Plan07), then lock the connection.
async fn edit_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    id: Uuid,
    catalog_revision: i64,
) -> AppResult<CompanyMcpConnection> {
    crate::adapters::persistence::unit_resources::authorize_resource_on(
        tx,
        actor,
        company,
        crate::application::ports::unit_resources::UnitResourceKind::McpConnection,
        id,
    )
    .await?;
    sqlx::query("SELECT id FROM company_mcp_connections WHERE company_id=$1 AND id=$2 AND deleted_at IS NULL FOR UPDATE")
        .bind(company.as_uuid()).bind(id).fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
    let connection = crate::adapters::persistence::mcp::connection_on(tx, company.as_uuid(), id)
        .await?
        .ok_or_else(missing)?;
    if connection.revision != catalog_revision {
        return Err(conflict());
    }
    Ok(connection)
}
async fn current_version(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    connection: Uuid,
    name: &str,
) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar("SELECT version FROM workflow_mcp_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3 FOR UPDATE")
        .bind(company.as_uuid()).bind(connection).bind(name).fetch_optional(&mut **tx).await?)
}

async fn register_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    connection: Uuid,
    operation: McpOperation,
    expected_version: Option<Uuid>,
) -> AppResult<Uuid> {
    let name = operation.tool.contract.name.as_str();
    let snapshot = serde_json::to_value(&operation.tool).map_err(|_| invalid())?;
    let version = Uuid::new_v4();
    let current = current_version(tx, company, connection, name).await?;
    let written = match (current, expected_version) {
            (None, None) => sqlx::query("INSERT INTO workflow_mcp_operations(company_id,connection_id,name,snapshot,approval_required,version) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(company_id,connection_id,name) DO UPDATE SET snapshot=EXCLUDED.snapshot,approval_required=EXCLUDED.approval_required,version=EXCLUDED.version,revoked_at=NULL WHERE workflow_mcp_operations.revoked_at IS NOT NULL")
                .bind(company.as_uuid()).bind(connection).bind(name).bind(snapshot).bind(operation.approval_required).bind(version).execute(&mut **tx).await?,
            (Some(current), Some(expected)) if current == expected => sqlx::query("UPDATE workflow_mcp_operations SET snapshot=$4,approval_required=$5,version=$6 WHERE company_id=$1 AND connection_id=$2 AND name=$3 AND version=$7")
                .bind(company.as_uuid()).bind(connection).bind(name).bind(snapshot).bind(operation.approval_required).bind(version).bind(expected).execute(&mut **tx).await?,
            _ => return Err(conflict()),
        };
    if written.rows_affected() != 1 {
        return Err(conflict());
    }
    Ok(version)
}

#[async_trait]
impl McpOperations for PostgresPersistence {
    async fn review_google_catalog(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        review: GoogleCatalogReview,
    ) -> AppResult<()> {
        google_review::review(self, company, actor, review).await
    }

    async fn reviewed_mcp_operations(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        read: McpOperationRead,
    ) -> AppResult<McpOperationPage> {
        let mut tx = begin_http(self).await?;
        let connection = edit_on(
            &mut tx,
            company,
            actor,
            read.connection,
            read.catalog_revision,
        )
        .await?;
        let (exact, after) = match &read.selection {
            McpOperationSelection::Page { after } => (None, after.as_ref()),
            McpOperationSelection::Exact(name) => (Some(name), None),
        };
        let limit = if exact.is_some() {
            1
        } else {
            MCP_REVIEW_PAGE_SIZE + 1
        };
        let mut rows = sqlx::query_as::<_, reviews::Row>(reviews::SQL)
            .bind(company.as_uuid())
            .bind(read.connection)
            .bind(exact.map(|name| name.as_str()))
            .bind(after.map(|name| name.as_str()))
            .bind(limit as i64)
            .fetch_all(&mut *tx)
            .await?;
        let next = if rows.len() > MCP_REVIEW_PAGE_SIZE {
            rows.pop();
            Some(TypeName::parse(rows.last().unwrap().name.as_str()).map_err(|_| invalid())?)
        } else {
            None
        };
        let operations = rows
            .into_iter()
            .map(|row| row.review(&connection))
            .collect::<AppResult<_>>()?;
        tx.commit().await?;
        Ok(McpOperationPage { operations, next })
    }

    async fn register_mcp_operation(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        write: McpOperationWrite,
    ) -> AppResult<Uuid> {
        let tool = &write.operation.tool;
        let name = tool.contract.name.as_str();
        let mut tx = begin_http(self).await?;
        let connection = edit_on(
            &mut tx,
            company,
            actor,
            write.connection,
            write.catalog_revision,
        )
        .await?;
        if reserved_google_mcp(connection.endpoint.as_str()) {
            return Err(AppError::Forbidden(
                "Review Google MCP tools through connection setup".into(),
            ));
        }
        write.operation.validate(
            company,
            connection
                .discovered_tools
                .iter()
                .find(|reviewed| reviewed.name.as_str() == name),
            connection
                .tool_grants
                .iter()
                .any(|grant| grant.as_str() == name),
        )?;
        let others: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_mcp_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name<>$3")
            .bind(company.as_uuid()).bind(connection.id).bind(name).fetch_one(&mut *tx).await?;
        if others >= MAX_MCP_OPERATIONS as i64 {
            return Err(crate::application::workflow::mcp::invalid());
        }
        let version = register_on(
            &mut tx,
            company,
            connection.id,
            write.operation,
            write.expected_version,
        )
        .await?;
        tx.commit().await?;
        Ok(version)
    }
    async fn revoke_mcp_operation(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        revoke: McpOperationRevoke,
    ) -> AppResult<()> {
        let mut tx = begin_http(self).await?;
        let connection = edit_on(
            &mut tx,
            company,
            actor,
            revoke.connection,
            revoke.catalog_revision,
        )
        .await?;
        if reserved_google_mcp(connection.endpoint.as_str()) {
            return Err(invalid());
        }
        let deleted = sqlx::query("UPDATE workflow_mcp_operations SET revoked_at=clock_timestamp() WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3 AND version=$4")
            .bind(company.as_uuid()).bind(revoke.connection).bind(revoke.name.as_str()).bind(revoke.version).execute(&mut *tx).await?;
        if deleted.rows_affected() != 1 {
            return Err(conflict());
        }
        tx.commit().await?;
        Ok(())
    }
}

#[async_trait]
impl McpActionUse for PostgresPersistence {
    /// Its own short transaction: current company authority of the frozen actor, live run,
    /// connection readiness and approval, then the tenant-and-connection-bound credential.
    async fn mcp_use(&self, request: &ActionRequest) -> AppResult<McpUse> {
        let company = request.scope.company;
        let mut tx = begin_http(self).await?;
        let prefix = action_authority::prelock_native_on(&mut tx, request.scope).await?;
        if let Some(prefix) = prefix {
            if prefix.actor != Some(WorkflowActor::authenticated(request.context.actor)?) {
                return Err(missing());
            }
        } else {
            super::resources::authorize_use_on(
                &mut tx,
                company,
                WorkflowActor::authenticated(request.context.actor)?,
                mcp_target(&request.target)?,
            )
            .await?;
        }
        let locks = prefix
            .map(|prefix| prefix.locks)
            .unwrap_or(super::row_locks::RowLocks::Wait);
        Box::pin(super::meta_review_rerun::filing_on(&mut tx, request)).await?;
        live_run_with_locks_on(&mut tx, request, locks)
            .await
            .map_err(|error| match prefix {
                Some(prefix) => prefix.error(error),
                None => error,
            })?;
        super::native_mcp::live_on(&mut tx, request).await?;
        super::agent_origin::current_on(&mut tx, request).await?;
        let protected =
            super::meta_financial::restricted_action_on(&mut tx, request.scope, None).await?;
        if protected && request.context.integration.is_some() {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        let (connection, decision) = current_on(&mut tx, request).await?;
        if let Some(pins) = request.context.meta_review {
            if !pins.iter().any(|pin| pin.resource == connection.id) {
                return Err(missing());
            }
            verify_review_pins_on(&mut tx, company, &pins).await?;
        }
        if protected && decision == ActionAccessDecision::ApprovalRequired {
            // Return the reviewed refusal without opening the data credential or approval history.
            tx.commit().await?;
            return Ok(McpUse {
                endpoint: connection.endpoint,
                authentication:
                    crate::application::workflow::http::PreparedAuthentication::ConnectionOwned(
                        None,
                    ),
                credential_revision: connection.credential_revision,
                approval_required: true,
                financial: None,
            });
        }
        let current = super::integration_authority::mcp_snapshot(&mut tx, &connection).await?;
        super::integration_authority::check_snapshot(request, current.clone())?;
        if protected && current.is_some() {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        if let Some(snapshot) = current {
            let approved = decisions::approvals::approved_request(&mut tx, request).await?;
            tx.commit().await?;
            return Ok(McpUse {
                endpoint: connection.endpoint,
                authentication:
                    crate::application::workflow::http::PreparedAuthentication::Integration(
                        Box::new(snapshot),
                    ),
                credential_revision: connection.credential_revision,
                approval_required: decision == ActionAccessDecision::ApprovalRequired && !approved,
                financial: None,
            });
        }
        let envelope: Option<String> = sqlx::query_scalar(
            "SELECT envelope FROM company_mcp_credentials WHERE company_id=$1 AND connection_id=$2",
        )
        .bind(company.as_uuid())
        .bind(connection.id)
        .fetch_optional(&mut *tx)
        .await?;
        let token = envelope
            .map(|envelope| {
                self.credential_cipher()?.open_envelope(
                    &CredentialContext::company_mcp_credential(company.as_uuid(), connection.id),
                    &envelope,
                )
            })
            .transpose()?;
        if (connection.auth == McpAuth::Bearer) != token.is_some() {
            return Err(missing());
        }
        let approved =
            !protected && decisions::approvals::approved_request(&mut tx, request).await?;
        tx.commit().await?;
        let financial = super::meta_financial::for_action(
            self,
            request,
            connection.id,
            &connection.endpoint,
            connection.revision,
            connection.credential_revision,
        )
        .await?;
        Ok(McpUse {
            endpoint: connection.endpoint,
            authentication:
                crate::application::workflow::http::PreparedAuthentication::ConnectionOwned(token),
            credential_revision: connection.credential_revision,
            approval_required: decision == ActionAccessDecision::ApprovalRequired && !approved,
            financial,
        })
    }

    async fn variant_lineage_lookup(&self, original: &ActionRequest) -> AppResult<ActionRequest> {
        let mut tx = begin_http(self).await?;
        let facts = super::http::runtime::facts(&mut tx, original.scope).await?;
        let lookup = variant_lineage_request(original, &facts)?;
        tx.commit().await?;
        Ok(lookup)
    }

    async fn reserve_review_session(
        &self,
        fence: WorkflowFence,
        identity: &ReviewSessionIdentity,
    ) -> AppResult<ReviewSessionAdmission> {
        review_permits::reserve(self, fence, identity).await
    }

    async fn review_session_live(
        &self,
        fence: WorkflowFence,
        identity: &ReviewSessionIdentity,
        id: Uuid,
    ) -> AppResult<bool> {
        review_permits::live(self, fence, identity, id).await
    }

    async fn close_review_session(
        &self,
        identity: &ReviewSessionIdentity,
        id: Uuid,
        retry_after: Option<chrono::DateTime<chrono::Utc>>,
    ) -> AppResult<()> {
        review_permits::close(self, identity, id, retry_after).await
    }
}

pub(super) fn variant_lineage_request(
    original: &ActionRequest,
    facts: &super::http::runtime::RunFacts,
) -> AppResult<ActionRequest> {
    use crate::application::workflow::meta_lineage;
    if !meta_lineage::supports(original.operation_key.as_str(), &original.arguments)
        || original.idempotency.is_none()
        || !matches!(
            original.context.origin,
            crate::application::agent::ToolCallOrigin::Workflow
        )
    {
        return Err(missing());
    }
    frozen_receipt_request(
        original,
        facts,
        meta_lineage::LOOKUP_PLAN,
        meta_lineage::original_lookup(original.operation_key.as_str(), &original.arguments)?,
    )
}

pub(super) fn frozen_receipt_request(
    original: &ActionRequest,
    facts: &super::http::runtime::RunFacts,
    tool: &str,
    arguments: Value,
) -> AppResult<ActionRequest> {
    let slot = original
        .contract
        .contract
        .connection
        .as_ref()
        .ok_or_else(missing)?;
    let lookup = runtime::request(original.scope, facts, slot, tool, arguments)?;
    if lookup.target != original.target
        || lookup.context.actor != original.context.actor
        || lookup.idempotency.is_some()
        || lookup.contract.policy.effect != ActionEffect::Read
    {
        return Err(missing());
    }
    Ok(lookup)
}

#[async_trait]
impl ActionEffectStates for PostgresPersistence {
    async fn effect_state(
        &self,
        scope: ActionScope,
        subject: &ApprovalSubject,
    ) -> AppResult<ActionEffectState> {
        let state: Option<String> = sqlx::query_scalar("SELECT effect_state FROM workflow_action_effect_states WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND invocation_id=$4 AND argument_digest=$5")
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(subject.invocation.as_uuid()).bind(subject.argument_digest.as_str()).fetch_optional(self.pool()).await?;
        match state.as_deref() {
            Some("prepared") => Ok(ActionEffectState::Prepared),
            Some("possible_dispatch") => Ok(ActionEffectState::PossibleDispatch),
            Some("needs_reconciliation") => Ok(ActionEffectState::NeedsReconciliation),
            Some("not_applied") => Ok(ActionEffectState::NotApplied),
            Some("applied_without_result") => Ok(ActionEffectState::AppliedWithoutResult),
            Some("committed") => Ok(ActionEffectState::Committed),
            Some(_) => Err(invalid()),
            None => Err(missing()),
        }
    }
}
