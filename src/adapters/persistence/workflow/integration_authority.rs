//! Host-only action/fence knowledge stays here. Gateway DTOs contain none of it.
use super::action_dispatch::{
    LockedActionAuthority, PostgresActionDispatch, SqlActionAuthority, SqlLocalAction,
};
use super::*;
use crate::application::workflow::actions::*;
use crate::{
    adapters::{
        integrations::owner::{client_namespace, company_binding},
        persistence::{
            integration_bindings::{binding, mcp_binding},
            integrations::PostgresVault,
        },
    },
    application::{
        agent::ToolCallOrigin,
        integrations::{execution::CredentialDispatchGate, *},
        use_cases::integration_binding::BindingKind,
    },
    domain::integrations::{self as integration, UseGrantId, authority::*},
    entities::mcp::{CompanyMcpConnection, McpAuth},
};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

pub(in crate::adapters::persistence) async fn http_snapshot(
    db: &mut PgConnection,
    connection: &crate::application::workflow::http::HttpConnection,
) -> AppResult<Option<AuthorizationSnapshot>> {
    let CredentialSource::Integration(reference) = &connection.credential_source else {
        return Ok(None);
    };
    snapshot(
        db,
        ConnectionIdentity {
            company: connection.company.as_uuid(),
            binding: binding(
                connection.company.as_uuid(),
                connection.id,
                BindingKind::Http,
            ),
            kind: BindingKind::Http,
            reference,
            revision: connection.revision,
            catalog: connection.revision,
            destination: connection.origin.as_str(),
        },
    )
    .await
    .map(Some)
}
pub(in crate::adapters::persistence) async fn mcp_snapshot(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
) -> AppResult<Option<AuthorizationSnapshot>> {
    if crate::application::integrations::manifests::reserved_google_mcp(
        connection.endpoint.as_str(),
    ) {
        let setup = crate::adapters::persistence::mcp::google_setup::on(
            db,
            connection.company_id,
            connection.id,
        )
        .await?
        .ok_or_else(missing)?;
        if !connection.enabled
            || setup.phase
                != crate::application::use_cases::integration_binding::GoogleSetupPhase::Active
        {
            return Err(missing());
        }
        let current = mcp_configuration_snapshot(db, connection)
            .await?
            .ok_or_else(missing)?;
        use crate::application::integrations::sheets::{GoogleSheetGrant, sheets_policy_digest};
        use crate::application::use_cases::integration_binding::ReviewedGoogleTool;
        type ReviewedProposalRow = (
            sqlx::types::Json<Vec<ReviewedGoogleTool>>,
            sqlx::types::Json<Vec<GoogleSheetGrant>>,
            Option<String>,
            i64,
        );
        let reviewed: Option<ReviewedProposalRow> = sqlx::query_as(
            "SELECT proposal.google_reviewed_tools, proposal.google_reviewed_sheets,
                    proposal.google_policy_digest, proposal.connection_revision
             FROM integration_binding_proposals AS proposal
             WHERE proposal.id=$1 AND proposal.company_id=$2 AND proposal.connection_id=$3
               AND proposal.google_consent='activate' AND proposal.consumed AND proposal.connection_revision+1=$4
               AND proposal.confirmed_account_id=$5 AND proposal.google_authorization=$6 AND proposal.app_policy=$7
               AND proposal.google_screening_digest=$8 AND proposal.google_unit_id=$9",
        ).bind(setup.proposal).bind(connection.company_id).bind(connection.id).bind(connection.revision)
            .bind(current.account.as_uuid()).bind(current.account_authorization.get()).bind(current.app_policy.as_str())
            .bind(crate::application::integrations::screening::disclosure_digest())
            .bind(connection.unit_id).fetch_optional(&mut *db).await?;
        let (
            sqlx::types::Json(reviewed_tools),
            sqlx::types::Json(reviewed_sheets),
            stored_policy_digest,
            proposal_rev,
        ) = reviewed.ok_or_else(missing)?;
        if reviewed_tools
            != crate::adapters::persistence::mcp::google_setup::review_summary_on(
                db, connection, &setup.app,
            )
            .await?
            || setup.app != current.app
            || !PostgresVault::google_account_current_on(db, &current).await?
        {
            return Err(missing());
        }
        if crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app) {
            let live_sheets = crate::adapters::persistence::mcp::google_setup::sheet_grants_on(
                db,
                connection.company_id,
                connection.id,
            )
            .await?;
            let unit_id = connection.unit_id.ok_or_else(missing)?;
            let recomputed = sheets_policy_digest(
                connection.company_id,
                connection.id,
                setup.app.as_str(),
                current.app_policy.as_str(),
                connection.endpoint.as_str(),
                unit_id,
                proposal_rev,
                &reviewed_tools,
                &reviewed_sheets,
            )?;
            let sheet_ids: Vec<_> = live_sheets
                .iter()
                .map(|grant| grant.spreadsheet_id.clone())
                .collect();
            if live_sheets.is_empty()
                || live_sheets != reviewed_sheets
                || stored_policy_digest.as_deref() != Some(recomputed.as_str())
                || !PostgresVault::account_has_verified_sheets_on(
                    db,
                    current.account,
                    current.account_authorization,
                    &sheet_ids,
                )
                .await?
            {
                return Err(missing());
            }
        }
        let owner = grant_owner_user(db, current.grant).await?;
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM department_members AS member
             JOIN principals AS principal ON principal.company_id=member.company_id AND principal.user_id=member.root_user_id
             WHERE member.company_id=$1 AND member.root_user_id=$2 AND principal.kind='person')",
        ).bind(connection.company_id).bind(owner).fetch_one(&mut *db).await?;
        if !member {
            return Err(missing());
        }
        return Ok(Some(current));
    }
    mcp_configuration_snapshot(db, connection).await
}

