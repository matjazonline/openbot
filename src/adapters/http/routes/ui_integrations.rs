//! Unified `/ui/integrations` searchable SaaS/MCP catalog, connection governance, and
//! OpenAPI 3.x / GraphQL tool import wizard routes.
//!
//! - `GET /ui/integrations` — full workspace page scoped strictly to a company the signed-in user
//!   belongs to. Plain members see the searchable catalog and only their own personal vault
//!   accounts; company managers also see company HTTP/MCP connections, per-operation approval
//!   toggles, and the OpenAPI/GraphQL import wizard.
//! - `GET /ui/integrations/catalog` — HTMX partial fragment filtering catalog entries by `?q=...`
//!   and `?category=...`.
//! - `POST /ui/integrations/static-connect` — saves a static API key or Bearer token directly into
//!   the signed-in user's encrypted personal vault with verified public HTTPS origin pinning and
//!   zero secret reflection.
//! - `POST /ui/integrations/http-connections/{connection_id}/operations/{operation_slug}/approval`
//!   — manager-only toggle switching an imported operation between Auto-allow and Require approval.
//! - `POST /ui/integrations/spec/preview` — manager-only OpenAPI / GraphQL preview (raw pasted
//!   spec or SSRF-safe public HTTPS URL fetch via [`GuardedSpecFetcher`]).
//! - `POST /ui/integrations/spec/commit` — manager-only verified commit creating or updating a
//!   company HTTP connection and persisting selected operations via [`HttpConnectionOperations`].

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::{
    Router,
    extract::{DefaultBodyLimit, FromRequestParts, Path, Query},
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::Form;
use secrecy::SecretString;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    adapters::{
        http::{
            app_state::AppState,
            auth::{AuthError, AuthenticatedUser},
            pages::{
                HttpConnectionSummary, IntegrationsCatalogPage, SpecImportPreviewView,
                catalog_results_fragment, integrations_catalog_page, spec_import_error_fragment,
                spec_import_preview_fragment,
            },
        },
        integrations::{owner::verified_owner, spec_import::GuardedSpecFetcher},
    },
    app_error::{AppError, AppResult},
    application::{
        integrations::{
            IntegrationGateway, StaticAccountInput,
            catalog::{
                CatalogQuery, CatalogService, CatalogSourceKind,
                mcp_directory::validate_https_public_origin,
            },
            manifests::{ConnectorAuthKind, builtin_manifests},
            spec_import::{MAX_SPEC_IMPORT_BYTES, ParsedSpecPreview, SpecFormat},
        },
        workflow::{
            WorkflowActor,
            http::{HttpConnectionWrite, HttpOrigin},
        },
    },
    domain::{
        entities::{
            company::CompanyAccess,
            value_objects::{EmailAddress, HttpConnectionSlug},
        },
        integrations::{AccountKey, AccountMetadata, AppId, IntegrationError, PageRequest},
        workflow::CompanyId,
    },
    infra::{config::AppConfig, workflow::WorkflowServices},
    use_cases::{company::CompanyUseCases, mcp::McpUseCases, user::UserUseCases},
};

use super::ui::{load_account, load_managed_company, load_readable_company, workspace_user};

#[cfg(test)]
#[path = "ui_integrations_tests.rs"]
mod tests;

/// Every mutating browser route mounted by `/ui/integrations`, verified by the router-level
/// `browser_security` CSRF test.
#[cfg(test)]
pub(super) const WRITE_ROUTES: &[&str] = &[
    "/ui/integrations/static-connect",
    "/ui/integrations/http-connections/{connection_id}/operations/{operation_slug}/approval",
    "/ui/integrations/spec/preview",
    "/ui/integrations/spec/commit",
];

const STANDARD_BODY_LIMIT: usize = 64 * 1024;
const SPEC_BODY_LIMIT: usize = MAX_SPEC_IMPORT_BYTES + 65_536;

