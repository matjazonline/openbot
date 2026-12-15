//! Optional external connector gateway bridges (Composio, Pipedream Connect, Action Gateway).
//!
//! External gateways are strictly optional BYOK adapters:
//! - A company admin connects their own gateway account by creating a pinned `workflow_http_connections`
//!   row (`bearer: false`) and binding it through `LocalIntegrationGateway` + `IntegrationBindings`
//!   to an encrypted vault account (`static-api-key` for Composio `X-API-Key`, `static-bearer` for
//!   Pipedream & Action Gateway `Authorization: Bearer`).
//! - Discovered actions are imported as executable `workflow_http_operations` whose `input_schema`
//!   pins the exact HTTP method and path template and validates the action payload under `body`.
//!   Non-read actions default to `approval_required = true` until an admin explicitly marks them
//!   auto-approved.
//! - Outbound execution traverses the single `LocalIntegrationGateway` (`AuthenticatedExecution`)
//!   and `guarded_http` choke point under the workflow lease and emits structured non-secret
//!   `credential.used` and `tool.call` audit records.
use crate::{
    adapters::guarded_http::{self, HttpAuthentication, HttpDestinationPolicy},
    app_error::{AppError, AppResult},
    application::{
        agent::ActionEffect,
        integrations::{
            IntegrationGateway, StaticAccountInput, VerifiedOwner,
            catalog::{
                CatalogAuthMode, CatalogCapabilityPreview, CatalogConnectionKind, CatalogEntry,
                CatalogInstallPreview, CatalogSource, CatalogSourceKind, ExternalGatewayKind,
                mcp_directory::validate_https_public_origin,
            },
            destinations::HttpMethodPolicy,
        },
        use_cases::integration_binding::{BindingKind, IntegrationBindings, ProposeBinding},
        workflow::{
            WorkflowActor,
            http::{
                HttpConnection, HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin,
                HttpRequest,
            },
        },
    },
    domain::{
        entities::{department::DepartmentId, value_objects::HttpConnectionSlug},
        integrations::{
            AccountKey, AccountMetadata, AppId, ConnectedAccount, IntegrationError,
            IntegrationResult, authority::UseGrant,
        },
        workflow::{CompanyId, TypeName},
    },
};
use async_trait::async_trait;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const MAX_GATEWAY_ACTIONS_PER_IMPORT: usize = 64;

