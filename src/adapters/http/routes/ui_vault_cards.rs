//! Authenticated in-chat card landing routes for `ConnectAppCard` (`/ui/profile/vault/connect`,
//! `/ui/profile/vault/connect-sessions/{session_id}`) and `RequestSecretCard`
//! (`/ui/profile/vault/request-secret`), with authoritative binding-proposal verification,
//! run/desk authorization, safe parked-workflow wait resumption, and strict zero-secret-reflection
//! guarantees.

use std::sync::Arc;

use crate::application::ports::connect_card_sessions::{ConnectCardSession, ConnectCardSessions};
use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, FromRef, FromRequestParts, Path, Query},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::json;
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
            session::SessionAuthority,
        },
        integrations::owner::verified_owner,
    },
    app_error::{AppError, AppResult},
    application::{
        integrations::{
            IntegrationGateway, StaticAccountInput, VerifiedOwner,
            catalog::mcp_directory::validate_https_public_origin,
            manifests::{is_google_mcp, is_google_mcp_app, reserved_google_mcp},
        },
        use_cases::integration_binding::{
            BindingProposal, GoogleCardConfirmation, GoogleConsent, IntegrationBindings,
        },
        workflow::{
            WorkflowActor,
            waits::{
                CardWaitMatch, INTEGRATION_CONNECTED_EVENT as WAITS_CONNECTED_EVENT,
                INTEGRATION_SECRET_SAVED_EVENT as WAITS_SECRET_SAVED_EVENT,
                IntegrationCardWaitBinding, WorkflowEvent, WorkflowEventCorrelation,
                WorkflowEventId, WorkflowEventName,
            },
        },
    },
    domain::{
        entities::company::CompanyAccess,
        integrations::{
            AccountId, AccountKey, AccountMetadata, AccountStatus, AppId, AuthorizationRevision,
            IntegrationError, PageRequest,
        },
        workflow::{CompanyId, RunId},
    },
    infra::workflow::WorkflowServices,
    use_cases::company::CompanyUseCases,
};

use super::ui::load_readable_company;

#[cfg(test)]
#[path = "ui_vault_cards_tests.rs"]
mod tests;

/// Workflow event name emitted when a user grants app access from a `ConnectAppCard`.
pub const INTEGRATION_CONNECTED_EVENT: &str = WAITS_CONNECTED_EVENT;
/// Workflow event name emitted when a user saves a protected credential from a `RequestSecretCard`.
pub const INTEGRATION_SECRET_SAVED_EVENT: &str = WAITS_SECRET_SAVED_EVENT;

/// Every mutating browser route mounted by `ui_vault_cards`, verified by the router-level
/// `browser_security` CSRF test.
#[cfg(test)]
pub(super) const WRITE_ROUTES: &[&str] = &[
    "/ui/profile/vault/connect/confirm",
    "/ui/profile/vault/request-secret",
];

pub(super) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    VaultCardServices: FromRef<S>,
{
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

#[derive(Clone)]
pub(super) struct VaultCardServices {
    pub(super) sessions: Arc<SessionAuthority>,
    pub(super) app_domain: String,
    pub(super) connect_sessions: Arc<dyn ConnectCardSessions>,
    pub(super) company_use_cases: Arc<CompanyUseCases>,
    pub(super) integrations: Arc<dyn IntegrationGateway>,
    pub(super) integration_bindings: Arc<dyn IntegrationBindings>,
    pub(super) workflow: Arc<WorkflowServices>,
}

impl FromRef<AppState> for VaultCardServices {
    fn from_ref(state: &AppState) -> Self {
        Self {
            sessions: state.sessions.clone(),
            app_domain: state.config.app_domain_name.clone(),
            connect_sessions: state.connect_card_sessions.clone(),
            company_use_cases: state.company_use_cases.clone(),
            integrations: state.integrations.clone(),
            integration_bindings: state.integration_bindings.clone(),
            workflow: state.workflow.clone(),
        }
    }
}

struct VaultCardsWorkspace {
    services: VaultCardServices,
    user: AuthenticatedUser,
}

impl std::ops::Deref for VaultCardsWorkspace {
    type Target = VaultCardServices;
    fn deref(&self) -> &Self::Target {
        &self.services
    }
}

impl<S: Send + Sync> FromRequestParts<S> for VaultCardsWorkspace
where
    VaultCardServices: FromRef<S>,
{
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self {
            services: VaultCardServices::from_ref(state),
            user: AuthenticatedUser::from_request_parts(parts, state).await?,
        })
    }
}