pub(super) async fn grant_owner_user(db: &mut PgConnection, grant: UseGrantId) -> AppResult<Uuid> {
    let grant = PostgresVault::grant_metadata_on(db, grant).await?;
    if grant.owner.namespace != client_namespace() {
        return Err(missing());
    }
    Uuid::parse_str(grant.owner.subject.as_str()).map_err(|_| missing())
}

pub(in crate::adapters::persistence) async fn mcp_configuration_snapshot(
    db: &mut PgConnection,
    connection: &CompanyMcpConnection,
) -> AppResult<Option<AuthorizationSnapshot>> {
    let McpAuth::Integration(reference) = &connection.auth else {
        return Ok(None);
    };
    snapshot(
        db,
        ConnectionIdentity {
            company: connection.company_id,
            binding: mcp_binding(connection),
            kind: BindingKind::Mcp,
            reference,
            revision: connection.revision,
            catalog: connection.revision,
            destination: connection.endpoint.as_str(),
        },
    )
    .await
    .map(Some)
}
impl PostgresPersistence {
    pub(crate) async fn invalidate_google_catalog(
        &self,
        request: &ActionDispatchRequest,
        expected: &AuthorizationSnapshot,
    ) -> AppResult<()> {
        if !crate::application::integrations::manifests::is_google_mcp(
            expected.destination.as_str(),
        ) {
            return Err(missing());
        }
        let company = request.scope().company;
        let mut tx = self.pool().begin().await?;
        lease::lock_lease_company_on(&mut tx, company).await?;
        let connection: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM company_mcp_connections
             WHERE company_id=$1 AND revision=$2 AND integration_grant_id=$3 AND integration_grant_revision=$4
               AND integration_account_id=$5 AND integration_authorization=$6 AND endpoint_url=$7
               AND google_app_id=$8 AND google_setup_phase='active' AND deleted_at IS NULL FOR UPDATE",
        ).bind(company.as_uuid()).bind(expected.connection_revision.get()).bind(expected.grant.as_uuid())
            .bind(expected.grant_revision.get()).bind(expected.account.as_uuid()).bind(expected.account_authorization.get())
            .bind(expected.destination.as_str()).bind(expected.app.as_str()).fetch_optional(&mut *tx).await?;
        if let Some(connection) = connection {
            crate::adapters::persistence::mcp::google_setup::reset_on(
                &mut tx,
                company.as_uuid(),
                connection,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

struct ConnectionIdentity<'a> {
    company: Uuid,
    binding: integration::HostBinding,
    kind: BindingKind,
    reference: &'a IntegrationReference,
    revision: i64,
    catalog: i64,
    destination: &'a str,
}
async fn snapshot(
    db: &mut PgConnection,
    c: ConnectionIdentity<'_>,
) -> AppResult<AuthorizationSnapshot> {
    super::super::company::sandbox::require_live_credentials_on(db, c.company).await?;
    let grant = PostgresVault::grant_metadata_on(db, c.reference.grant).await?;
    let destination = ApprovedDestination::parse(c.destination)?;
    if !grant.enabled
        || grant.client != client_namespace()
        || grant.account != c.reference.account
        || grant.account_authorization != c.reference.authorization
        || grant.revision != c.reference.grant_revision
        || grant.binding != c.binding
        || grant.host_scope != company_binding(c.company)
        || grant.destination != destination
        || grant.purpose != c.kind.purpose()
    {
        return Err(missing());
    }
    Ok(AuthorizationSnapshot {
        account: grant.account,
        grant: grant.id,
        client: grant.client,
        binding: grant.binding,
        app: grant.app,
        app_policy: grant.app_policy,
        destination,
        account_authorization: grant.account_authorization,
        grant_revision: grant.revision,
        connection_revision: integration::ConnectionRevision::new(c.revision)?,
        catalog_revision: integration::CatalogRevision::new(c.catalog)?,
    })
}
pub(super) fn check_snapshot(
    request: &ActionRequest,
    current: Option<AuthorizationSnapshot>,
) -> AppResult<()> {
    if request.context.integration != current
        || current.is_some()
            && !matches!(
                request.context.origin,
                ToolCallOrigin::Workflow | ToolCallOrigin::Agent(_)
            )
    {
        return Err(missing());
    }
    Ok(())
}
struct IntegrationResource(BindingKind);
#[async_trait]
impl SqlActionAuthority for IntegrationResource {
    async fn lock_current(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        authority: &ActionRunAuthority,
    ) -> AppResult<LockedActionAuthority> {
        match self.0 {
            BindingKind::Http => http::HttpActionAuthority.lock_current(tx, authority).await,
            BindingKind::Mcp => mcp::McpActionAuthority.lock_current(tx, authority).await,
        }
    }
}
struct NoLocal;
#[async_trait]
impl SqlLocalAction for NoLocal {
    async fn apply(
        &self,
        _: &mut Transaction<'_, Postgres>,
        _: &FrozenAction,
        _: &ApprovalSubject,
        _: super::action_dispatch::EffectWindow,
    ) -> AppResult<Value> {
        Err(missing())
    }
}
/// Runtime capability is bound to one exact request and rechecks persistence on
/// every use; neither the opaque UUID nor the captured observation grants access.
struct HostDispatchAuthority {
    persistence: PostgresPersistence,
    request: ActionDispatchRequest,
    expected: AuthorizedInvocation,
    owner: Uuid,
    kind: BindingKind,
}
impl HostDispatchAuthority {
    async fn current(&self, tx: &mut Transaction<'_, Postgres>) -> AppResult<FrozenAction> {
        super::super::company::sandbox::require_business_destination_on(
            tx,
            self.request.scope().company.as_uuid(),
        )
        .await?;
        super::super::company::sandbox::require_live_credentials_on(
            tx,
            self.request.scope().company.as_uuid(),
        )
        .await?;
        let prefix = action_authority::prelock_dispatch_with_owner_on(
            tx,
            &self.request,
            None,
            Some(WorkflowActor::authenticated(self.owner)?),
        )
        .await?;
        let dispatch = PostgresActionDispatch::new(
            self.persistence.clone(),
            IntegrationResource(self.kind),
            NoLocal,
        );
        let authorized = dispatch
            .authorize_prelocked_on(tx, &self.request, Duration::from_secs(2), prefix)
            .await?;
        if authorized.approval_required {
            return Err(missing());
        }
        let origin = authorized.action.request().context.origin;
        if !matches!(origin, ToolCallOrigin::Workflow | ToolCallOrigin::Agent(_)) {
            return Err(missing());
        }
        let facts = http::runtime::facts(tx, self.request.scope()).await?;
        let proof =
            super::gmail_runtime::prove_on(tx, &facts.bundle, authorized.action.request()).await?;
        if proof != authorized.action.request().context.gmail {
            return Err(missing());
        }
        let step: String = sqlx::query_scalar(
            "SELECT step_id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3",
        )
        .bind(self.request.scope().company.as_uuid())
        .bind(self.request.scope().run.as_uuid())
        .bind(self.request.scope().execution.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
        let step = StepId::parse(step).map_err(|_| invalid())?;
        let definition = facts
            .bundle
            .compiled()
            .graph()
            .definition()
            .steps
            .get(&step)
            .ok_or_else(missing)?;
        let permitted = match (self.kind, origin) {
            (BindingKind::Http, ToolCallOrigin::Workflow) => {
                matches!(definition.step_type.as_str(), "http.request" | "tool.call")
            }
            (BindingKind::Http, ToolCallOrigin::Agent(_)) => {
                definition.step_type.as_str() == "agent.run"
            }
            (BindingKind::Mcp, ToolCallOrigin::Workflow) => {
                definition.step_type.as_str() == "mcp.call"
            }
            (BindingKind::Mcp, ToolCallOrigin::Agent(_)) | (_, ToolCallOrigin::ChannelFinal(_)) => {
                false
            }
        };
        if !permitted {
            return Err(missing());
        }
        let member:Option<Uuid>=sqlx::query_scalar(&prefix.locks.sql("SELECT member.root_user_id FROM department_members AS member JOIN principals AS principal ON principal.company_id=member.company_id AND principal.user_id=member.root_user_id WHERE member.company_id=$1 AND member.root_user_id=$2 AND principal.kind='person' FOR SHARE OF member,principal"))
            .bind(self.request.scope().company.as_uuid()).bind(self.owner).fetch_optional(&mut **tx).await
            .map_err(|error| prefix.error(error.into()))?;
        if member.is_none() {
            return Err(missing());
        }
        Ok(authorized.action)
    }
}
#[cfg(test)]
pub(crate) async fn retained_sandbox_http_authority_for_test(
    persistence: &PostgresPersistence,
    request: ActionDispatchRequest,
    expected: AuthorizedInvocation,
    owner: Uuid,
) -> Arc<dyn DispatchAuthority> {
    let authority = HostDispatchAuthority {
        persistence: persistence.clone(),
        request,
        expected,
        owner,
        kind: BindingKind::Http,
    };
    let mut tx = http::begin_http(persistence).await.unwrap();
    // At the real gateway callback the credential fence also refuses this request. Check the
    // exact error here to verify destination denial wins before that independent fence.
    assert!(matches!(
        authority.current(&mut tx).await,
        Err(AppError::BadRequest(reason)) if reason == "Sandbox business destination is prohibited"
    ));
    tx.rollback().await.unwrap();
    Arc::new(authority)
}

#[async_trait]
impl DispatchAuthority for HostDispatchAuthority {
    async fn check(
        &self,
        invocation: &AuthorizedInvocation,
        module: &dyn CredentialDispatchGate,
    ) -> integration::IntegrationResult<()> {
        if serde_json::to_value(invocation).map_err(|_| integration::IntegrationError::Invalid)?
            != serde_json::to_value(&self.expected)
                .map_err(|_| integration::IntegrationError::Invalid)?
            || invocation.deadline <= Utc::now()
        {
            return Err(integration::IntegrationError::Denied);
        }
        let mut tx = http::begin_http(&self.persistence)
            .await
            .map_err(host_error)?;
        let current = self.current(&mut tx).await.map_err(host_error)?;
        let expected_wire_args = wire_arguments_on(&mut tx, &current, self.kind)
            .await
            .map_err(host_error)?;
        if digest(current.operation_digest().as_str()).map_err(host_error)?
            != invocation.request_digest
            || expected_wire_args != *invocation.arguments.value()
            || current.request().operation_key.as_str() != invocation.operation.as_str()
            || current.request().context.integration.as_ref() != Some(&invocation.authorization)
            || current.request().context.sheets != invocation.sheets
            || operation_target(&current, self.kind, &expected_wire_args).map_err(host_error)?
                != invocation.target
        {
            return Err(integration::IntegrationError::Denied);
        }
        module
            .check(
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
        // Row locks preserve the checked identities, but time still passes while
        // the module waits. Match ordinary remote entry's final live-window check.
        if invocation.deadline <= Utc::now()
            || super::lease::live_window(&mut tx, self.request.fence, tokio::time::Instant::now())
                .await
                .map_err(host_error)?
                .is_none()
        {
            return Err(integration::IntegrationError::Denied);
        }
        tx.rollback()
            .await
            .map_err(|_| integration::IntegrationError::Storage)?;
        Ok(())
    }
}
pub(super) fn host_error(error: AppError) -> integration::IntegrationError {
    match error {
        AppError::NotFound(_)
        | AppError::Forbidden(_)
        | AppError::Conflict(_)
        | AppError::BadRequest(_)
        | AppError::Execution(crate::app_error::ExecutionFailure::Sandbox(_)) => {
            integration::IntegrationError::Denied
        }
        _ => integration::IntegrationError::Storage,
    }
}
fn digest(value: &str) -> AppResult<[u8; 32]> {
    if value.len() != 64 {
        return Err(invalid());
    }
    let mut bytes = [0; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).map_err(|_| invalid())?;
    }
    Ok(bytes)
}
/// This produces authority metadata only. Phase06 must call it from the existing
/// remote-entry protocol; it does not authorize replay or perform a business call.
impl PostgresPersistence {
    /// Routing hint only. Production authorization is re-read by preflight and dispatch.
    pub(crate) async fn action_uses_integration(
        &self,
        request: &ActionDispatchRequest,
    ) -> AppResult<bool> {
        let operation: Value = sqlx::query_scalar(
            "SELECT operation FROM workflow_action_intents WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND id=$4 AND argument_digest=$5",
        ).bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
            .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
            .bind(request.subject.argument_digest.as_str()).fetch_optional(self.pool()).await?.ok_or_else(missing)?;
        Ok(FrozenAction::restore(operation)?
            .request()
            .context
            .integration
            .is_some())
    }
    pub(crate) async fn prepare_integration_invocation(
        &self,
        request: ActionDispatchRequest,
        dispatch: integration::DispatchId,
        deadline: DateTime<Utc>,
        cancel: CancellationToken,
    ) -> AppResult<(AuthorizedInvocation, ExecutionContext)> {
        let mut db = self.pool().acquire().await?;
        super::super::company::sandbox::require_business_destination_on(
            &mut db,
            request.scope().company.as_uuid(),
        )
        .await?;
        super::super::company::sandbox::require_live_credentials_on(
            &mut db,
            request.scope().company.as_uuid(),
        )
        .await?;
        drop(db);
        let (operation,run_deadline,correlation):(Value,DateTime<Utc>,String)=sqlx::query_as("SELECT intent.operation,run.deadline,run.correlation_id::text FROM workflow_action_intents AS intent JOIN workflow_runs AS run ON run.company_id=intent.company_id AND run.id=intent.run_id WHERE intent.company_id=$1 AND intent.run_id=$2 AND intent.execution_id=$3 AND intent.id=$4 AND intent.argument_digest=$5")
            .bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid()).bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid()).bind(request.subject.argument_digest.as_str()).fetch_optional(self.pool()).await?.ok_or_else(missing)?;
        let action = FrozenAction::restore(operation)?;
        let authorization = action
            .request()
            .context
            .integration
            .clone()
            .ok_or_else(missing)?;
        let kind = match &action.request().target {
            ActionTarget::Connection { resource_kind, .. }
            | ActionTarget::Local { resource_kind, .. } => match resource_kind.as_str() {
                "http" => BindingKind::Http,
                "mcp" => BindingKind::Mcp,
                _ => return Err(missing()),
            },
        };
        let grant = PostgresVault::new(self.clone())
            .grant_metadata(authorization.grant)
            .await?;
        if grant.client != client_namespace() {
            return Err(missing());
        }
        let owner = Uuid::parse_str(grant.owner.subject.as_str()).map_err(|_| missing())?;
        let mut tx = http::begin_http(self).await?;
        let wire_args = wire_arguments_on(&mut tx, &action, kind).await?;
        let target = operation_target(&action, kind, &wire_args)?;
        let invocation = AuthorizedInvocation {
            calendar: action.request().context.calendar.clone(),
            sheets: action.request().context.sheets.clone(),
            authorization,
            operation: integration::OperationId::parse(action.operation_key().as_str())?,
            target,
            arguments: OperationArguments::new(wire_args)?,
            request_digest: digest(action.operation_digest().as_str())?,
            correlation: integration::CorrelationId::parse(correlation)?,
            dispatch,
            deadline: deadline.min(run_deadline),
            cancellation: integration::CancellationId::parse(Uuid::new_v4().to_string())?,
            host_authority: integration::HostAuthorityReference::parse(Uuid::new_v4().to_string())?,
        };
        let authority = HostDispatchAuthority {
            persistence: self.clone(),
            request,
            expected: invocation.clone(),
            owner,
            kind,
        };
        authority.current(&mut tx).await?;
        tx.rollback().await?;
        Ok((
            invocation,
            ExecutionContext {
                authority: Arc::new(authority),
                dispatch: Arc::new(
                    crate::application::integrations::dispatch::DeniedBusinessDispatch,
                ),
                cancellation: cancel,
                response_bound: crate::application::integrations::ResponseBound::Standard,
            },
        ))
    }
}

async fn wire_arguments_on(
    tx: &mut Transaction<'_, Postgres>,
    action: &FrozenAction,
    kind: BindingKind,
) -> AppResult<Value> {
    if kind == BindingKind::Http {
        let connection_id = match &action.request().target {
            ActionTarget::Connection { resource, .. } | ActionTarget::Local { resource, .. } => {
                *resource
            }
        };
        if let Some(spec_op) = http::load_spec_operation_on(
            tx,
            action.request().scope.company,
            connection_id,
            action.operation_key().as_str(),
        )
        .await?
        {
            let compiled =
                crate::application::integrations::spec_import::compile_operation_request(
                    &spec_op,
                    &action.request().arguments,
                )?;
            return serde_json::to_value(&compiled).map_err(|_| invalid());
        }
    }
    Ok(action.request().arguments.clone())
}

fn operation_target(
    action: &FrozenAction,
    kind: BindingKind,
    wire_args: &Value,
) -> AppResult<OperationTarget> {
    match kind {
        BindingKind::Http => {
            crate::application::workflow::http::HttpRequest::parse(wire_args)?;
            Ok(OperationTarget::Http)
        }
        BindingKind::Mcp => {
            let contract = &action.request().contract.contract;
            let target = OperationTarget::Mcp {
                tool: contract
                    .name
                    .as_str()
                    .to_owned()
                    .try_into()
                    .map_err(|_| missing())?,
                input_schema: contract.input_schema.clone(),
                output_schema: Some(contract.output_schema.clone()),
            };
            target.validate()?;
            Ok(target)
        }
    }
}

/// Reclaim preserves the integration authority already frozen in the exact
/// deterministic action; a changed binding cannot create a replacement action.
/// For `ToolCallOrigin::Agent(_)` tool calls, lookups are scoped via `workflow_action_model_calls`
/// by `model_call_id` so repeated calls to the same HTTP tool within one `agent.run` execution
/// each preserve their own frozen integration snapshot cleanly.
pub(super) async fn frozen_snapshot_on(
    db: &mut PgConnection,
    request: &ActionRequest,
    current: Option<AuthorizationSnapshot>,
    model_call: Option<&ModelToolCallId>,
) -> AppResult<Option<AuthorizationSnapshot>> {
    let rows: Vec<Value> = if let Some(call_id) = model_call {
        sqlx::query_scalar(
            "SELECT intent.operation \
               FROM workflow_action_model_calls AS call_row \
               JOIN workflow_action_intents AS intent \
                 ON intent.company_id = call_row.company_id \
                AND intent.run_id = call_row.run_id \
                AND intent.execution_id = call_row.execution_id \
                AND intent.id = call_row.invocation_id \
              WHERE call_row.company_id = $1 AND call_row.run_id = $2 \
                AND call_row.execution_id = $3 AND call_row.model_call_id = $4 \
              LIMIT 2",
        )
        .bind(request.scope.company.as_uuid())
        .bind(request.scope.run.as_uuid())
        .bind(request.scope.execution.as_uuid())
        .bind(call_id.as_str())
        .fetch_all(db)
        .await?
    } else {
        sqlx::query_scalar(
            "SELECT operation FROM workflow_action_intents \
              WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND operation_key=$4 \
              ORDER BY created_at,id LIMIT 2",
        )
        .bind(request.scope.company.as_uuid())
        .bind(request.scope.run.as_uuid())
        .bind(request.scope.execution.as_uuid())
        .bind(request.operation_key.as_str())
        .fetch_all(db)
        .await?
    };
    if rows.len() > 1 {
        return Err(missing());
    }
    match rows.into_iter().next() {
        None => Ok(current),
        Some(saved) => {
            let action = FrozenAction::restore(saved)?;
            if action.request().target != request.target
                || action.request().context.origin != request.context.origin
            {
                return Err(missing());
            }
            Ok(action.request().context.integration.clone())
        }
    }
}
