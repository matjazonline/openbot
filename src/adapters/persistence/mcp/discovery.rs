//! Genuine owner/configuration authority. There is no workflow action, fence or business port.
use super::*;
use crate::{
    adapters::{
        integrations::owner::owner_for_user,
        persistence::{
            integration_bindings::{member_on, users_on},
            integration_connect_authority::browser_deadline_on,
            integrations::PostgresVault,
            workflow::integration_authority::mcp_configuration_snapshot,
        },
    },
    application::{
        integrations::{manifests::reserved_google_mcp, screening, *},
        use_cases::integration_binding::GoogleSetupPhase,
        workflow::WorkflowActor,
    },
    domain::{
        integrations::{
            authority::{AuthorizationSnapshot, ConfigurationAccess},
            *,
        },
        workflow::CompanyId,
    },
};
use chrono::Utc;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(crate) struct PostgresMcpDiscovery {
    pub(crate) vault: PostgresVault,
    pub(crate) gateway: Arc<dyn ExecutionGateway>,
}
#[async_trait]
impl McpIntegrationDiscovery for PostgresMcpDiscovery {
    async fn refresh(
        &self,
        user: Uuid,
        owner: VerifiedOwner,
        expected: &CompanyMcpConnection,
    ) -> AppResult<CompanyMcpConnection> {
        if owner.owner() != &owner_for_user(user) || reserved_google_mcp(expected.endpoint.as_str())
        {
            return Err(denied());
        }
        let authority = Arc::new(HostConfigurationAuthority {
            persistence: self.vault.persistence.clone(),
            user,
            owner: owner.clone(),
            expected: expected.clone(),
            google: None,
        });
        self.discover(owner, authority).await
    }

    async fn refresh_google(
        &self,
        user: Uuid,
        owner: VerifiedOwner,
        proposal: Uuid,
    ) -> AppResult<CompanyMcpConnection> {
        if owner.owner() != &owner_for_user(user) || owner.browser.is_none() {
            return Err(denied());
        }
        let mut tx = begin(&self.vault.persistence).await?;
        let evidence = GoogleDiscovery::on(&mut tx, user, proposal).await?;
        let expected = get_connection(&mut tx, evidence.company_id, evidence.connection_id).await?;
        tx.rollback().await?;
        let authority = Arc::new(HostConfigurationAuthority {
            persistence: self.vault.persistence.clone(),
            owner: owner.clone(),
            user,
            expected,
            google: Some(evidence),
        });
        self.discover(owner, authority).await
    }
}