#[derive(Debug, Deserialize)]
struct ConnectConsentQuery {
    company_id: Uuid,
    app: String,
    destination: String,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    proposal_id: Option<Uuid>,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    run_id: Option<Uuid>,
    #[serde(default)]
    correlation: Option<String>,
}

/// The longest values these pages take from a link, matching what a session row can store:
/// a longer value is a bad request, not a database error (finding 02 #12).
const MAX_APP_BYTES: usize = 128;
const MAX_DESTINATION_BYTES: usize = 2048;
const MAX_CORRELATION_BYTES: usize = 256;
const MAX_LABEL_BYTES: usize = 256;

fn bounded(field: &str, value: &str, max: usize) -> AppResult<()> {
    if value.len() > max {
        return Err(AppError::BadRequest(format!(
            "`{field}` is longer than {max} bytes"
        )));
    }
    Ok(())
}

impl ConnectConsentQuery {
    fn check_bounds(&self) -> AppResult<()> {
        bounded("app", &self.app, MAX_APP_BYTES)?;
        bounded("destination", &self.destination, MAX_DESTINATION_BYTES)?;
        bounded(
            "correlation",
            self.correlation.as_deref().unwrap_or_default(),
            MAX_CORRELATION_BYTES,
        )
    }
}

async fn connect_consent_page(
    workspace: VaultCardsWorkspace,
    Query(query): Query<ConnectConsentQuery>,
) -> AppResult<Response> {
    query.check_bounds()?;
    render_connect_consent(&workspace, query, None).await
}

