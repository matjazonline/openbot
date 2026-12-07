//! Authenticated in-chat card landing routes for `ConnectAppCard` (`/ui/profile/vault/connect`,
//! `/ui/profile/vault/connect-sessions/{session_id}`) and `RequestSecretCard`
//! (`/ui/profile/vault/request-secret`), with authoritative binding-proposal verification,
//! run/desk authorization, safe parked-workflow wait resumption, and strict zero-secret-reflection
//! guarantees.

use std::sync::Arc;

use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, FromRequestParts, Path, Query},
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    adapters::{
        http::{
            app_state::AppState,
            auth::{AuthError, AuthenticatedUser},
            pages::{
                VaultConnectConsentPage, VaultRequestSecretPage, vault_connect_consent_page,
                vault_request_secret_page,
            },
        },
        integrations::owner::verified_owner,
    },
    app_error::{AppError, AppResult},
    application::{
        integrations::{
            IntegrationGateway, StaticAccountInput, VerifiedOwner,
            catalog::mcp_directory::validate_https_public_origin,
        },
        use_cases::integration_binding::{BindingProposal, IntegrationBindings},
        workflow::{
            WorkflowActor,
            activation::{ActivationRequest, WorkflowJobId},
            waits::{WorkflowEvent, WorkflowEventCorrelation, WorkflowEventId, WorkflowEventName},
        },
    },
    domain::{
        entities::company::CompanyAccess,
        integrations::{
            AccountId, AccountKey, AccountMetadata, AccountStatus, AppId, AuthorizationRevision,
            IntegrationError, PageRequest,
        },
        workflow::{CompanyId, ExecutionId, RunId},
    },
    infra::workflow::WorkflowServices,
    use_cases::company::CompanyUseCases,
};

use super::ui::load_readable_company;

#[cfg(test)]
#[path = "ui_vault_cards_tests.rs"]
mod tests;

/// Workflow event name emitted when a user grants app access from a `ConnectAppCard`.
pub const INTEGRATION_CONNECTED_EVENT: &str = "integration.connected";
/// Workflow event name emitted when a user saves a protected credential from a `RequestSecretCard`.
pub const INTEGRATION_SECRET_SAVED_EVENT: &str = "integration.secret_saved";

/// Every mutating browser route mounted by `ui_vault_cards`, verified by the router-level
/// `browser_security` CSRF test.
#[cfg(test)]
pub(super) const WRITE_ROUTES: &[&str] = &[
    "/ui/profile/vault/connect/confirm",
    "/ui/profile/vault/request-secret",
];

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/ui/profile/vault/connect", get(connect_consent_page))
        .route(
            "/ui/profile/vault/connect-sessions/{session_id}",
            get(resume_connect_session),
        )
        .route(
            "/ui/profile/vault/connect/confirm",
            post(confirm_connect_and_resume),
        )
        .route(
            "/ui/profile/vault/request-secret",
            get(request_secret_page).post(submit_request_secret),
        )
        .layer(DefaultBodyLimit::max(64 * 1024))
}

struct VaultCardsWorkspace {
    db: PgPool,
    company_use_cases: Arc<CompanyUseCases>,
    integrations: Arc<dyn IntegrationGateway>,
    integration_bindings: Arc<dyn IntegrationBindings>,
    workflow: Arc<WorkflowServices>,
    user: AuthenticatedUser,
}

impl FromRequestParts<AppState> for VaultCardsWorkspace {
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;
        Ok(Self {
            db: state.db.clone(),
            company_use_cases: state.company_use_cases.clone(),
            integrations: state.integrations.clone(),
            integration_bindings: state.integration_bindings.clone(),
            workflow: state.workflow.clone(),
            user,
        })
    }
}

#[derive(Debug, Deserialize)]
struct ConnectConsentQuery {
    company_id: Uuid,
    app: String,
    destination: String,
    #[serde(default)]
    scopes: String,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    proposal_id: Option<Uuid>,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    run_id: Option<Uuid>,
    #[serde(default)]
    correlation: Option<String>,
}