impl PostgresMcpDiscovery {
    async fn discover(
        &self,
        owner: VerifiedOwner,
        authority: Arc<HostConfigurationAuthority>,
    ) -> AppResult<CompanyMcpConnection> {
        let mut tx = begin(&authority.persistence).await?;
        let (_, authorization) = authority.current(&mut tx).await?;
        if authority.google.is_some() {
            // A dropped request leaves a durable claim. Only a new setup can list again.
            let claimed = sqlx::query(
                "UPDATE company_mcp_connections SET google_discovery_started=true
                 WHERE company_id=$1 AND id=$2 AND google_setup_phase='discovering' AND NOT google_discovery_started",
            ).bind(authority.expected.company_id).bind(authority.expected.id).execute(&mut *tx).await?;
            if claimed.rows_affected() != 1 {
                return Err(conflict());
            }
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
        let context = OwnerDiscoveryContext {
            owner,
            authorization,
            authority: authority.clone(),
            deadline: Utc::now() + chrono::Duration::seconds(30),
            cancellation: CancellationToken::new(),
        };
        let result = self.discover_and_save(&authority, &context).await;
        if result.is_err() {
            authority.reset_failed_google_discovery().await?;
        }
        result
    }

    async fn discover_and_save(
        &self,
        authority: &HostConfigurationAuthority,
        context: &OwnerDiscoveryContext,
    ) -> AppResult<CompanyMcpConnection> {
        let mut tools = self
            .gateway
            .discover_mcp(context.clone())
            .await?
            .into_tools();
        if authority.google.is_some() {
            let manifest = self
                .vault
                .registry
                .manifest(&context.authorization.app)
                .and_then(|manifest| manifest.mcp.as_ref())
                .ok_or_else(denied)?;
            tools = filter_google_tools(
                CompanyId::new(authority.expected.company_id),
                manifest,
                tools,
            )?;
        }
        authority.save(&self.vault, context, tools).await
    }
}
struct HostConfigurationAuthority {
    persistence: PostgresPersistence,
    user: Uuid,
    owner: VerifiedOwner,
    expected: CompanyMcpConnection,
    google: Option<GoogleDiscovery>,
}

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct GoogleDiscovery {
    id: Uuid,
    company_id: Uuid,
    connection_id: Uuid,
    administrator_id: Uuid,
    connection_revision: i64,
    google_unit_id: Uuid,
    google_session_id: Uuid,
    confirmed_account_id: Uuid,
    google_authorization: i64,
    app_id: String,
    app_policy: String,
    destination: String,
    expires_at: chrono::DateTime<Utc>,
}

impl GoogleDiscovery {
    async fn on(db: &mut PgConnection, user: Uuid, id: Uuid) -> AppResult<Self> {
        sqlx::query_as(
            "SELECT id,company_id,connection_id,administrator_id,connection_revision,google_unit_id,
                google_session_id,confirmed_account_id,google_authorization,app_id,app_policy,destination,expires_at
             FROM integration_binding_proposals WHERE id=$1 AND confirmed_by=$2 AND consumed
                AND google_consent='discover' AND google_screening_digest=$3 AND expires_at>clock_timestamp()",
        ).bind(id).bind(user).bind(screening::disclosure_digest()).fetch_optional(db).await?.ok_or_else(denied)
    }
}

fn filter_google_tools(
    company: CompanyId,
    manifest: &crate::application::integrations::manifests::GoogleMcpManifest,
    tools: Vec<McpDiscoveredTool>,
) -> AppResult<Vec<McpDiscoveredTool>> {
    use crate::application::{agent::ActionEffect, workflow::mcp::McpOperation};
    validate_catalog(&tools, &[])?;
    let allowed = tools
        .into_iter()
        .filter_map(|tool| {
            manifest
                .tool(tool.name.as_str())
                .ok()
                .map(|policy| (tool, policy))
        })
        .map(|(tool, policy)| {
            if tool.output_schema.is_none() {
                return Err(denied());
            }
            if policy.endpoint() == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT
            {
                crate::application::integrations::sheets::validate_discovered_tool_schema(
                    policy, &tool,
                )
                .map_err(|_| denied())?;
            }
            let effect = if policy.read_only() {
                ActionEffect::Read
            } else {
                ActionEffect::Write
            };
            McpOperation::review(company, &tool, effect, policy.approval_required(), 1)
                .map_err(|_| denied())?;
            Ok(tool)
        })
        .collect::<AppResult<Vec<_>>>()?;
    if allowed.is_empty() {
        return Err(denied());
    }
    Ok(allowed)
}

impl HostConfigurationAuthority {
    async fn reset_failed_google_discovery(&self) -> AppResult<()> {
        let Some(google) = &self.google else {
            return Ok(());
        };
        let expected = &self.expected;
        let mut tx = begin(&self.persistence).await?;
        lock_company(&mut tx, expected.company_id).await?;
        let claimed: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM company_mcp_connections
             WHERE company_id=$1 AND id=$2 AND revision=$3 AND credential_revision=$4
               AND google_proposal_id=$5 AND google_setup_phase='discovering' AND google_discovery_started AND deleted_at IS NULL
             FOR UPDATE",
        )
        .bind(expected.company_id)
        .bind(expected.id)
        .bind(expected.revision)
        .bind(expected.credential_revision)
        .bind(google.id)
        .fetch_optional(&mut *tx)
        .await?;
        if claimed.is_some()
            && get_connection(&mut tx, expected.company_id, expected.id)
                .await?
                .auth
                == expected.auth
        {
            google_setup::reset_on(&mut tx, expected.company_id, expected.id).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn identity(&self, tx: &mut Transaction<'_, Postgres>) -> AppResult<()> {
        let mut users = vec![self.user];
        if let Some(google) = &self.google {
            users.push(google.administrator_id);
        }
        users_on(tx, users).await?;
        lock_company(tx, self.expected.company_id).await?;
        // Discovery configures the connection, so it is its unit manager's (Plan07).
        super::authorize_connection_on(
            tx,
            CompanyId::new(self.expected.company_id),
            WorkflowActor::authenticated(
                self.google
                    .as_ref()
                    .map_or(self.user, |g| g.administrator_id),
            )?,
            self.expected.id,
        )
        .await?;
        if self.google.is_some() {
            member_on(tx, self.expected.company_id, self.user).await?;
        }
        if self.owner.browser.is_some() {
            browser_deadline_on(tx, &self.owner).await?;
        }
        Ok(())
    }
    async fn current(
        &self,
        tx: &mut Transaction<'_, Postgres>,
    ) -> AppResult<(CompanyMcpConnection, AuthorizationSnapshot)> {
        self.identity(tx).await?;
        super::require_mcp_destination_on(tx, self.expected.company_id).await?;
        sqlx::query(
            "SELECT id FROM company_mcp_connections WHERE company_id=$1 AND id=$2 FOR UPDATE",
        )
        .bind(self.expected.company_id)
        .bind(self.expected.id)
        .fetch_one(&mut **tx)
        .await?;
        let current = get_connection(tx, self.expected.company_id, self.expected.id).await?;
        if current.enabled != self.google.is_none()
            || current.revision != self.expected.revision
            || current.auth != self.expected.auth
            || current.endpoint != self.expected.endpoint
        {
            return Err(denied());
        }
        let snapshot = mcp_configuration_snapshot(tx, &current)
            .await?
            .ok_or_else(denied)?;
        if let Some(google) = &self.google {
            let setup = google_setup::on(tx, current.company_id, current.id)
                .await?
                .ok_or_else(denied)?;
            let browser = self.owner.browser.as_ref().ok_or_else(denied)?;
            if setup.phase != GoogleSetupPhase::Discovering
                || setup.proposal != Some(google.id)
                || setup.app.as_str() != google.app_id
                || snapshot.app != setup.app
                || snapshot.app_policy.as_str() != google.app_policy
                || snapshot.destination.as_str() != google.destination
                || current.unit_id != Some(google.google_unit_id)
                || current.revision != google.connection_revision + 1
                || snapshot.account.as_uuid() != google.confirmed_account_id
                || snapshot.account_authorization.get() != google.google_authorization
                || browser.session.as_str() != google.google_session_id.to_string()
                || !current.tool_grants.is_empty()
                || *google != GoogleDiscovery::on(tx, self.user, google.id).await?
            {
                return Err(denied());
            }
        }
        Ok((current, snapshot))
    }
    fn same_context(&self, c: &OwnerDiscoveryContext) -> bool {
        let browser_matches = match (&self.owner.browser, &c.owner.browser) {
            (None, None) => true,
            (Some(a), Some(b)) => a.session == b.session && a.binding == b.binding,
            _ => false,
        };
        self.owner.owner() == c.owner.owner()
            && browser_matches
            && !c.cancellation.is_cancelled()
            && c.deadline > Utc::now()
    }
    async fn live(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        c: &OwnerDiscoveryContext,
    ) -> AppResult<()> {
        if !self.same_context(c) {
            return Err(denied());
        }
        self.identity(tx).await?;
        let expires = self
            .google
            .as_ref()
            .map(|g| g.expires_at)
            .unwrap_or(c.deadline);
        let live: bool = sqlx::query_scalar("SELECT clock_timestamp()<$1 AND clock_timestamp()<$2")
            .bind(c.deadline)
            .bind(expires)
            .fetch_one(&mut **tx)
            .await?;
        if !live {
            return Err(denied());
        }
        Ok(())
    }
    async fn save(
        &self,
        vault: &PostgresVault,
        c: &OwnerDiscoveryContext,
        tools: Vec<McpDiscoveredTool>,
    ) -> AppResult<CompanyMcpConnection> {
        let mut tx = begin(&self.persistence).await?;
        let (current, snapshot) = self.current(&mut tx).await?;
        if snapshot != c.authorization {
            return Err(denied());
        }
        let facts = self.facts(&snapshot);
        vault.validate_configuration_under_host(c, facts).await?;
        self.live(&mut tx, c).await?;
        let result = if self.google.is_some() {
            save_google_catalog_on(&mut tx, &current, tools).await?
        } else {
            self.save_generic_catalog_on(&mut tx, current, tools)
                .await?
        };
        // Recheck the separate custody module after the pending host write.
        vault.validate_configuration_under_host(c, facts).await?;
        self.live(&mut tx, c).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn save_generic_catalog_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        current: CompanyMcpConnection,
        tools: Vec<McpDiscoveredTool>,
    ) -> AppResult<CompanyMcpConnection> {
        let grants = current.tool_grants.iter().filter(|name| {
            let old = current.discovered_tools.iter().find(|t| &t.name == *name);
            let new = tools.iter().find(|t| &t.name == *name);
            matches!((old, new), (Some(a), Some(b)) if a.input_schema == b.input_schema && a.output_schema == b.output_schema)
        }).cloned().collect();
        let unit = current.unit_id.ok_or_else(denied)?;
        update_on(
            tx,
            current.company_id,
            unit,
            current.id,
            current.revision,
            McpConnectionWrite {
                slug: current.slug,
                endpoint: current.endpoint,
                enabled: current.enabled,
                auth: current.auth,
                discovered_tools: tools,
                tool_grants: grants,
            },
        )
        .await
    }

    fn facts(&self, snapshot: &AuthorizationSnapshot) -> ConfigurationAuthorityFacts {
        ConfigurationAuthorityFacts {
            owner_is_member: true,
            administrator_can_edit: true,
            access: if self.google.is_some() {
                ConfigurationAccess::OwnerAuthorizedSetup
            } else {
                ConfigurationAccess::Enabled
            },
            connection_revision: snapshot.connection_revision,
            catalog_revision: snapshot.catalog_revision,
        }
    }
}

async fn save_google_catalog_on(
    tx: &mut Transaction<'_, Postgres>,
    current: &CompanyMcpConnection,
    tools: Vec<McpDiscoveredTool>,
) -> AppResult<CompanyMcpConnection> {
    let discovery = serde_json::to_value(tools).map_err(|_| denied())?;
    let changed = sqlx::query(
        "UPDATE company_mcp_connections SET discovery_json=$4,google_setup_phase='discovered',google_discovery_started=false,revision=revision+1
         WHERE company_id=$1 AND id=$2 AND revision=$3 AND google_setup_phase='discovering' AND google_discovery_started",
    ).bind(current.company_id).bind(current.id).bind(current.revision).bind(discovery)
        .execute(&mut **tx).await?;
    if changed.rows_affected() != 1 {
        return Err(denied());
    }
    get_connection(tx, current.company_id, current.id).await
}
#[async_trait]
impl ConfigurationAuthority for HostConfigurationAuthority {
    async fn check(
        &self,
        c: &OwnerDiscoveryContext,
        gate: &dyn ConfigurationCredentialGate,
    ) -> IntegrationResult<()> {
        if !self.same_context(c) {
            return Err(IntegrationError::Denied);
        }
        let mut tx = begin(&self.persistence).await.map_err(map_error)?;
        let (_, snapshot) = self.current(&mut tx).await.map_err(map_error)?;
        if snapshot != c.authorization {
            return Err(IntegrationError::Denied);
        }
        gate.check(c, self.facts(&snapshot)).await?;
        self.live(&mut tx, c).await.map_err(map_error)?;
        tx.rollback().await.map_err(|_| IntegrationError::Storage)?;
        Ok(())
    }
}
async fn begin(p: &PostgresPersistence) -> AppResult<Transaction<'static, Postgres>> {
    let mut tx = p.pool().begin().await?;
    sqlx::query("SELECT set_config('lock_timeout','5s',true),set_config('statement_timeout','5s',true),set_config('idle_in_transaction_session_timeout','12s',true)").execute(&mut *tx).await?;
    Ok(tx)
}
fn denied() -> AppError {
    AppError::Forbidden(
        "MCP discovery requires the current account owner and connection authority".into(),
    )
}
fn map_error(error: AppError) -> IntegrationError {
    match error {
        AppError::NotFound(_) | AppError::Forbidden(_) | AppError::InvalidCredentials => {
            IntegrationError::Denied
        }
        AppError::Conflict(_) => IntegrationError::Conflict,
        _ => IntegrationError::Storage,
    }
}