pub fn router() -> Router<AppState> {
    let standard = Router::new()
        .route("/ui/integrations", get(integrations_page))
        .route("/ui/integrations/catalog", get(catalog_fragment))
        .route("/ui/integrations/static-connect", post(static_connect))
        .route(
            "/ui/integrations/http-connections/{connection_id}/operations/{operation_slug}/approval",
            post(toggle_operation_approval),
        )
        .layer(DefaultBodyLimit::max(STANDARD_BODY_LIMIT));

    let spec = Router::new()
        .route("/ui/integrations/spec/preview", post(spec_preview))
        .route("/ui/integrations/spec/commit", post(spec_commit))
        .layer(DefaultBodyLimit::max(SPEC_BODY_LIMIT));

    standard.merge(spec)
}

struct IntegrationsWorkspace {
    config: Arc<AppConfig>,
    user_use_cases: Arc<UserUseCases>,
    company_use_cases: Arc<CompanyUseCases>,
    mcp_use_cases: Arc<McpUseCases>,
    workflow: Arc<WorkflowServices>,
    integrations: Arc<dyn IntegrationGateway>,
    catalog: Arc<CatalogService>,
    spec_fetcher: Arc<GuardedSpecFetcher>,
    user: AuthenticatedUser,
}

impl FromRequestParts<AppState> for IntegrationsWorkspace {
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;
        Ok(Self {
            config: state.config.clone(),
            user_use_cases: state.user_use_cases.clone(),
            company_use_cases: state.company_use_cases.clone(),
            mcp_use_cases: state.mcp_use_cases.clone(),
            workflow: state.workflow.clone(),
            integrations: state.integrations.clone(),
            catalog: state.integration_catalog.clone(),
            spec_fetcher: state.spec_fetcher.clone(),
            user,
        })
    }
}

