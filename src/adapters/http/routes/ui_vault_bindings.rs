use crate::{
    adapters::{
        http::{
            auth::AuthenticatedUser,
            pages::{escape_html_attr, escape_html_text},
            session::SessionAuthority,
        },
        integrations::owner::verified_owner,
    },
    app_error::AppResult,
    application::{integrations::*, use_cases::integration_binding::*},
    domain::integrations::*,
};
use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use std::sync::Arc;
use uuid::Uuid;
pub(super) mod source;
pub(super) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<dyn IntegrationGateway>: axum::extract::FromRef<S>,
    Arc<dyn IntegrationBindings>: axum::extract::FromRef<S>,
    Arc<SessionAuthority>: axum::extract::FromRef<S>,
{
    Router::new()
        .route(
            "/ui/companies/{company}/connection-credentials/{kind}/{connection}",
            get(source::page),
        )
        .route("/ui/profile/vault/binding-proposals", post(propose))
        .route(
            "/ui/profile/vault/binding-proposals/{proposal}",
            get(view).post(confirm),
        )
        .route("/ui/profile/vault/grants/{grant}/revoke", post(revoke))
        .layer(DefaultBodyLimit::max(8192))
}
async fn propose(
    State(bindings): State<Arc<dyn IntegrationBindings>>,
    user: AuthenticatedUser,
    Form(command): Form<ProposeBinding>,
) -> AppResult<Response> {
    let proposal = bindings.propose(user.id, command).await?;
    let path = format!("/ui/profile/vault/binding-proposals/{}", proposal.id);
    if proposal.google_consent.is_some() {
        let response = Html(crate::adapters::http::pages::base_layout(
            "Owner confirmation requested",
            &format!(
                r#"<main class="mx-auto max-w-3xl p-6 space-y-3"><h1 class="text-2xl">Owner confirmation requested</h1><p role="status">Share this link with the account owner. The request expires in ten minutes.</p><a class="link break-all" href="{path}">{path}</a><p><a class="link" href="/ui/companies/{}/connection-credentials/mcp/{}">Return to setup</a></p></main>"#,
                proposal.company, proposal.connection,
            ),
        ));
        return Ok(response.into_response());
    }
    Ok(Redirect::to(&path).into_response())
}
#[derive(Deserialize)]
struct AccountQuery {
    after: Option<Uuid>,
}
async fn view(
    State(bindings): State<Arc<dyn IntegrationBindings>>,
    State(gateway): State<Arc<dyn IntegrationGateway>>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Query(query): Query<AccountQuery>,
) -> AppResult<Html<String>> {
    let owner = verified_owner(&user);
    let proposal = bindings.proposal(&owner, id).await?;
    let page = gateway
        .account_choices(
            &owner,
            &proposal.app,
            PageRequest::new(query.after.map(AccountId::new), 50)?,
        )
        .await?;
    let options = page
        .accounts
        .iter()
        .filter(|a| {
            a.status == AccountStatus::Ready
                && proposal.eligible_account.is_none_or(|id| id == a.id)
        })
        .map(|a| {
            format!(
                "<option value=\"{}:{}\">{}</option>",
                a.id.as_uuid(),
                a.authorization_revision.get(),
                escape_html_text(a.metadata.label())
            )
        })
        .collect::<String>();
    let more=page.next.map(|account|format!("<a class=\"link\" href=\"/ui/profile/vault/binding-proposals/{id}?after={}\">More accounts</a>",account.as_uuid())).unwrap_or_default();
    let mut verified_titles = std::collections::BTreeMap::new();
    if crate::application::integrations::manifests::is_sheets_mcp_app(&proposal.app) {
        for account in &page.accounts {
            if account.status == AccountStatus::Ready
                && proposal.eligible_account.is_none_or(|id| id == account.id)
                && let Ok(sheets) = gateway.list_verified_spreadsheets(&owner, account.id).await
            {
                for sheet in sheets {
                    verified_titles.insert(sheet.spreadsheet_id.as_str().to_owned(), sheet.title);
                }
            }
        }
    }
    let google = render_google_consent(&proposal, &verified_titles);
    let policy_digest_input = proposal
        .policy_digest
        .as_ref()
        .map(|digest| {
            format!(
                r#"<input type="hidden" name="policy_digest" value="{}">"#,
                escape_html_attr(digest.as_str())
            )
        })
        .unwrap_or_default();
    let accept = crate::adapters::http::pages::vault::google_screening_acceptance(&proposal.app);
    let action = match proposal.google_consent {
        Some(GoogleConsent::Discover) => "Allow tool discovery",
        Some(GoogleConsent::Activate) => "Enable reviewed workflow tools",
        None => "Confirm connection use",
    };
    let content = format!(
        r##"<main id="vault-binding-consent" class="mx-auto max-w-3xl p-6"><h1 class="text-2xl">Confirm company credential use</h1><p>Company: {company}</p><p>Connection: {connection} ({kind})</p><p>App: {app}</p><p>Exact destination: {destination}</p>{google}<form method="post" action="/ui/profile/vault/binding-proposals/{id}" hx-post="/ui/profile/vault/binding-proposals/{id}" hx-target="#vault-binding-consent" hx-select="#vault-binding-consent" hx-swap="outerHTML" hx-sync="this:drop">{policy_digest_input}<label>Private account<select class="select" name="account_revision" required>{options}</select></label>{accept}<button class="btn btn-primary" type="submit">{action}</button></form>{more}</main>"##,
        company = escape_html_text(&proposal.company_name),
        connection = proposal.connection,
        kind = proposal.kind.as_str(),
        app = escape_html_text(proposal.app.as_str()),
        destination = escape_html_text(proposal.destination.as_str())
    );
    Ok(Html(crate::adapters::http::pages::base_layout(
        "Confirm connection use",
        &content,
    )))
}
fn render_google_consent(
    proposal: &BindingProposal,
    verified_titles: &std::collections::BTreeMap<String, String>,
) -> String {
    let Some(consent) = proposal.google_consent else {
        return "<p>This connection may use the selected account for its registered deterministic workflow operations. Company administrators cannot read the credential. Generic model tools cannot use it.</p>".into();
    };
    let is_sheets = crate::application::integrations::manifests::is_sheets_mcp_app(&proposal.app);
    let details = match consent {
        GoogleConsent::Discover => "<p>OpenBot may list tools for this connection. The connection stays disabled until the reviewed tools receive your confirmation.</p>".to_owned(),
        GoogleConsent::Activate => {
            let tools = proposal.reviewed_tools.iter()
                .map(|tool| {
                    let policy = crate::application::integrations::manifests::GoogleMcpTool::for_app(&proposal.app, tool.name.as_str());
                    let effect = crate::adapters::http::pages::vault::google_tool_effect(policy.ok(), tool.approval_required);
                    format!("<li>{} · {effect}</li>", escape_html_text(tool.name.as_str()))
                })
                .collect::<String>();
            let sheets = if is_sheets && !proposal.reviewed_sheets.is_empty() {
                let items = proposal
                    .reviewed_sheets
                    .iter()
                    .map(|grant| {
                        let title = verified_titles
                            .get(grant.spreadsheet_id.as_str())
                            .map(|t| format!(" ({})", escape_html_text(t)))
                            .unwrap_or_default();
                        format!(
                            "<li><span class=\"font-mono text-xs\">{}</span>{title} · {}</li>",
                            escape_html_text(grant.spreadsheet_id.as_str()),
                            escape_html_text(grant.tool.as_str()),
                        )
                    })
                    .collect::<String>();
                let digest = proposal
                    .policy_digest
                    .as_ref()
                    .map(|d| format!("<p class=\"font-mono text-xs\">Policy digest: {}</p>", escape_html_text(d.as_str())))
                    .unwrap_or_default();
                format!(
                    "<p>Permitted spreadsheets and tools (this department and all its descendant departments can use these grants):</p><ul>{items}</ul>{digest}"
                )
            } else {
                String::new()
            };
            format!("<p>Workflow runs using this connection may call these reviewed tools.</p><ul>{tools}</ul>{sheets}")
        }
    };
    format!(
        "<p>Unit {} · Connection revision {}</p>{details}<p>Company managers can see the configured account label and status. Workflow results are visible according to the run's access settings.</p>",
        escape_html_text(proposal.unit_name.as_deref().unwrap_or_default()),
        proposal.connection_revision,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmationForm {
    account_revision: String,
    screening_acceptance: Option<AppPolicyDigest>,
    #[serde(default)]
    policy_digest: Option<AppPolicyDigest>,
}
async fn confirm(
    State(bindings): State<Arc<dyn IntegrationBindings>>,
    State(sessions): State<Arc<SessionAuthority>>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Form(form): Form<ConfirmationForm>,
) -> AppResult<Response> {
    let (account, revision) = form
        .account_revision
        .split_once(':')
        .ok_or(IntegrationError::Invalid)?;
    let account = AccountId::new(Uuid::parse_str(account).map_err(|_| IntegrationError::Invalid)?);
    let revision =
        AuthorizationRevision::new(revision.parse().map_err(|_| IntegrationError::Invalid)?)?;
    let owner = verified_owner(&user);
    let proposal = bindings.proposal(&owner, id).await?;
    if let Some(consent) = proposal.google_consent {
        let owner = super::ui_vault_connect::browser(&sessions, &headers).await?;
        bindings
            .confirm_screened_with_digest(
                owner,
                id,
                account,
                revision,
                form.screening_acceptance,
                form.policy_digest,
            )
            .await?;
        if consent == GoogleConsent::Discover {
            return Ok(Html(crate::adapters::http::pages::base_layout(
                "List Google MCP tools",
                &format!(
                    r#"<main id="vault-binding-consent" class="mx-auto max-w-3xl p-6 space-y-3"><h1 class="text-2xl">Discovery consent recorded</h1><p>The company connection is disabled while you list its tools.</p><form method="post" action="/ui/integrations/google-mcp/discover" data-submit="busy-once" data-pending-label="Listing tools…"><input type="hidden" name="proposal" value="{id}"><button type="submit" class="btn btn-primary"><span data-label>List tools</span><span data-progress class="loading loading-spinner loading-xs hidden" aria-hidden="true"></span></button></form></main>"#,
                ),
            )).into_response());
        }
    } else {
        bindings.confirm(owner, id, account, revision).await?;
    }
    Ok(navigate(
        &format!("/ui/profile/vault/{}", account.as_uuid()),
        super::super::auth::is_htmx_request(&headers),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevokeForm {
    expected_revision: i64,
}
async fn revoke(
    State(gateway): State<Arc<dyn IntegrationGateway>>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Form(form): Form<RevokeForm>,
) -> AppResult<Response> {
    gateway
        .revoke_use_grant(
            &verified_owner(&user),
            UseGrantId::new(id),
            GrantRevision::new(form.expected_revision)?,
        )
        .await?;
    Ok(navigate("/ui/profile/vault", false))
}
pub(super) fn grant_content(
    account: AccountId,
    page: &GrantInspection,
    summaries: &std::collections::BTreeMap<UseGrantId, OwnerGrantSummary>,
) -> String {
    let entries = page.grants.iter().map(|grant| {
        let google = crate::application::integrations::manifests::is_google_mcp_app(&grant.app);
        let discovery = google && grant.binding.as_str().starts_with("mcp-discovery/");
        let (button, scope) = if discovery {
            ("Revoke tool discovery", "Discovery consent applies to tool listing. Workflow execution uses separate consent.")
        } else if google {
            ("Revoke workflow access", "Revoking this grant stops workflow access. The company manager can reset setup.")
        } else {
            ("Unbind connection", "")
        };
        let status = if !grant.enabled {
            "Revoked"
        } else if page.unavailable.contains(&grant.id) {
            "Fresh owner consent required"
        } else {
            "Owner consent recorded; current membership and account authorization still apply"
        };
        let summary_html = summaries.get(&grant.id).map(|summary| {
            let unit = summary
                .unit_name
                .as_deref()
                .map(|u| format!(" · Unit {}", escape_html_text(u)))
                .unwrap_or_default();
            let sheets = if summary.reviewed_sheets.is_empty() {
                String::new()
            } else {
                let list = summary
                    .reviewed_sheets
                    .iter()
                    .map(|s| format!("<li>{} · {}</li>", escape_html_text(s.spreadsheet_id.as_str()), escape_html_text(s.tool.as_str())))
                    .collect::<String>();
                format!("<ul>{list}</ul>")
            };
            format!(
                "<p>Company: {} · Connection: {}{unit}</p>{sheets}",
                escape_html_text(&summary.company_name),
                escape_html_text(&summary.connection_slug),
            )
        }).unwrap_or_default();
        format!(
            r#"<li><span>{app}: {destination} — {status}</span>{summary_html}<p>{binding}</p><p>{scope}</p><form method="post" action="/ui/profile/vault/grants/{id}/revoke" hx-post="/ui/profile/vault/grants/{id}/revoke" hx-sync="this:drop"><input type="hidden" name="expected_revision" value="{revision}"><button class="btn btn-sm" type="submit">{button}</button></form></li>"#,
            binding=escape_html_text(grant.binding.as_str()), app=escape_html_text(grant.app.as_str()),
            destination=escape_html_text(grant.destination.as_str()), id=grant.id.as_uuid(), revision=grant.revision.get(),
        )
    }).collect::<String>();
    let next = page
        .next
        .map(|id| {
            format!(
                "<a class=\"link\" href=\"/ui/profile/vault/{}?after={}\">More grants</a>",
                account.as_uuid(),
                id.as_uuid()
            )
        })
        .unwrap_or_default();
    format!(
        "<section class=\"p-6\"><h2>Company grants</h2><ul>{entries}</ul>{next}<a class=\"link\" href=\"/ui/profile/vault/{}\">Account details</a></section>",
        escape_html_attr(&account.as_uuid().to_string())
    )
}

fn navigate(target: &str, htmx: bool) -> Response {
    let mut response = if htmx {
        axum::http::StatusCode::OK.into_response()
    } else {
        Redirect::to(target).into_response()
    };
    if let Ok(value) = target.parse() {
        response.headers_mut().insert("HX-Redirect", value);
    }
    response
}

#[cfg(test)]
#[path = "vault_binding_route_tests.rs"]
mod tests;