/// Vault app backing each external gateway's wire authentication method.
pub(crate) fn gateway_vault_app(gateway: ExternalGatewayKind) -> AppId {
    match gateway {
        // Composio authenticates via `X-API-Key`, matching `static-api-key` in `static_registry()`.
        ExternalGatewayKind::Composio => {
            AppId::parse("static-api-key").expect("static-api-key app id")
        }
        // Pipedream Connect and Action Gateway authenticate via `Authorization: Bearer`.
        ExternalGatewayKind::Pipedream | ExternalGatewayKind::ActionGateway => {
            AppId::parse("static-bearer").expect("static-bearer app id")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalGatewayAction {
    pub app_slug: String,
    pub action_slug: String,
    pub display_name: String,
    pub description: String,
    #[serde(default = "default_post")]
    pub method: String,
    pub path_template: String,
    pub input_schema: Value,
    #[serde(default)]
    pub read_only: bool,
}

fn default_post() -> String {
    "POST".to_owned()
}

impl ExternalGatewayAction {
    pub fn validate(&self) -> AppResult<()> {
        if self.app_slug.trim().is_empty()
            || self.app_slug.len() > 64
            || self.display_name.trim().is_empty()
            || self.display_name.len() > 160
            || self.description.len() > 1024
        {
            return Err(AppError::BadRequest(
                "Invalid external gateway action metadata".into(),
            ));
        }
        TypeName::parse(&self.action_slug).map_err(|_| {
            AppError::BadRequest("Invalid external gateway action operation slug".into())
        })?;
        let method = HttpMethodPolicy::parse(&self.method)
            .map_err(|_| AppError::BadRequest("Invalid external gateway HTTP method".into()))?;
        // A gateway's `read_only` label skips approval, so it is accepted only where the method
        // itself cannot change anything (src AGENTS.md, "Check a declared classification").
        if self.read_only && !matches!(method, HttpMethodPolicy::Get | HttpMethodPolicy::Head) {
            return Err(AppError::BadRequest(
                "Only GET and HEAD actions can be classified read-only".into(),
            ));
        }
        crate::application::workflow::http::HttpPath::parse(&self.path_template)?;
        if self.path_template.contains('%')
            || self
                .path_template
                .split('/')
                .any(|seg| matches!(seg, "." | ".."))
        {
            return Err(AppError::BadRequest(
                "External gateway path cannot contain traversal or encoded segments".into(),
            ));
        }
        crate::application::services::tool_schema::compile(&self.input_schema)?;
        if !self.input_schema.is_object() {
            return Err(AppError::BadRequest(
                "External gateway action input_schema must be a JSON Schema object".into(),
            ));
        }
        Ok(())
    }

    pub fn effective_approval_required(&self, admin_auto_approve: bool) -> bool {
        if self.read_only {
            false
        } else {
            !admin_auto_approve
        }
    }

    /// Builds an executable `http.request`-compatible JSON Schema that pins the exact HTTP method
    /// and path template while validating the action's typed payload under `body`.
    pub fn compiled_http_input_schema(&self) -> AppResult<Value> {
        self.validate()?;
        let method = HttpMethodPolicy::parse(&self.method)
            .map_err(|_| AppError::BadRequest("Invalid external gateway HTTP method".into()))?;
        let mut required = vec!["method", "path"];
        if method.is_mutating() {
            required.push("body");
        }
        let schema = json!({
            "type": "object",
            "properties": {
                "method": { "type": "string", "enum": [method.as_str()] },
                "path": { "type": "string", "enum": [self.path_template] },
                "headers": { "type": "object" },
                "body": self.input_schema,
            },
            "required": required,
            "additionalProperties": false,
        });
        crate::application::services::tool_schema::compile(&schema)?;
        Ok(schema)
    }
}

#[derive(Debug, Clone)]
pub struct GatewayActionImport {
    pub action: ExternalGatewayAction,
    /// Ignored unless explicitly set to `true` by an admin; non-read actions default to approval.
    pub admin_auto_approve: bool,
}

/// Persisted company-scoped gateway connection plus its vault account and confirmed use grant.
#[derive(Debug, Clone)]
pub(crate) struct ConnectedExternalGateway {
    pub connection: HttpConnection,
    #[cfg_attr(not(test), allow(dead_code))]
    pub account: ConnectedAccount,
    #[cfg_attr(not(test), allow(dead_code))]
    pub grant: UseGrant,
}

#[derive(Debug, Clone, Deserialize)]
struct GatewayDiscoveryResponse {
    #[serde(default)]
    apps: Vec<DiscoveredGatewayApp>,
}

#[derive(Debug, Clone, Deserialize)]
struct DiscoveredGatewayApp {
    slug: String,
    display_name: String,
    description: String,
    #[serde(default = "default_gateway_category")]
    category: String,
    #[serde(default)]
    actions: Vec<ExternalGatewayAction>,
}

fn default_gateway_category() -> String {
    "gateway".to_owned()
}

/// Validates and returns the pinned public HTTPS origin for an external connector gateway.
pub(crate) fn pinned_gateway_origin(
    gateway: ExternalGatewayKind,
    custom_origin: Option<&str>,
) -> AppResult<HttpOrigin> {
    let raw = match (gateway.default_origin(), custom_origin) {
        (Some(default), None) => default,
        (_, Some(custom)) => custom,
        (None, None) => {
            return Err(AppError::BadRequest(
                "Action Gateway requires an explicit HTTPS origin".into(),
            ));
        }
    };
    validate_https_public_origin(raw).map_err(|_| {
        AppError::BadRequest("External gateway origin must be a public HTTPS URL".into())
    })?;
    HttpOrigin::parse(raw)
}

/// Thin BYOK external connector gateway adapter implementing [`CatalogSource`] and
/// company-scoped vault-backed connection / action import / revocation through
/// [`HttpConnections`], [`IntegrationGateway`], and [`IntegrationBindings`].
#[derive(Clone)]
pub(crate) struct ExternalConnectorGateway {
    gateway: ExternalGatewayKind,
    origin: HttpOrigin,
    policy: HttpDestinationPolicy,
    api_key: Option<SecretString>,
    connections: Arc<dyn HttpConnections>,
    vault_gateway: Arc<dyn IntegrationGateway>,
    bindings: Arc<dyn IntegrationBindings>,
    #[cfg(test)]
    scripted_transport_origin: Option<HttpOrigin>,
}

impl ExternalConnectorGateway {
    pub(crate) fn new(
        gateway: ExternalGatewayKind,
        custom_origin: Option<&str>,
        policy: HttpDestinationPolicy,
        api_key: Option<SecretString>,
        connections: Arc<dyn HttpConnections>,
        vault_gateway: Arc<dyn IntegrationGateway>,
        bindings: Arc<dyn IntegrationBindings>,
    ) -> AppResult<Self> {
        let origin = pinned_gateway_origin(gateway, custom_origin)?;
        Ok(Self {
            gateway,
            origin,
            policy,
            api_key,
            connections,
            vault_gateway,
            bindings,
            #[cfg(test)]
            scripted_transport_origin: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn for_loopback_test(
        gateway: ExternalGatewayKind,
        custom_public_origin: Option<&str>,
        loopback_transport_url: String,
        api_key: Option<SecretString>,
        connections: Arc<dyn HttpConnections>,
        vault_gateway: Arc<dyn IntegrationGateway>,
        bindings: Arc<dyn IntegrationBindings>,
    ) -> AppResult<Self> {
        let origin = pinned_gateway_origin(gateway, custom_public_origin)?;
        let parsed = url::Url::parse(&loopback_transport_url)
            .map_err(|_| AppError::BadRequest("Invalid loopback test URL".into()))?;
        assert_eq!(parsed.scheme(), "http");
        assert_eq!(parsed.host_str(), Some("127.0.0.1"));
        let transport_origin = HttpOrigin::parse(&loopback_transport_url)?;
        let policy = HttpDestinationPolicy::new([loopback_transport_url])?;
        Ok(Self {
            gateway,
            origin,
            policy,
            api_key,
            connections,
            vault_gateway,
            bindings,
            scripted_transport_origin: Some(transport_origin),
        })
    }

    fn discovery_path(&self) -> &'static str {
        match self.gateway {
            ExternalGatewayKind::Composio => "/api/v1/actions",
            ExternalGatewayKind::Pipedream => "/v1/connect/actions",
            ExternalGatewayKind::ActionGateway => "/v1/actions",
        }
    }

    fn auth<'a>(&self, key: &'a SecretString) -> HttpAuthentication<'a> {
        match self.gateway {
            ExternalGatewayKind::Composio => HttpAuthentication::Header("X-API-Key", key),
            ExternalGatewayKind::Pipedream | ExternalGatewayKind::ActionGateway => {
                HttpAuthentication::Bearer(key)
            }
        }
    }

    pub(crate) fn kind(&self) -> ExternalGatewayKind {
        self.gateway
    }

    pub(crate) fn origin(&self) -> &HttpOrigin {
        &self.origin
    }

    pub(crate) fn has_discovery_key(&self) -> bool {
        self.api_key.is_some()
    }

    async fn fetch_discovery_payload(
        &self,
        api_key: &SecretString,
    ) -> IntegrationResult<GatewayDiscoveryResponse> {
        #[cfg(test)]
        let transport_origin = self
            .scripted_transport_origin
            .as_ref()
            .unwrap_or(&self.origin);
        #[cfg(not(test))]
        let transport_origin = &self.origin;

        let client = guarded_http::client(&self.policy, transport_origin)
            .await
            .map_err(|_| IntegrationError::Unavailable)?;
        let req = HttpRequest::parse(&json!({
            "method": "GET",
            "path": self.discovery_path(),
        }))
        .map_err(|_| IntegrationError::Invalid)?;
        let reply =
            guarded_http::send_authenticated(&client, transport_origin, self.auth(api_key), req)
                .await
                .map_err(|_| IntegrationError::Unavailable)?;
        let body = reply
            .get("body")
            .cloned()
            .ok_or(IntegrationError::Invalid)?;
        serde_json::from_value(body).map_err(|_| IntegrationError::Invalid)
    }

    /// Discovers raw validated actions from the configured external gateway using either a
    /// caller-supplied BYOK discovery key or the deployment-configured discovery key.
    pub(crate) async fn discover_raw_actions(
        &self,
        api_key_override: Option<&SecretString>,
    ) -> IntegrationResult<Vec<ExternalGatewayAction>> {
        let Some(api_key) = api_key_override.or(self.api_key.as_ref()) else {
            return Ok(Vec::new());
        };
        let parsed = self.fetch_discovery_payload(api_key).await?;
        let mut actions = Vec::new();
        for app in parsed.apps {
            let slug = app.slug.trim();
            if slug.is_empty() || slug.len() > 64 {
                continue;
            }
            for action in app.actions {
                if action.validate().is_ok() {
                    actions.push(action);
                }
            }
        }
        Ok(actions)
    }

    /// Discovers apps and actions from the configured external gateway using `guarded_http`.
    /// Returns an empty list when no gateway API key is configured (zero vendor lock-in).
    pub(crate) async fn discover_actions(&self) -> IntegrationResult<Vec<CatalogEntry>> {
        let Some(api_key) = &self.api_key else {
            return Ok(Vec::new());
        };
        let parsed = self.fetch_discovery_payload(api_key).await?;
        let mut entries = Vec::with_capacity(parsed.apps.len());
        for app in parsed.apps {
            let slug = app.slug.trim();
            if slug.is_empty() || slug.len() > 64 {
                continue;
            }
            let mut capabilities = Vec::new();
            let mut operations = Vec::new();
            for action in app.actions {
                if action.validate().is_err() {
                    continue;
                }
                capabilities.push(action.action_slug.clone());
                operations.push(CatalogCapabilityPreview {
                    name: action.action_slug.clone(),
                    description: action.description.clone(),
                    method: Some(action.method.to_ascii_uppercase()),
                    read_only: action.read_only,
                    requires_approval_default: action.effective_approval_required(false),
                });
            }
            let entry = CatalogEntry {
                source_kind: CatalogSourceKind::ExternalGateway {
                    gateway: self.gateway,
                },
                entry_id: format!("gateway:{}:{slug}", self.gateway.as_str()),
                display_name: app.display_name.trim().to_owned(),
                description: app.description.trim().to_owned(),
                category: app.category.trim().to_ascii_lowercase(),
                auth_modes: vec![CatalogAuthMode::GatewayManaged {
                    gateway: self.gateway,
                }],
                capabilities,
                verified_origin: self.origin.as_str().to_owned(),
                install_preview: CatalogInstallPreview {
                    connection_kind: CatalogConnectionKind::ExternalGateway,
                    pinned_origins: vec![self.origin.as_str().to_owned()],
                    requires_tool_review: true,
                    default_enabled: false,
                    operations,
                },
            };
            if entry.validate().is_ok() {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    /// Connects a company-scoped BYOK external gateway account through `LocalIntegrationGateway`:
    /// 1. Saves the gateway API key in the encrypted vault under a per-company key, replacing an
    ///    earlier attempt's value (`static-api-key` for Composio `X-API-Key`, `static-bearer` for
    ///    Pipedream / Action Gateway `Bearer`).
    /// 2. Creates a pinned `workflow_http_connections` row with `bearer: false` (no raw connection bearer).
    /// 3. Proposes and confirms an explicit `IntegrationBindings` grant binding the vault account
    ///    to the company connection so all dispatches route through `LocalIntegrationGateway`.
    pub(crate) async fn connect_company_gateway(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        owner: VerifiedOwner,
        unit: Option<DepartmentId>,
        slug: HttpConnectionSlug,
        api_key: SecretString,
    ) -> AppResult<ConnectedExternalGateway> {
        let app = gateway_vault_app(self.gateway);
        // Keyed per company: the same administrator may connect the same gateway slug in two
        // companies (fix-review 3.6).
        let account_key = AccountKey::parse(format!(
            "gateway-{}-{}-{}",
            company.as_uuid().simple(),
            self.gateway.as_str(),
            slug.as_str()
        ))?;
        let metadata = AccountMetadata::new(
            format!("{} ({})", self.gateway.display_name(), slug.as_str()),
            Some(format!("Pinned origin: {}", self.origin.as_str())),
        )?;
        // Saved by key, so a reconnect after Disable, or a retry after the connection step below
        // failed, reuses the account this connect created instead of failing on its key.
        let account = crate::application::integrations::save_static_account_by_key(
            &*self.vault_gateway,
            &owner,
            StaticAccountInput {
                app: app.clone(),
                key: account_key,
                metadata,
                value: api_key,
            },
        )
        .await?;
        let created = self
            .connections
            .create_http(
                company,
                actor,
                unit,
                HttpConnectionWrite {
                    slug: slug.clone(),
                    origin: self.origin.clone(),
                    bearer: false,
                },
            )
            .await?;
        let proposal = self
            .bindings
            .propose(
                actor.user_id(),
                ProposeBinding {
                    company: company.as_uuid(),
                    connection: created.id,
                    kind: BindingKind::Http,
                    app,
                    expected_revision: created.revision,
                },
            )
            .await?;
        let grant = self
            .bindings
            .confirm(
                owner,
                proposal.id,
                account.id,
                account.authorization_revision,
            )
            .await?;
        let bound_connection = self
            .connections
            .list_http(company, actor)
            .await?
            .into_iter()
            .find(|c| c.id == created.id)
            .ok_or_else(|| AppError::NotFound("Connected gateway connection not found".into()))?;
        tracing::info!(
            event = "credential.grant.changed",
            company_id = %company.as_uuid(),
            actor_user_id = %actor.user_id(),
            gateway = self.gateway.as_str(),
            connection_id = %bound_connection.id,
            connection_slug = bound_connection.slug.as_str(),
            grant_id = %grant.id.as_uuid(),
            "Connected external connector gateway via LocalIntegrationGateway"
        );
        Ok(ConnectedExternalGateway {
            connection: bound_connection,
            account,
            grant,
        })
    }

    /// Imports admin-selected gateway actions as executable `workflow_http_operations` on the
    /// company's gateway connection. Any non-read action defaults to `approval_required = true`
    /// unless `admin_auto_approve` is explicitly `true`.
    pub(crate) async fn import_selected_actions(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        mut connection: HttpConnection,
        selections: &[GatewayActionImport],
    ) -> AppResult<HttpConnection> {
        if selections.len() > MAX_GATEWAY_ACTIONS_PER_IMPORT {
            return Err(AppError::BadRequest(
                "External gateway action import exceeds 64-operation limit".into(),
            ));
        }
        if connection.origin.as_str() != self.origin.as_str() {
            return Err(AppError::Forbidden(
                "Gateway connection origin does not match configured gateway".into(),
            ));
        }
        for selection in selections {
            let compiled_schema = selection.action.compiled_http_input_schema()?;
            let name = TypeName::parse(&selection.action.action_slug).map_err(|_| {
                AppError::BadRequest("Invalid external gateway operation slug".into())
            })?;
            let approval_required = selection
                .action
                .effective_approval_required(selection.admin_auto_approve);
            let op = HttpOperation::new(
                company,
                name,
                compiled_schema,
                json!(true),
                if selection.action.read_only {
                    ActionEffect::Read
                } else {
                    ActionEffect::Write
                },
                1,
                approval_required,
            )
            .map_err(|_| IntegrationError::Invalid)?;
            connection = self
                .connections
                .register_http_operation(company, actor, connection.id, connection.revision, op)
                .await?;
        }
        Ok(connection)
    }

    /// Fail-closed gateway removal: verifies origin ownership, disables the connection FIRST,
    /// revokes the company binding's vault use grant(s) through the custody module, and revokes
    /// every imported operation so subsequent dispatches fail closed even if a later cleanup step
    /// is interrupted. Callable by any company administrator.
    pub(crate) async fn disable_and_revoke_gateway(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        mut connection: HttpConnection,
        imported_operations: &[TypeName],
    ) -> AppResult<HttpConnection> {
        if connection.origin.as_str() != self.origin.as_str() {
            return Err(AppError::Forbidden(
                "Gateway connection origin does not match configured gateway".into(),
            ));
        }
        // Fail closed immediately: disable the connection before revoking grants and operations.
        connection = self
            .connections
            .set_http_enabled(company, actor, connection.id, connection.revision, false)
            .await?;
        let revoked_grants = self
            .bindings
            .revoke_company_binding_grants(
                company.as_uuid(),
                actor.user_id(),
                crate::application::use_cases::integration_binding::BindingTarget {
                    company: company.as_uuid(),
                    connection: connection.id,
                    kind: BindingKind::Http,
                },
            )
            .await?;
        for name in imported_operations {
            connection = self
                .connections
                .revoke_http_operation(
                    company,
                    actor,
                    connection.id,
                    connection.revision,
                    name.clone(),
                )
                .await?;
        }
        tracing::info!(
            event = "credential.grant.changed",
            company_id = %company.as_uuid(),
            actor_user_id = %actor.user_id(),
            gateway = self.gateway.as_str(),
            connection_id = %connection.id,
            connection_slug = connection.slug.as_str(),
            revoked_grants,
            "Disabled external connector gateway, revoked vault grants, and revoked all imported operations"
        );
        Ok(connection)
    }
}

#[async_trait]
impl CatalogSource for ExternalConnectorGateway {
    fn source_kind(&self) -> CatalogSourceKind {
        CatalogSourceKind::ExternalGateway {
            gateway: self.gateway,
        }
    }

    async fn list_entries(&self) -> IntegrationResult<Vec<CatalogEntry>> {
        self.discover_actions().await
    }
}