async fn connect_consent_page(
    workspace: VaultCardsWorkspace,
    Query(query): Query<ConnectConsentQuery>,
) -> AppResult<Response> {
    render_connect_consent(&workspace, query, None).await
}

#[derive(sqlx::FromRow)]
struct ConnectCardSessionRow {
    company_id: Uuid,
    app_id: String,
    destination: String,
    scopes: String,
    proposal_id: Option<Uuid>,
    run_id: Option<Uuid>,
    correlation: Option<String>,
}

async fn resume_connect_session(
    workspace: VaultCardsWorkspace,
    Path(session_id): Path<Uuid>,
) -> AppResult<Response> {
    let row = sqlx::query_as::<_, ConnectCardSessionRow>(
        "SELECT company_id, app_id, destination, scopes, proposal_id, run_id, correlation \
         FROM connect_card_sessions \
         WHERE id = $1 AND user_id = $2 AND expires_at > clock_timestamp()",
    )
    .bind(session_id)
    .bind(workspace.user.id)
    .fetch_optional(&workspace.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Connect session not found or expired".into()))?;

    render_connect_consent(
        &workspace,
        ConnectConsentQuery {
            company_id: row.company_id,
            app: row.app_id,
            destination: row.destination,
            scopes: row.scopes,
            proposal_id: row.proposal_id,
            run_id: row.run_id,
            correlation: row.correlation,
        },
        Some(session_id),
    )
    .await
}

async fn render_connect_consent(
    workspace: &VaultCardsWorkspace,
    query: ConnectConsentQuery,
    existing_session: Option<Uuid>,
) -> AppResult<Response> {
    let (_, access) = load_readable_company(
        &workspace.company_use_cases,
        workspace.user.id,
        Some(query.company_id),
    )
    .await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let app_id = AppId::parse(&query.app)?;
    let pinned = validate_https_public_origin(&query.destination)
        .map_err(|_| AppError::BadRequest("Destination must be a public HTTPS origin".into()))?;
    let pinned_origin = pinned.as_str().trim_end_matches('/');
    let owner = verified_owner(&workspace.user);

    // Authoritative proposal verification: never render spoofed company/app/destination
    // alongside a hidden proposal_id targeting another company, app, or origin.
    let verified_proposal = match query.proposal_id {
        Some(proposal_id) => Some(
            verify_proposal_binding(
                &*workspace.integration_bindings,
                &owner,
                proposal_id,
                company.id,
                &app_id,
                pinned_origin,
            )
            .await?,
        ),
        None => None,
    };

    if let Some(run_id) = query.run_id {
        let actor = WorkflowActor::authenticated(workspace.user.id)?;
        workspace
            .workflow
            .authorize_run_event_resume(CompanyId::new(company.id), RunId::new(run_id), actor)
            .await?;
    }

    let connectable = workspace
        .integrations
        .connectable_apps()
        .await?
        .into_iter()
        .any(|c| c.id == app_id);
    let choices = workspace
        .integrations
        .account_choices(&owner, &app_id, PageRequest::new(None, 50)?)
        .await?;
    let ready_accounts: Vec<_> = choices
        .accounts
        .into_iter()
        .filter(|a| a.status == AccountStatus::Ready)
        .collect();

    let (display_company, display_app, display_destination) = match &verified_proposal {
        Some(proposal) => (
            proposal.company_name.as_str(),
            proposal.app.as_str(),
            proposal.destination.as_str().trim_end_matches('/'),
        ),
        None => (company.name.as_str(), app_id.as_str(), pinned_origin),
    };

    let clean_correlation = query
        .correlation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Preserve ConnectAppCard resume context across OAuth redirects using a user-bound
    // query-free SafeReturnTarget (`/ui/profile/vault/connect-sessions/{id}`).
    let return_target = if connectable {
        let session_id = match existing_session {
            Some(id) => id,
            None => {
                create_connect_card_session(
                    &workspace.db,
                    workspace.user.id,
                    company.id,
                    display_app,
                    display_destination,
                    query.scopes.trim(),
                    query.proposal_id,
                    query.run_id,
                    clean_correlation,
                )
                .await?
            }
        };
        format!("/ui/profile/vault/connect-sessions/{session_id}")
    } else {
        "/ui/profile/vault".to_string()
    };

    let html = vault_connect_consent_page(&VaultConnectConsentPage {
        company_id: company.id,
        company_name: display_company,
        app_slug: display_app,
        destination: display_destination,
        scopes: query.scopes.trim(),
        oauth_connectable: connectable,
        ready_accounts: &ready_accounts,
        proposal_id: query.proposal_id,
        run_id: query.run_id,
        correlation: clean_correlation,
        return_target: &return_target,
        notice: None,
        error: None,
    });
    Ok(no_store_html(StatusCode::OK, html))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmConnectForm {
    company_id: Uuid,
    app: String,
    destination: String,
    account_revision: String,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    proposal_id: Option<Uuid>,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    run_id: Option<Uuid>,
    #[serde(default)]
    correlation: Option<String>,
}

async fn confirm_connect_and_resume(
    workspace: VaultCardsWorkspace,
    Form(form): Form<ConfirmConnectForm>,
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
    let app_id = AppId::parse(&form.app)?;
    let pinned = validate_https_public_origin(&form.destination)
        .map_err(|_| AppError::BadRequest("Destination must be a public HTTPS origin".into()))?;
    let pinned_origin = pinned.as_str().trim_end_matches('/');
    let (account_raw, revision_raw) = form
        .account_revision
        .split_once(':')
        .ok_or(IntegrationError::Invalid)?;
    let account_id =
        AccountId::new(Uuid::parse_str(account_raw).map_err(|_| IntegrationError::Invalid)?);
    let revision = AuthorizationRevision::new(
        revision_raw
            .parse::<i64>()
            .map_err(|_| IntegrationError::Invalid)?,
    )?;

    let owner = verified_owner(&workspace.user);

    // 1. Verify authoritative proposal match BEFORE confirming any grant.
    if let Some(proposal_id) = form.proposal_id {
        verify_proposal_binding(
            &*workspace.integration_bindings,
            &owner,
            proposal_id,
            company.id,
            &app_id,
            pinned_origin,
        )
        .await?;
    }

    // 2. Verify run/desk/thread authorization BEFORE mutating grants or workflow waits.
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    if let Some(run_id) = form.run_id {
        workspace
            .workflow
            .authorize_run_event_resume(CompanyId::new(company.id), RunId::new(run_id), actor)
            .await?;
    }

    let account = workspace
        .integrations
        .get_account(&owner, account_id)
        .await?;
    if account.status != AccountStatus::Ready || account.authorization_revision != revision {
        return Err(AppError::Conflict(
            "Selected vault account is not ready or its authorization revision changed".into(),
        ));
    }
    // Verify the chosen account actually matches the requested app (prevents cross-app substitution).
    let matching =
        find_account_choice(&*workspace.integrations, &owner, &app_id, account_id).await?;
    if !matching {
        return Err(AppError::BadRequest(
            "Selected vault account does not belong to the requested app".into(),
        ));
    }

    if let Some(proposal_id) = form.proposal_id {
        workspace
            .integration_bindings
            .confirm(
                verified_owner(&workspace.user),
                proposal_id,
                account_id,
                revision,
            )
            .await?;
    }

    let resumed = if let (Some(run_id), Some(correlation)) = (
        form.run_id,
        form.correlation
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        record_and_resume_event_wait(
            &workspace.db,
            &workspace.workflow,
            CompanyId::new(company.id),
            RunId::new(run_id),
            actor,
            INTEGRATION_CONNECTED_EVENT,
            correlation,
            json!({
                "status": "connected",
                "app": app_id.as_str(),
                "account_id": account_id.as_uuid().to_string(),
                "destination": pinned_origin,
            }),
        )
        .await?
    } else {
        false
    };

    let notice = if resumed {
        "App access confirmed and parked workflow resumed."
    } else {
        "App access confirmed."
    };

    let return_target = "/ui/profile/vault";

    let html = vault_connect_consent_page(&VaultConnectConsentPage {
        company_id: company.id,
        company_name: &company.name,
        app_slug: app_id.as_str(),
        destination: pinned_origin,
        scopes: "",
        oauth_connectable: false,
        ready_accounts: &[account],
        proposal_id: form.proposal_id,
        run_id: form.run_id,
        correlation: form.correlation.as_deref().filter(|s| !s.trim().is_empty()),
        return_target,
        notice: Some(notice),
        error: None,
    });
    Ok(no_store_html(StatusCode::OK, html))
}

#[derive(Debug, Deserialize)]
struct RequestSecretQuery {
    company_id: Uuid,
    #[serde(default)]
    key: String,
    #[serde(default)]
    app: String,
    #[serde(default)]
    label: String,
    destination: String,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    proposal_id: Option<Uuid>,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    run_id: Option<Uuid>,
    #[serde(default)]
    correlation: Option<String>,
}

async fn request_secret_page(
    workspace: VaultCardsWorkspace,
    Query(query): Query<RequestSecretQuery>,
) -> AppResult<Response> {
    let (_, access) = load_readable_company(
        &workspace.company_use_cases,
        workspace.user.id,
        Some(query.company_id),
    )
    .await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let app = normalize_static_app(&query.app)?;
    let app_id = AppId::parse(app)?;
    let pinned = validate_https_public_origin(&query.destination)
        .map_err(|_| AppError::BadRequest("Destination must be a public HTTPS origin".into()))?;
    let pinned_origin = pinned.as_str().trim_end_matches('/');
    let owner = verified_owner(&workspace.user);

    let verified_proposal = match query.proposal_id {
        Some(proposal_id) => Some(
            verify_proposal_binding(
                &*workspace.integration_bindings,
                &owner,
                proposal_id,
                company.id,
                &app_id,
                pinned_origin,
            )
            .await?,
        ),
        None => None,
    };

    if let Some(run_id) = query.run_id {
        let actor = WorkflowActor::authenticated(workspace.user.id)?;
        workspace
            .workflow
            .authorize_run_event_resume(CompanyId::new(company.id), RunId::new(run_id), actor)
            .await?;
    }

    let key = if query.key.trim().is_empty() {
        "api-credential".to_string()
    } else {
        AccountKey::parse(query.key)?.as_str().to_string()
    };
    let label = if query.label.trim().is_empty() {
        "API Credential".to_string()
    } else {
        query.label.trim().to_string()
    };

    let (display_company, display_app, display_destination) = match &verified_proposal {
        Some(proposal) => (
            proposal.company_name.as_str(),
            proposal.app.as_str(),
            proposal.destination.as_str().trim_end_matches('/'),
        ),
        None => (company.name.as_str(), app, pinned_origin),
    };

    let html = vault_request_secret_page(&VaultRequestSecretPage {
        company_id: company.id,
        company_name: display_company,
        key: &key,
        app: display_app,
        label: &label,
        destination: display_destination,
        proposal_id: query.proposal_id,
        run_id: query.run_id,
        correlation: query
            .correlation
            .as_deref()
            .filter(|s| !s.trim().is_empty()),
        notice: None,
        error: None,
    });
    Ok(no_store_html(StatusCode::OK, html))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestSecretForm {
    company_id: Uuid,
    app: String,
    destination: String,
    key: String,
    label: String,
    value: SecretString,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    proposal_id: Option<Uuid>,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    run_id: Option<Uuid>,
    #[serde(default)]
    correlation: Option<String>,
}

async fn submit_request_secret(
    workspace: VaultCardsWorkspace,
    Form(form): Form<RequestSecretForm>,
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
    let app = normalize_static_app(&form.app)?;
    let app_id = AppId::parse(app)?;
    let pinned = validate_https_public_origin(&form.destination)
        .map_err(|_| AppError::BadRequest("Destination must be a public HTTPS origin".into()))?;
    let key = AccountKey::parse(&form.key)?;
    let label = form.label.trim().to_string();
    let dest_origin = pinned.as_str().trim_end_matches('/').to_string();

    let owner = verified_owner(&workspace.user);

    // 1. Validate proposal binding BEFORE creating any vault account (prevents orphaned accounts
    //    and blocks cross-company / cross-destination / cross-app proposal spoofing).
    if let Some(proposal_id) = form.proposal_id {
        verify_proposal_binding(
            &*workspace.integration_bindings,
            &owner,
            proposal_id,
            company.id,
            &app_id,
            &dest_origin,
        )
        .await?;
    }

    // 2. Verify run/desk/thread authorization BEFORE creating any vault account or event.
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    if let Some(run_id) = form.run_id {
        workspace
            .workflow
            .authorize_run_event_resume(CompanyId::new(company.id), RunId::new(run_id), actor)
            .await?;
    }

    let created = workspace
        .integrations
        .create_static_account(
            &owner,
            StaticAccountInput {
                key: key.clone(),
                app: app_id,
                metadata: AccountMetadata::new(
                    label.clone(),
                    Some(format!("Pinned origin: {dest_origin}")),
                )?,
                value: form.value,
            },
        )
        .await?;

    if let Some(proposal_id) = form.proposal_id {
        workspace
            .integration_bindings
            .confirm(
                verified_owner(&workspace.user),
                proposal_id,
                created.id,
                created.authorization_revision,
            )
            .await?;
    }

    let resumed = if let (Some(run_id), Some(correlation)) = (
        form.run_id,
        form.correlation
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        record_and_resume_event_wait(
            &workspace.db,
            &workspace.workflow,
            CompanyId::new(company.id),
            RunId::new(run_id),
            actor,
            INTEGRATION_SECRET_SAVED_EVENT,
            correlation,
            json!({
                "status": "saved",
                "key": key.as_str(),
                "app": app,
                "account_id": created.id.as_uuid().to_string(),
                "destination": dest_origin,
            }),
        )
        .await?
    } else {
        false
    };

    let notice = if resumed {
        "Encrypted credential saved to your personal vault and parked workflow resumed."
    } else {
        "Encrypted credential saved to your personal vault."
    };

    // Never reflect the submitted secret back in the rendered HTML.
    let html = vault_request_secret_page(&VaultRequestSecretPage {
        company_id: company.id,
        company_name: &company.name,
        key: key.as_str(),
        app,
        label: &label,
        destination: &dest_origin,
        proposal_id: form.proposal_id,
        run_id: form.run_id,
        correlation: form.correlation.as_deref().filter(|s| !s.trim().is_empty()),
        notice: Some(notice),
        error: None,
    });
    Ok(no_store_html(StatusCode::OK, html))
}

async fn verify_proposal_binding(
    bindings: &dyn IntegrationBindings,
    owner: &VerifiedOwner,
    proposal_id: Uuid,
    expected_company: Uuid,
    expected_app: &AppId,
    expected_origin: &str,
) -> AppResult<BindingProposal> {
    let proposal = bindings.proposal(owner, proposal_id).await?;
    let proposal_origin = proposal.destination.as_str().trim_end_matches('/');
    if proposal.company != expected_company
        || &proposal.app != expected_app
        || proposal_origin != expected_origin
    {
        return Err(AppError::Forbidden(
            "Binding proposal does not match the requested company, app, or destination origin"
                .into(),
        ));
    }
    Ok(proposal)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Persists the exact connect-card session fields into connect_card_sessions"
)]
async fn create_connect_card_session(
    db: &PgPool,
    user_id: Uuid,
    company_id: Uuid,
    app_id: &str,
    destination: &str,
    scopes: &str,
    proposal_id: Option<Uuid>,
    run_id: Option<Uuid>,
    correlation: Option<&str>,
) -> AppResult<Uuid> {
    // Prune expired rows for this user to keep the session table bounded.
    sqlx::query(
        "DELETE FROM connect_card_sessions \
         WHERE user_id = $1 AND expires_at <= clock_timestamp()",
    )
    .bind(user_id)
    .execute(db)
    .await?;

    let session_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO connect_card_sessions \
            (id, user_id, company_id, app_id, destination, scopes, proposal_id, run_id, correlation, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, clock_timestamp() + interval '30 minutes')",
    )
    .bind(session_id)
    .bind(user_id)
    .bind(company_id)
    .bind(app_id)
    .bind(destination)
    .bind(scopes)
    .bind(proposal_id)
    .bind(run_id)
    .bind(correlation)
    .execute(db)
    .await?;
    Ok(session_id)
}

fn normalize_static_app(raw: &str) -> AppResult<&'static str> {
    match raw.trim() {
        "" | "static-bearer" => Ok("static-bearer"),
        "static-api-key" => Ok("static-api-key"),
        _ => Err(AppError::BadRequest(
            "Protected secret request supports only static-bearer or static-api-key".into(),
        )),
    }
}