async fn resume_connect_session(
    workspace: VaultCardsWorkspace,
    Path(session_id): Path<Uuid>,
) -> AppResult<Response> {
    let row = workspace
        .connect_sessions
        .get(workspace.user.id, session_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Connect session not found or expired".into()))?;

    render_connect_consent(
        &workspace,
        ConnectConsentQuery {
            company_id: row.company_id,
            app: row.app_id,
            destination: row.destination,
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
    let google = is_google_mcp_app(&app_id);
    let pinned_origin = connect_destination(&app_id, &query.destination, &pinned)?;
    let owner = verified_owner(&workspace.user);
    let clean_correlation = query
        .correlation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let card_binding = if let Some(run_id) = query.run_id {
        let actor = WorkflowActor::authenticated(workspace.user.id)?;
        authorize_card_run_access(
            workspace,
            actor,
            &CardWaitRequest {
                company_id: company.id,
                run_id,
                correlation: clean_correlation,
                expected_event_name: INTEGRATION_CONNECTED_EVENT,
                app_id: &app_id,
                pinned_origin,
                proposal_id: query.proposal_id,
                secret_key: None,
            },
        )
        .await?
    } else {
        None
    };
    if google && (card_binding.is_none() || query.proposal_id.is_none()) {
        return Err(IntegrationError::Denied.into());
    }
    let settled_notice = card_binding
        .as_ref()
        .and_then(|binding| settled_card_notice(&binding.wait_state));

    // Authoritative proposal verification: never render spoofed company/app/destination
    // alongside a hidden proposal_id targeting another company, app, or origin.
    // Once a card wait is already settled/expired, its proposal may already be consumed;
    // render the settled notice cleanly for the verified recipient instead of failing.
    let verified_proposal = match query.proposal_id {
        Some(proposal_id) => match verify_proposal_binding(
            &*workspace.integration_bindings,
            &owner,
            proposal_id,
            company.id,
            &app_id,
            pinned_origin,
        )
        .await
        {
            Ok(proposal) => Some(proposal),
            Err(_) if settled_notice.is_some() => None,
            Err(error) => return Err(error),
        },
        None => None,
    };

    if google
        && settled_notice.is_none()
        && !verified_proposal
            .as_ref()
            .is_some_and(|p| p.google_consent == Some(GoogleConsent::Activate))
    {
        return Err(IntegrationError::Denied.into());
    }

    // What the page shows is what the connect will request, from the app itself, never from
    // the link that opened it (finding 02 #4).
    let selected = workspace
        .integrations
        .connectable_apps()
        .await?
        .into_iter()
        .find(|c| c.id == app_id);
    let oauth_connectable = selected.is_some() && !google;
    let requested_scopes = selected
        .map(|app| app.requested_scopes.join(" "))
        .unwrap_or_default();
    let ready_accounts = if google {
        if settled_notice.is_some() {
            Vec::new()
        } else {
            pinned_card_account(&*workspace.integrations, &owner, verified_proposal.as_ref())
                .await?
                .into_iter()
                .collect()
        }
    } else {
        workspace
            .integrations
            .account_choices(&owner, &app_id, PageRequest::new(None, 50)?)
            .await?
            .accounts
            .into_iter()
            .filter(|account| account.status == AccountStatus::Ready)
            .collect()
    };
    let (display_company, display_app, display_destination) = match &verified_proposal {
        Some(proposal) => (
            proposal.company_name.as_str(),
            proposal.app.as_str(),
            if google {
                proposal.destination.as_str()
            } else {
                proposal.destination.as_str().trim_end_matches('/')
            },
        ),
        None => (company.name.as_str(), app_id.as_str(), pinned_origin),
    };

    // Preserve ConnectAppCard resume context across OAuth redirects using a user-bound
    // query-free SafeReturnTarget (`/ui/profile/vault/connect-sessions/{id}`).
    let mut card_session = None;
    let return_target = if oauth_connectable || (google && !ready_accounts.is_empty()) {
        let session_id = match existing_session {
            Some(id) => id,
            None => {
                workspace
                    .connect_sessions
                    .open(
                        workspace.user.id,
                        &ConnectCardSession {
                            company_id: company.id,
                            app_id: display_app.to_owned(),
                            destination: display_destination.to_owned(),
                            proposal_id: query.proposal_id,
                            run_id: query.run_id,
                            correlation: clean_correlation.map(str::to_owned),
                        },
                    )
                    .await?
            }
        };
        card_session = Some(session_id);
        format!("/ui/profile/vault/connect-sessions/{session_id}")
    } else {
        "/ui/profile/vault".to_string()
    };

    let html = vault_connect_consent_page(&VaultConnectConsentPage {
        card_session,
        google_proposal: verified_proposal.as_ref().filter(|_| google),
        company_id: company.id,
        company_name: display_company,
        app_slug: display_app,
        destination: display_destination,
        scopes: &requested_scopes,
        oauth_connectable,
        ready_accounts: &ready_accounts,
        proposal_id: query.proposal_id,
        run_id: query.run_id,
        correlation: clean_correlation,
        return_target: &return_target,
        notice: settled_notice,
        error: None,
    });
    Ok(no_store_html(StatusCode::OK, html))
}

async fn pinned_card_account(
    gateway: &dyn IntegrationGateway,
    owner: &VerifiedOwner,
    proposal: Option<&BindingProposal>,
) -> AppResult<Option<crate::domain::integrations::ConnectedAccount>> {
    let Some((proposal, id)) =
        proposal.and_then(|proposal| proposal.eligible_account.map(|id| (proposal, id)))
    else {
        return Ok(None);
    };
    let account = match gateway.get_account(owner, id).await {
        Ok(account) => account,
        Err(IntegrationError::NotFound) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let eligible = gateway
        .binding_apps()
        .await?
        .into_iter()
        .any(|app| app.id == proposal.app && app.accepts(&account));
    Ok(eligible.then_some(account))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmConnectForm {
    screening_acceptance: Option<crate::domain::integrations::AppPolicyDigest>,
    #[serde(default, deserialize_with = "super::deserialize_empty_string_as_none")]
    card_session: Option<Uuid>,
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
    headers: HeaderMap,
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
    let pinned_origin = connect_destination(&app_id, &form.destination, &pinned)?;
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

    if is_google_mcp_app(&app_id) {
        let owner = super::ui_vault_connect::browser(&workspace.sessions, &headers).await?;
        let command = GoogleCardConfirmation {
            owner,
            company: company.id,
            app: app_id,
            destination: pinned,
            account: account_id,
            authorization: revision,
            screening_acceptance: form.screening_acceptance,
            run: form.run_id.ok_or(IntegrationError::Denied)?,
            correlation: form
                .correlation
                .filter(|key| !key.is_empty() && key.len() <= 256)
                .ok_or(IntegrationError::Denied)?,
            proposal: form.proposal_id.ok_or(IntegrationError::Denied)?,
            card_session: form.card_session.ok_or(IntegrationError::Denied)?,
        };
        let committed = workspace
            .integration_bindings
            .confirm_google_card(
                command,
                workspace.workflow.decision_notices(),
                &workspace.app_domain,
            )
            .await?;
        if committed {
            workspace.workflow.wake_workers();
        }
        return Ok(no_store_html(
            StatusCode::OK,
            crate::adapters::http::pages::base_layout(
                "Workflow resumed",
                r#"<main class="mx-auto max-w-3xl p-6"><h1 class="text-2xl">Workflow resumed</h1><p role="status">Owner access confirmed and the parked workflow resumed.</p><a class="link" href="/ui/profile/vault">Return to private vault</a></main>"#,
            ),
        ));
    }

    let owner = verified_owner(&workspace.user);
    let clean_correlation = form
        .correlation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // 1. Verify recipient-only card binding / run authorization BEFORE mutating grants or waits.
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    let card_binding = if let Some(run_id) = form.run_id {
        authorize_card_run_access(
            &workspace,
            actor,
            &CardWaitRequest {
                company_id: company.id,
                run_id,
                correlation: clean_correlation,
                expected_event_name: INTEGRATION_CONNECTED_EVENT,
                app_id: &app_id,
                pinned_origin,
                proposal_id: form.proposal_id,
                secret_key: None,
            },
        )
        .await?
    } else {
        None
    };

    // A closed card changes nothing: no grant, no event; the page says why (fix-review 3.1).
    if let Some(notice) = card_binding
        .as_ref()
        .and_then(|binding| settled_card_notice(&binding.wait_state))
    {
        let html = vault_connect_consent_page(&VaultConnectConsentPage {
            card_session: None,
            google_proposal: None,
            company_id: company.id,
            company_name: &company.name,
            app_slug: app_id.as_str(),
            destination: pinned_origin,
            scopes: "",
            oauth_connectable: false,
            ready_accounts: &[],
            proposal_id: form.proposal_id,
            run_id: form.run_id,
            correlation: clean_correlation,
            return_target: "/ui/profile/vault",
            notice: Some(notice),
            error: None,
        });
        return Ok(no_store_html(StatusCode::OK, html));
    }

    // 2. Verify authoritative proposal match BEFORE confirming any grant.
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

    let resumed = if let (Some(run_id), Some(correlation)) = (form.run_id, clean_correlation) {
        record_and_resume_event_wait(
            &workspace.workflow,
            ResumeEventWait {
                company: CompanyId::new(company.id),
                run: RunId::new(run_id),
                actor,
                already_authorized_card_wait: card_binding.is_some(),
                event_name: INTEGRATION_CONNECTED_EVENT,
                correlation,
                payload: json!({
                    "status": "connected",
                    "app": app_id.as_str(),
                    "account_id": account_id.as_uuid().to_string(),
                    "destination": pinned_origin,
                }),
            },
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
        card_session: None,
        google_proposal: None,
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

impl RequestSecretQuery {
    fn check_bounds(&self) -> AppResult<()> {
        bounded("key", &self.key, MAX_LABEL_BYTES)?;
        bounded("app", &self.app, MAX_APP_BYTES)?;
        bounded("label", &self.label, MAX_LABEL_BYTES)?;
        bounded("destination", &self.destination, MAX_DESTINATION_BYTES)?;
        bounded(
            "correlation",
            self.correlation.as_deref().unwrap_or_default(),
            MAX_CORRELATION_BYTES,
        )
    }
}

async fn request_secret_page(
    workspace: VaultCardsWorkspace,
    Query(query): Query<RequestSecretQuery>,
) -> AppResult<Response> {
    query.check_bounds()?;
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
    let pinned_origin = connect_destination(&app_id, &query.destination, &pinned)?;
    let owner = verified_owner(&workspace.user);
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
    let clean_correlation = query
        .correlation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let card_binding = if let Some(run_id) = query.run_id {
        let actor = WorkflowActor::authenticated(workspace.user.id)?;
        authorize_card_run_access(
            &workspace,
            actor,
            &CardWaitRequest {
                company_id: company.id,
                run_id,
                correlation: clean_correlation,
                expected_event_name: INTEGRATION_SECRET_SAVED_EVENT,
                app_id: &app_id,
                pinned_origin,
                proposal_id: query.proposal_id,
                secret_key: Some(key.as_str()),
            },
        )
        .await?
    } else {
        None
    };
    let settled_notice = card_binding
        .as_ref()
        .and_then(|binding| settled_card_notice(&binding.wait_state));

    let verified_proposal = match query.proposal_id {
        Some(proposal_id) => match verify_proposal_binding(
            &*workspace.integration_bindings,
            &owner,
            proposal_id,
            company.id,
            &app_id,
            pinned_origin,
        )
        .await
        {
            Ok(proposal) => Some(proposal),
            Err(_) if settled_notice.is_some() => None,
            Err(error) => return Err(error),
        },
        None => None,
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
        correlation: clean_correlation,
        notice: settled_notice,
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
    let dest_origin = connect_destination(&app_id, &form.destination, &pinned)?.to_string();

    let owner = verified_owner(&workspace.user);
    let clean_correlation = form
        .correlation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // 1. Verify recipient-only card binding / run authorization BEFORE creating any vault account.
    let actor = WorkflowActor::authenticated(workspace.user.id)?;
    let card_binding = if let Some(run_id) = form.run_id {
        authorize_card_run_access(
            &workspace,
            actor,
            &CardWaitRequest {
                company_id: company.id,
                run_id,
                correlation: clean_correlation,
                expected_event_name: INTEGRATION_SECRET_SAVED_EVENT,
                app_id: &app_id,
                pinned_origin: &dest_origin,
                proposal_id: form.proposal_id,
                secret_key: Some(key.as_str()),
            },
        )
        .await?
    } else {
        None
    };

    // A closed card saves nothing and confirms nothing (fix-review 3.1).
    if let Some(notice) = card_binding
        .as_ref()
        .and_then(|binding| settled_card_notice(&binding.wait_state))
    {
        let html = vault_request_secret_page(&VaultRequestSecretPage {
            company_id: company.id,
            company_name: &company.name,
            key: key.as_str(),
            app,
            label: &label,
            destination: &dest_origin,
            proposal_id: form.proposal_id,
            run_id: form.run_id,
            correlation: clean_correlation,
            notice: Some(notice),
            error: None,
        });
        return Ok(no_store_html(StatusCode::OK, html));
    }

    // 2. Validate proposal binding BEFORE creating any vault account (prevents orphaned accounts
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

    let created = crate::application::integrations::save_static_account_by_key(
        &*workspace.integrations,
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
    .await
    .map_err(AppError::from)?;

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

    let resumed = if let (Some(run_id), Some(correlation)) = (form.run_id, clean_correlation) {
        record_and_resume_event_wait(
            &workspace.workflow,
            ResumeEventWait {
                company: CompanyId::new(company.id),
                run: RunId::new(run_id),
                actor,
                already_authorized_card_wait: card_binding.is_some(),
                event_name: INTEGRATION_SECRET_SAVED_EVENT,
                correlation,
                payload: json!({
                    "status": "saved",
                    "key": key.as_str(),
                    "app": app,
                    "account_id": created.id.as_uuid().to_string(),
                    "destination": dest_origin,
                }),
            },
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

#[cfg(test)]
pub(super) async fn submit_card_fixture(
    services: VaultCardServices,
    user: AuthenticatedUser,
    headers: HeaderMap,
    command: GoogleCardConfirmation,
) -> AppResult<Response> {
    let workspace = VaultCardsWorkspace { services, user };
    confirm_connect_and_resume(
        workspace,
        headers,
        Form(ConfirmConnectForm {
            screening_acceptance: command.screening_acceptance,
            card_session: Some(command.card_session),
            company_id: command.company,
            app: command.app.as_str().to_owned(),
            destination: command.destination.as_str().to_owned(),
            account_revision: format!(
                "{}:{}",
                command.account.as_uuid(),
                command.authorization.get()
            ),
            proposal_id: Some(command.proposal),
            run_id: Some(command.run),
            correlation: Some(command.correlation),
        }),
    )
    .await
}

fn connect_destination<'a>(
    app: &AppId,
    raw: &str,
    pinned: &'a crate::domain::integrations::authority::ApprovedDestination,
) -> AppResult<&'a str> {
    if is_google_mcp_app(app) {
        if is_google_mcp(raw) && pinned.as_str() == raw {
            return Ok(pinned.as_str());
        }
        return Err(IntegrationError::Denied.into());
    }
    if reserved_google_mcp(raw) {
        return Err(IntegrationError::Denied.into());
    }
    Ok(pinned.as_str().trim_end_matches('/'))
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
    let proposal_origin = if proposal.google_consent.is_some() {
        proposal.destination.as_str()
    } else {
        proposal.destination.as_str().trim_end_matches('/')
    };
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

fn normalize_static_app(raw: &str) -> AppResult<&'static str> {
    match raw.trim() {
        "" | "static-bearer" => Ok("static-bearer"),
        "static-api-key" => Ok("static-api-key"),
        _ => Err(AppError::BadRequest(
            "Protected secret request supports only static-bearer or static-api-key".into(),
        )),
    }
}

struct CardWaitRequest<'a> {
    company_id: Uuid,
    run_id: Uuid,
    correlation: Option<&'a str>,
    expected_event_name: &'static str,
    app_id: &'a AppId,
    pinned_origin: &'a str,
    proposal_id: Option<Uuid>,
    secret_key: Option<&'a str>,
}

fn settled_card_notice(wait_state: &str) -> Option<&'static str> {
    match wait_state {
        "waiting" => None,
        "expired" => Some("This workflow request has expired."),
        _ => Some("This workflow request has already been completed."),
    }
}

/// Authorizes a card landing or submit request targeting `run_id`.
///
/// For runs owning `workflow_integration_card_waits` rows, enforces recipient-only access and
/// exact matching against every pinned parameter `(app_id, destination, proposal_id, secret_key,
/// event_name)` and refuses omitted or mismatched `correlation` with `403 Forbidden`. For runs
/// without card wait rows (ordinary `wait.event` tests), preserves `authorize_run_event_resume`.
async fn authorize_card_run_access(
    workspace: &VaultCardsWorkspace,
    actor: WorkflowActor,
    req: &CardWaitRequest<'_>,
) -> AppResult<Option<IntegrationCardWaitBinding>> {
    match workspace
        .workflow
        .integration_card_wait(
            CompanyId::new(req.company_id),
            RunId::new(req.run_id),
            req.correlation,
        )
        .await?
    {
        CardWaitMatch::NoneOnRun => {
            workspace
                .workflow
                .authorize_run_event_resume(
                    CompanyId::new(req.company_id),
                    RunId::new(req.run_id),
                    actor,
                )
                .await?;
            Ok(None)
        }
        CardWaitMatch::MissingOrMismatchedCorrelation => Err(AppError::Forbidden(
            "Card link does not match any integration request on this workflow run".into(),
        )),
        CardWaitMatch::Matched(binding) => {
            if binding.recipient_user_id != workspace.user.id {
                return Err(AppError::Forbidden(
                    "Only the requested recipient may open or complete this integration card"
                        .into(),
                ));
            }
            if binding.event_name != req.expected_event_name
                || binding.app_id != req.app_id.as_str()
                || binding.destination != req.pinned_origin
                || binding.proposal_id != req.proposal_id
            {
                return Err(AppError::Forbidden(
                    "Card parameters do not match the parked workflow request".into(),
                ));
            }
            if req.expected_event_name == INTEGRATION_SECRET_SAVED_EVENT
                && binding.secret_key.as_deref() != req.secret_key
            {
                return Err(AppError::Forbidden(
                    "Secret key does not match the parked workflow request".into(),
                ));
            }
            Ok(Some(*binding))
        }
    }
}

struct ResumeEventWait<'a> {
    company: CompanyId,
    run: RunId,
    actor: WorkflowActor,
    already_authorized_card_wait: bool,
    event_name: &'a str,
    correlation: &'a str,
    payload: serde_json::Value,
}

/// Authorizes the user for `(company, run)`, checks that a matching event wait is open BEFORE
/// recording anything in `workflow_wait_events` (preventing event-queue flooding), records a
/// strictly non-secret `WorkflowEvent`, and resumes the parked wait through the atomic
/// `WorkflowWaits` transition engine.
async fn record_and_resume_event_wait(
    workflow: &WorkflowServices,
    req: ResumeEventWait<'_>,
) -> AppResult<bool> {
    if !req.already_authorized_card_wait {
        workflow
            .authorize_run_event_resume(req.company, req.run, req.actor)
            .await?;
    }
    let Some(wait) = workflow
        .waits()
        .event_wait(req.company, req.run, req.event_name, req.correlation)
        .await?
    else {
        return Ok(false);
    };
    // Keyed by the card correlation, so a retry after the event was recorded is a duplicate,
    // not a second event (fix-review 3.1). A different payload on retry is refused as a reuse.
    let event = WorkflowEvent {
        company: req.company,
        run: req.run,
        id: WorkflowEventId(crate::domain::entities::value_objects::keyed_uuid(&[
            b"workflow.card_event\0",
            req.company.as_uuid().as_bytes(),
            req.run.as_uuid().as_bytes(),
            req.event_name.as_bytes(),
            b"\0",
            req.correlation.as_bytes(),
        ])),
        name: WorkflowEventName(req.event_name.to_string()),
        correlation: WorkflowEventCorrelation(req.correlation.to_string()),
        payload: req.payload,
    };
    workflow.waits().record_event(event).await?;
    let progress = workflow.waits().resume_wait(wait).await?;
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