#[derive(Debug, Default, Deserialize)]
struct CatalogPageQuery {
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    company_id: Option<Uuid>,
    #[serde(default)]
    q: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

async fn integrations_page(
    workspace: IntegrationsWorkspace,
    Query(query): Query<CatalogPageQuery>,
) -> AppResult<Response> {
    let account = load_account(&workspace.user_use_cases, workspace.user.id).await?;
    let email = EmailAddress::from(account.email.as_str());
    let viewer = workspace_user(&account, &email, &workspace.config);

    let (companies, access) = load_readable_company(
        &workspace.company_use_cases,
        workspace.user.id,
        query.company_id,
    )
    .await?;
    let Some(access) = access else {
        return Ok(no_store_html(
            StatusCode::OK,
            crate::adapters::http::pages::mailbox_no_company_page(&viewer),
        ));
    };
    let can_manage = access.membership.administers_company();
    let viewer = viewer.with_company_access(&access);
    let company = access.company;

    let entries = query_catalog(&workspace.catalog, &query.q, &query.category).await?;
    let connectable_apps = workspace.integrations.connectable_apps().await?;
    let owner = verified_owner(&workspace.user);
    let personal_page = workspace
        .integrations
        .list_accounts(&owner, PageRequest::new(None, 50)?)
        .await?;

    let (http_connections, mcp_connections) = if can_manage {
        load_company_connections(&workspace, company.id).await?
    } else {
        (Vec::new(), Vec::new())
    };

    let notice_text = query.notice.as_deref().and_then(notice_message);
    let error_text = query.error.as_deref().and_then(error_message);

    let html = integrations_catalog_page(&IntegrationsCatalogPage {
        user: &viewer,
        companies: &companies,
        company: &company,
        can_manage,
        query: query.q.trim(),
        category: query.category.trim(),
        entries: &entries,
        connectable_apps: &connectable_apps,
        personal_accounts: &personal_page.accounts,
        http_connections: &http_connections,
        mcp_connections: &mcp_connections,
        notice: notice_text,
        error: error_text,
    });
    Ok(no_store_html(StatusCode::OK, html))
}

async fn catalog_fragment(
    workspace: IntegrationsWorkspace,
    Query(query): Query<CatalogPageQuery>,
) -> AppResult<Response> {
    let (_, access) = load_readable_company(
        &workspace.company_use_cases,
        workspace.user.id,
        query.company_id,
    )
    .await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let entries = query_catalog(&workspace.catalog, &query.q, &query.category).await?;
    let connectable_apps = workspace.integrations.connectable_apps().await?;
    let html = catalog_results_fragment(
        company.id,
        query.category.trim(),
        &entries,
        &connectable_apps,
    );
    Ok(no_store_html(StatusCode::OK, html))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StaticConnectForm {
    company_id: Uuid,
    app: String,
    destination: String,
    key: String,
    label: String,
    value: SecretString,
}

async fn static_connect(
    workspace: IntegrationsWorkspace,
    Form(form): Form<StaticConnectForm>,
) -> AppResult<Response> {
    let (_, access) = load_readable_company(
        &workspace.company_use_cases,
        workspace.user.id,
        Some(form.company_id),
    )
    .await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };

    let pinned = validate_https_public_origin(&form.destination)
        .map_err(|_| AppError::BadRequest("Destination must be a public HTTPS origin".into()))?;
    let pinned_origin = pinned.as_str().trim_end_matches('/');
    validate_static_connect_app(form.app.trim(), pinned_origin)?;
    let input = StaticAccountInput {
        key: AccountKey::parse(form.key)?,
        app: AppId::parse(form.app.trim())?,
        metadata: AccountMetadata::new(
            form.label,
            Some(format!("Pinned origin: {pinned_origin}")),
        )?,
        value: form.value,
    };
    let owner = verified_owner(&workspace.user);
    workspace
        .integrations
        .create_static_account(&owner, input)
        .await?;

    Ok(no_store_redirect(&format!(
        "/ui/integrations?company_id={}&notice=static_saved",
        company.id
    )))
}

#[derive(Deserialize)]
struct OperationApprovalPath {
    connection_id: Uuid,
    operation_slug: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OperationApprovalForm {
    company_id: Uuid,
    expected_revision: i64,
    requires_approval: bool,
}

async fn toggle_operation_approval(
    workspace: IntegrationsWorkspace,
    Path(path): Path<OperationApprovalPath>,
    Form(form): Form<OperationApprovalForm>,
) -> AppResult<Response> {
    let (_, access) = load_managed_company(
        &workspace.company_use_cases,
        workspace.user.id,
        Some(form.company_id),
    )
    .await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    let company_id = CompanyId::new(company.id);

    let mut ops = workspace
        .workflow
        .http_connection_operations()
        .list_spec_operations(company_id, actor, path.connection_id)
        .await?;
    let target = ops
        .iter_mut()
        .find(|op| op.operation_slug.as_str() == path.operation_slug)
        .ok_or_else(|| AppError::NotFound("Operation not found".into()))?;
    target.requires_approval = form.requires_approval;
    let updated = target.clone();

    workspace
        .workflow
        .http_connection_operations()
        .import_spec_operations(
            company_id,
            actor,
            path.connection_id,
            form.expected_revision,
            &[updated],
        )
        .await?;

    Ok(no_store_redirect(&format!(
        "/ui/integrations?company_id={}&notice=approval_updated",
        company.id
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecPreviewForm {
    company_id: Uuid,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    connection_id: Option<Uuid>,
    #[serde(default)]
    new_connection_slug: String,
    #[serde(default)]
    approved_origin: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    graphql_path: String,
    #[serde(default)]
    spec_url: String,
    #[serde(default)]
    spec_text: String,
}

async fn spec_preview(
    workspace: IntegrationsWorkspace,
    Form(form): Form<SpecPreviewForm>,
) -> AppResult<Response> {
    let (_, access) = load_managed_company(
        &workspace.company_use_cases,
        workspace.user.id,
        Some(form.company_id),
    )
    .await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    let company_id = CompanyId::new(company.id);

    let (pinned_origin, expected_revision) = match resolve_spec_target_origin(
        &workspace,
        company_id,
        actor,
        form.connection_id,
        &form.approved_origin,
    )
    .await
    {
        Ok(resolved) => resolved,
        Err(
            AppError::BadRequest(msg)
            | AppError::Forbidden(msg)
            | AppError::NotFound(msg)
            | AppError::ServiceUnavailable(msg),
        ) => {
            // Return 200 OK with inline alert fragment so HTMX 2.0.4 swaps it into
            // `#spec-import-preview` and displays actionable feedback without leaking DB errors.
            return Ok(no_store_html(
                StatusCode::OK,
                spec_import_error_fragment(&msg),
            ));
        }
        Err(other) => return Err(other),
    };

    let format_hint = match parse_format_hint(&form.format) {
        Ok(hint) => hint,
        Err(AppError::BadRequest(msg)) => {
            return Ok(no_store_html(
                StatusCode::OK,
                spec_import_error_fragment(&msg),
            ));
        }
        Err(other) => return Err(other),
    };

    let (preview, spec_digest) = match fetch_and_parse_with_digest(
        &workspace.spec_fetcher,
        &form.spec_url,
        &form.spec_text,
        format_hint,
        &pinned_origin,
        &form.graphql_path,
    )
    .await
    {
        Ok(result) => result,
        Err(
            AppError::BadRequest(msg)
            | AppError::Forbidden(msg)
            | AppError::NotFound(msg)
            | AppError::ServiceUnavailable(msg),
        ) => {
            return Ok(no_store_html(
                StatusCode::OK,
                spec_import_error_fragment(&msg),
            ));
        }
        Err(other) => return Err(other),
    };

    let html = spec_import_preview_fragment(&SpecImportPreviewView {
        company_id: company.id,
        connection_id: form.connection_id,
        expected_revision,
        new_connection_slug: form.new_connection_slug.trim(),
        approved_origin: &pinned_origin,
        format_value: form.format.trim(),
        graphql_path: form.graphql_path.trim(),
        spec_url: form.spec_url.trim(),
        spec_text: &form.spec_text,
        spec_digest: &spec_digest,
        preview: &preview,
    });
    Ok(no_store_html(StatusCode::OK, html))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecCommitForm {
    company_id: Uuid,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    connection_id: Option<Uuid>,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    expected_revision: Option<i64>,
    #[serde(default)]
    new_connection_slug: String,
    #[serde(default)]
    approved_origin: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    graphql_path: String,
    #[serde(default)]
    spec_url: String,
    #[serde(default)]
    spec_text: String,
    #[serde(default)]
    spec_digest: String,
    #[serde(default)]
    selected_slugs: Vec<String>,
}

async fn spec_commit(
    workspace: IntegrationsWorkspace,
    Form(form): Form<SpecCommitForm>,
) -> AppResult<Response> {
    let (_, access) = load_managed_company(
        &workspace.company_use_cases,
        workspace.user.id,
        Some(form.company_id),
    )
    .await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    let company_id = CompanyId::new(company.id);

    let selected_set: BTreeSet<&str> = form
        .selected_slugs
        .iter()
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .collect();
    if selected_set.is_empty() {
        return Err(AppError::BadRequest(
            "Select at least one operation to import".into(),
        ));
    }

    let expected_digest = form.spec_digest.trim();
    if expected_digest.len() != 64
        || !expected_digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(AppError::BadRequest(
            "Missing or invalid preview digest; please preview the specification before committing"
                .into(),
        ));
    }

    let (pinned_origin, existing_revision) = resolve_spec_target_origin(
        &workspace,
        company_id,
        actor,
        form.connection_id,
        &form.approved_origin,
    )
    .await?;

    let format_hint = parse_format_hint(&form.format)?;
    let (preview, actual_digest) = fetch_and_parse_with_digest(
        &workspace.spec_fetcher,
        &form.spec_url,
        &form.spec_text,
        format_hint,
        &pinned_origin,
        &form.graphql_path,
    )
    .await?;
    if actual_digest != expected_digest {
        return Err(AppError::Conflict(
            "Specification content changed since preview; please preview again before importing"
                .into(),
        ));
    }

    let chosen: Vec<_> = preview
        .operations
        .into_iter()
        .filter(|op| selected_set.contains(op.operation_slug.as_str()))
        .collect();
    if chosen.is_empty() {
        return Err(AppError::BadRequest(
            "None of the selected operations matched the verified specification".into(),
        ));
    }

    let operations = workspace.workflow.http_connection_operations();
    if let Some(connection_id) = form.connection_id {
        let revision = form
            .expected_revision
            .or(existing_revision)
            .ok_or_else(|| AppError::BadRequest("Missing connection revision".into()))?;
        operations
            .import_spec_operations(company_id, actor, connection_id, revision, &chosen)
            .await?;
    } else {
        // One transaction: a refused import leaves no connection behind (finding 02 #8).
        let slug = HttpConnectionSlug::parse(&form.new_connection_slug)
            .map_err(|e| AppError::BadRequest(format!("Invalid connection slug: {e}")))?;
        let origin = HttpOrigin::parse(&pinned_origin)?;
        operations
            .create_http_with_operations(
                company_id,
                actor,
                HttpConnectionWrite {
                    slug,
                    origin,
                    bearer: true,
                },
                &chosen,
            )
            .await?;
    }

    Ok(no_store_redirect(&format!(
        "/ui/integrations?company_id={}&notice=spec_imported",
        company.id
    )))
}

async fn resolve_spec_target_origin(
    workspace: &IntegrationsWorkspace,
    company_id: CompanyId,
    actor: WorkflowActor,
    connection_id: Option<Uuid>,
    raw_origin: &str,
) -> AppResult<(String, Option<i64>)> {
    if let Some(conn_id) = connection_id {
        let connections = workspace
            .workflow
            .http_connections()
            .list_http(company_id, actor)
            .await?;
        let conn = connections
            .into_iter()
            .find(|c| c.id == conn_id)
            .ok_or_else(|| AppError::NotFound("HTTP connection not found".into()))?;
        Ok((conn.origin.as_str().to_string(), Some(conn.revision)))
    } else {
        let trimmed = raw_origin.trim();
        let dest = validate_https_public_origin(trimmed).map_err(|_| {
            AppError::BadRequest("Pinned origin must be a valid public HTTPS origin".into())
        })?;
        let origin = HttpOrigin::parse(dest.as_str().trim_end_matches('/'))?;
        Ok((origin.as_str().to_string(), None))
    }
}

fn validate_static_connect_app(app: &str, pinned_origin: &str) -> AppResult<()> {
    if matches!(app, "static-bearer" | "static-api-key") {
        return Ok(());
    }
    let manifests = builtin_manifests()
        .map_err(|_| AppError::Internal("Built-in connector manifests unavailable".into()))?;
    let Some(manifest) = manifests.iter().find(|m| m.id == app) else {
        return Err(AppError::BadRequest(
            "Unsupported static authentication app".into(),
        ));
    };
    if !matches!(
        manifest.auth_kind,
        ConnectorAuthKind::ApiKeyHeader { .. }
            | ConnectorAuthKind::BearerToken
            | ConnectorAuthKind::BasicAuth
    ) {
        return Err(AppError::BadRequest(
            "Selected connector requires OAuth authorization rather than a static secret".into(),
        ));
    }
    let origin_allowed = manifest
        .allowed_origins
        .iter()
        .any(|allowed| allowed.trim_end_matches('/') == pinned_origin);
    if !origin_allowed {
        return Err(AppError::BadRequest(
            "Destination origin does not match the registered connector's allowed origins".into(),
        ));
    }
    Ok(())
}

async fn fetch_and_parse_with_digest(
    fetcher: &GuardedSpecFetcher,
    spec_url: &str,
    spec_text: &str,
    format_hint: Option<SpecFormat>,
    pinned_origin: &str,
    graphql_path: &str,
) -> AppResult<(ParsedSpecPreview, String)> {
    let url_trimmed = spec_url.trim();
    let default_graphql_path = Some(graphql_path.trim()).filter(|s| !s.is_empty());
    let raw_bytes: Vec<u8> = if !url_trimmed.is_empty() {
        fetcher.fetch_bytes(url_trimmed).await?
    } else if !spec_text.trim().is_empty() {
        spec_text.as_bytes().to_vec()
    } else {
        return Err(AppError::BadRequest(
            "Provide either a public HTTPS specification URL or paste a specification body".into(),
        ));
    };
    let digest = format!("{:x}", Sha256::digest(&raw_bytes));
    let preview = crate::application::workflow::http::parse_spec_for_connection(
        &raw_bytes,
        format_hint,
        pinned_origin,
        default_graphql_path,
    )?;
    Ok((preview, digest))
}

fn parse_format_hint(raw: &str) -> AppResult<Option<SpecFormat>> {
    match raw.trim() {
        "" | "auto" | "openapi" => Ok(None),
        "openapi_json" => Ok(Some(SpecFormat::OpenApiJson)),
        "openapi_yaml" => Ok(Some(SpecFormat::OpenApiYaml)),
        "graphql_sdl" => Ok(Some(SpecFormat::GraphQlSdl)),
        "graphql_introspection" => Ok(Some(SpecFormat::GraphQlIntrospectionJson)),
        _ => Err(AppError::BadRequest(
            "Unsupported specification format".into(),
        )),
    }
}

async fn query_catalog(
    catalog: &CatalogService,
    q: &str,
    category: &str,
) -> AppResult<Vec<crate::application::integrations::catalog::CatalogEntry>> {
    let trimmed_cat = category.trim();
    if trimmed_cat.eq_ignore_ascii_case("custom") {
        return Ok(Vec::new());
    }
    let source_kind = if trimmed_cat.eq_ignore_ascii_case("mcp") {
        Some(CatalogSourceKind::McpDirectory)
    } else {
        None
    };
    let category_filter = if trimmed_cat.is_empty() || trimmed_cat.eq_ignore_ascii_case("mcp") {
        None
    } else {
        Some(trimmed_cat.to_string())
    };
    let search = Some(q.trim().to_string()).filter(|s| !s.is_empty());
    catalog
        .search(&CatalogQuery {
            search,
            category: category_filter,
            source_kind,
            limit: Some(100),
        })
        .await
        .map_err(|err| match err {
            IntegrationError::Invalid => AppError::BadRequest("Invalid catalog query".into()),
            other => other.into(),
        })
}

async fn load_company_connections(
    workspace: &IntegrationsWorkspace,
    company_id: Uuid,
) -> AppResult<(
    Vec<HttpConnectionSummary>,
    Vec<crate::domain::entities::mcp::CompanyMcpConnection>,
)> {
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    let cid = CompanyId::new(company_id);
    let http_conns = workspace
        .workflow
        .http_connections()
        .list_http(cid, actor)
        .await?;
    let mut summaries = Vec::with_capacity(http_conns.len());
    for conn in http_conns {
        let operations = workspace
            .workflow
            .http_connection_operations()
            .list_spec_operations(cid, actor, conn.id)
            .await?;
        summaries.push(HttpConnectionSummary {
            connection: conn,
            operations,
        });
    }
    let mcp_conns = workspace
        .mcp_use_cases
        .list(workspace.user.id, company_id)
        .await?;
    Ok((summaries, mcp_conns))
}

fn notice_message(code: &str) -> Option<&'static str> {
    match code {
        "static_saved" => Some("Credential saved encrypted in your personal vault."),
        "approval_updated" => Some("Operation approval setting updated."),
        "spec_imported" => Some("Selected OpenAPI/GraphQL operations imported."),
        _ => None,
    }
}

fn error_message(code: &str) -> Option<&'static str> {
    match code {
        "invalid_request" => Some("The request could not be completed. Check your inputs."),
        _ => None,
    }
}

fn no_store_html(status: StatusCode, html: String) -> Response {
    let mut response = (status, Html(html)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

fn no_store_redirect(target: &str) -> Response {
    let mut response = Redirect::to(target).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}