/// Authorizes the user for `(company, run)`, verifies a matching active waiting row exists in
/// `workflow_waits` BEFORE inserting into `workflow_wait_events` (preventing event-queue DoS
/// flooding), records a strictly non-secret `WorkflowEvent`, and immediately resumes the parked
/// wait through the atomic `WorkflowWaits` transition engine.
#[expect(
    clippy::too_many_arguments,
    reason = "Explicit company/run/actor/event correlation parameters keep authorization boundaries visible"
)]
async fn record_and_resume_event_wait(
    db: &PgPool,
    workflow: &WorkflowServices,
    company: CompanyId,
    run: RunId,
    actor: WorkflowActor,
    event_name: &str,
    correlation: &str,
    payload: serde_json::Value,
) -> AppResult<bool> {
    workflow
        .authorize_run_event_resume(company, run, actor)
        .await?;

    let waiting: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT wait.execution_id, job.id \
         FROM workflow_waits AS wait \
         JOIN background_tasks AS job \
           ON job.company_id = wait.company_id \
          AND job.workflow_execution_id = wait.execution_id \
         WHERE wait.company_id = $1 \
           AND wait.run_id = $2 \
           AND wait.state = 'waiting' \
           AND wait.reason = 'event' \
           AND wait.event_name = $3 \
           AND wait.correlation = $4 \
         ORDER BY wait.id \
         LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(event_name)
    .bind(correlation)
    .fetch_optional(db)
    .await?;

    let Some((execution_id, job_id)) = waiting else {
        return Ok(false);
    };

    let event = WorkflowEvent {
        company,
        run,
        id: WorkflowEventId(Uuid::new_v4()),
        name: WorkflowEventName(event_name.to_string()),
        correlation: WorkflowEventCorrelation(correlation.to_string()),
        payload,
    };
    workflow.waits().record_event(event).await?;

    let progress = workflow
        .waits()
        .resume_wait(ActivationRequest {
            company,
            run,
            execution: ExecutionId::new(execution_id),
            job: WorkflowJobId(job_id),
        })
        .await?;
    workflow.wake_workers();
    Ok(matches!(
        progress,
        crate::application::workflow::waits::WaitProgress::Completed(_)
    ))
}

async fn find_account_choice(
    gateway: &dyn IntegrationGateway,
    owner: &VerifiedOwner,
    app_id: &AppId,
    target: AccountId,
) -> AppResult<bool> {
    let mut after = None;
    for _ in 0..20 {
        let page = gateway
            .account_choices(owner, app_id, PageRequest::new(after, 50)?)
            .await?;
        if page
            .accounts
            .iter()
            .any(|a| a.id == target && a.status == AccountStatus::Ready)
        {
            return Ok(true);
        }
        if page.next.is_none() {
            break;
        }
        after = page.next;
    }
    Ok(false)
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
