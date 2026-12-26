//! Owner-only Google Picker file selection and server-side Sheets verification routes.
use crate::{
    adapters::{
        http::{
            auth::AuthenticatedUser,
            pages::{self, escape_html_attr, escape_html_text},
            routes::assets,
        },
        integrations::owner::verified_owner,
    },
    app_error::{AppError, AppResult},
    application::integrations::*,
    domain::integrations::*,
    infra::config::GooglePickerClientConfig,
};
use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::header,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<dyn IntegrationGateway>: axum::extract::FromRef<S>,
    Option<GooglePickerClientConfig>: axum::extract::FromRef<S>,
{
    Router::new()
        .route("/ui/profile/vault/{entry_id}/sheets-picker", get(page))
        .route(
            "/ui/profile/vault/{entry_id}/sheets-picker/verify",
            post(verify),
        )
        .route(
            "/ui/profile/vault/{entry_id}/sheets-picker/{spreadsheet_id}/remove",
            post(remove),
        )
        .layer(DefaultBodyLimit::max(8192))
}

#[derive(Deserialize)]
struct PickerQuery {
    notice: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyForm {
    expected_authorization: i64,
    spreadsheet_ids: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveForm {
    expected_authorization: i64,
}

async fn load_sheets_account(
    gateway: &dyn IntegrationGateway,
    owner: &VerifiedOwner,
    id: AccountId,
) -> AppResult<ConnectedAccount> {
    let account = gateway.get_account(owner, id).await?;
    if account.provider_id.as_str() != "google" || account.auth_config_id.as_str() != "sheets_mcp" {
        return Err(AppError::Forbidden(
            "Google Sheets selection applies only to Google Sheets accounts".into(),
        ));
    }
    Ok(account)
}

fn no_store_html(body: String) -> Response {
    let mut response = Html(body).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    response
}

fn no_store_redirect(path: &str) -> Response {
    let mut response = Redirect::to(path).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    response
}

fn parse_submitted_ids(raw: &str) -> IntegrationResult<Vec<SpreadsheetId>> {
    let mut ids = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for token in raw.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let id = SpreadsheetId::parse(token)?;
        if seen.insert(id.clone()) {
            if ids.len() >= MAX_VERIFY_SPREADSHEETS_PER_REQUEST {
                return Err(IntegrationError::Limit);
            }
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(IntegrationError::Invalid);
    }
    Ok(ids)
}

async fn page(
    State(gateway): State<Arc<dyn IntegrationGateway>>,
    State(picker): State<Option<GooglePickerClientConfig>>,
    user: AuthenticatedUser,
    Path(entry_id): Path<Uuid>,
    Query(query): Query<PickerQuery>,
) -> AppResult<Response> {
    let owner = verified_owner(&user);
    let account = load_sheets_account(gateway.as_ref(), &owner, AccountId::new(entry_id)).await?;
    let sheets = gateway
        .list_verified_spreadsheets(&owner, account.id)
        .await?;
    let notice = query.notice.as_deref().and_then(|code| match code {
        "verified" => Some("Selected spreadsheet(s) verified through your Google Sheets account."),
        "removed" => Some("Spreadsheet removed from verified selections."),
        "inaccessible" => Some(
            "One or more selected spreadsheets could not be accessed with this Google account. \
             Ensure you picked them with the same Google account and try again.",
        ),
        "invalid" => Some("Invalid spreadsheet selection. Pick spreadsheets via Google Picker."),
        "conflict" => Some("Account authorization changed; reload and try again."),
        "reconnect" => Some("Reconnect your Google Sheets account before verifying spreadsheets."),
        "limit" => Some("Verified spreadsheet limit reached (maximum 256 per account)."),
        "unavailable" => Some("Google Sheets verification is temporarily unavailable."),
        _ => None,
    });
    let html = render_picker_page(&account, &sheets, picker.as_ref(), notice);
    Ok(no_store_html(html))
}

async fn verify(
    State(gateway): State<Arc<dyn IntegrationGateway>>,
    user: AuthenticatedUser,
    Path(entry_id): Path<Uuid>,
    Form(form): Form<VerifyForm>,
) -> AppResult<Response> {
    let owner = verified_owner(&user);
    let account = load_sheets_account(gateway.as_ref(), &owner, AccountId::new(entry_id)).await?;
    let expected = AuthorizationRevision::new(form.expected_authorization)?;
    let ids = match parse_submitted_ids(&form.spreadsheet_ids) {
        Ok(ids) => ids,
        Err(_) => {
            return Ok(no_store_redirect(&format!(
                "/ui/profile/vault/{entry_id}/sheets-picker?notice=invalid"
            )));
        }
    };
    let work = ConnectWork {
        deadline: chrono::Utc::now() + chrono::Duration::seconds(30),
        cancellation: tokio_util::sync::CancellationToken::new(),
    };
    let notice = match gateway
        .verify_google_spreadsheets(&owner, account.id, expected, ids, work)
        .await
    {
        Ok(_) => "verified",
        Err(IntegrationError::Denied | IntegrationError::Invalid | IntegrationError::NotFound) => {
            "inaccessible"
        }
        Err(IntegrationError::Conflict) => "conflict",
        Err(IntegrationError::Credential) => "reconnect",
        Err(IntegrationError::Limit) => "limit",
        Err(_) => "unavailable",
    };
    Ok(no_store_redirect(&format!(
        "/ui/profile/vault/{entry_id}/sheets-picker?notice={notice}"
    )))
}

async fn remove(
    State(gateway): State<Arc<dyn IntegrationGateway>>,
    user: AuthenticatedUser,
    Path((entry_id, spreadsheet_id)): Path<(Uuid, String)>,
    Form(form): Form<RemoveForm>,
) -> AppResult<Response> {
    let owner = verified_owner(&user);
    let account = load_sheets_account(gateway.as_ref(), &owner, AccountId::new(entry_id)).await?;
    let expected = AuthorizationRevision::new(form.expected_authorization)?;
    let spreadsheet_id = SpreadsheetId::parse(spreadsheet_id)?;
    let notice = match gateway
        .remove_verified_spreadsheet(&owner, account.id, expected, &spreadsheet_id)
        .await
    {
        Ok(()) => "removed",
        Err(IntegrationError::Conflict) => "conflict",
        Err(_) => "invalid",
    };
    Ok(no_store_redirect(&format!(
        "/ui/profile/vault/{entry_id}/sheets-picker?notice={notice}"
    )))
}

fn yaml_entry(sheet: &VerifiedSpreadsheet) -> String {
    let escaped_title = serde_json::to_string(&sheet.title).unwrap_or_else(|_| "\"Sheet\"".into());
    format!("{escaped_title}: \"{}\"", sheet.spreadsheet_id.as_str())
}

fn render_picker_page(
    account: &ConnectedAccount,
    sheets: &[VerifiedSpreadsheet],
    picker: Option<&GooglePickerClientConfig>,
    notice: Option<&str>,
) -> String {
    let account_id = account.id.as_uuid();
    let revision = account.authorization_revision.get();
    let verify_url = format!("/ui/profile/vault/{account_id}/sheets-picker/verify");
    let banner = notice
        .map(|text| {
            format!(
                r#"<p role="status" class="alert mb-4">{}</p>"#,
                escape_html_text(text)
            )
        })
        .unwrap_or_default();

    let (data_attrs, picker_section, picker_scripts) = if account.status != AccountStatus::Ready {
        (
            String::new(),
            r#"<p class="alert mb-4">This Google Sheets account must be connected and ready before selecting spreadsheets.</p>"#
                .to_owned(),
            String::new(),
        )
    } else if let Some(cfg) = picker {
        let attrs = format!(
            r#" data-app-id="{}" data-api-key="{}" data-client-id="{}" data-login-hint="{}""#,
            escape_html_attr(&cfg.app_id),
            escape_html_attr(&cfg.api_key),
            escape_html_attr(&cfg.client_id),
            escape_html_attr(account.metadata.label()),
        );
        let section = format!(
            r##"<section class="mb-6 rounded-box border border-base-300 p-5 space-y-3">
<h2 class="text-lg font-semibold">Select existing spreadsheets</h2>
<p class="text-sm">Open Google Picker with your verified Google account ({email}) to grant file access for this project. Every selected ID is verified server-side through your Google Sheets MCP connection.</p>
<button id="sheets-picker-launch" type="button" class="btn btn-primary">Choose spreadsheets in Google Picker</button>
<p id="sheets-picker-status" role="status" class="text-sm"></p>
<form id="sheets-picker-verify-form" method="post" action="{verify_url}" class="hidden">
  <input type="hidden" name="expected_authorization" value="{revision}">
  <textarea id="sheets-picker-ids" name="spreadsheet_ids"></textarea>
</form>
</section>"##,
            email = escape_html_text(account.metadata.label()),
            verify_url = escape_html_attr(&verify_url),
        );
        let scripts = format!(
            r#"<script async defer src="https://accounts.google.com/gsi/client"></script>
<script async defer src="https://apis.google.com/js/api.js"></script>
<script defer src="{}"></script>"#,
            escape_html_attr(assets::google_sheets_picker_js_url()),
        );
        (attrs, section, scripts)
    } else {
        (
            String::new(),
            r#"<p class="alert mb-4">Google Picker is not configured in this deployment. Set INTEGRATION_GOOGLE_PICKER_APP_ID and INTEGRATION_GOOGLE_PICKER_API_KEY alongside the Google MCP OAuth client to enable browser file selection.</p><p id="sheets-picker-status" role="status" class="text-sm"></p>"#
                .to_owned(),
            format!(
                r#"<script defer src="{}"></script>"#,
                escape_html_attr(assets::google_sheets_picker_js_url()),
            ),
        )
    };

    let rows = if sheets.is_empty() {
        r#"<p class="text-sm opacity-70">No verified spreadsheets yet. Choose spreadsheets with Google Picker above.</p>"#
            .to_owned()
    } else {
        let items = sheets
            .iter()
            .map(|sheet| {
                let mapping = yaml_entry(sheet);
                let remove_url = format!(
                    "/ui/profile/vault/{account_id}/sheets-picker/{}/remove",
                    sheet.spreadsheet_id.as_str()
                );
                format!(
                    r##"<li class="flex flex-wrap items-center justify-between gap-2 rounded border border-base-300 p-3">
  <div>
    <p class="font-medium">{title}</p>
    <p class="font-mono text-xs break-all">{id}</p>
    <pre class="font-mono text-xs mt-1">{mapping}</pre>
  </div>
  <div class="flex gap-2">
    <button type="button" class="btn btn-sm" data-copy-text="{copy_attr}">Copy YAML entry</button>
    <form method="post" action="{remove_url}">
      <input type="hidden" name="expected_authorization" value="{revision}">
      <button type="submit" class="btn btn-sm">Remove</button>
    </form>
  </div>
</li>"##,
                    title = escape_html_text(&sheet.title),
                    id = escape_html_text(sheet.spreadsheet_id.as_str()),
                    mapping = escape_html_text(&mapping),
                    copy_attr = escape_html_attr(&mapping),
                    remove_url = escape_html_attr(&remove_url),
                )
            })
            .collect::<String>();
        let all_yaml = sheets.iter().map(yaml_entry).collect::<Vec<_>>().join("\n");
        format!(
            r##"<div class="mb-3"><button type="button" class="btn btn-sm" data-copy-text="{all_attr}">Copy all YAML mappings</button></div>
<ul class="space-y-3">{items}</ul>"##,
            all_attr = escape_html_attr(&all_yaml),
        )
    };

    let body = format!(
        r##"<main id="google-sheets-picker-root" hx-history="false" class="mx-auto max-w-3xl p-6 lg:p-10"{data_attrs}>
<p class="mb-4"><a class="link" href="/ui/profile/vault/{account_id}">Back to Vault account</a></p>
<h1 class="mb-2 text-2xl font-bold">Google Sheets files</h1>
<p class="mb-4 text-sm">Account: {label}</p>
{banner}{picker_section}
<section class="rounded-box border border-base-300 p-5 space-y-3">
  <h2 class="text-lg font-semibold">Verified spreadsheets</h2>
  <p class="text-xs opacity-70">Verified metadata only (title and spreadsheet ID). Cell contents are never displayed here.</p>
  {rows}
</section>
</main>{picker_scripts}"##,
        label = escape_html_text(account.metadata.label()),
    );
    pages::base_layout("Google Sheets files", &body)
}
