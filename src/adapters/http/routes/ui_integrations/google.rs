use super::*;
use crate::{
    adapters::http::{pages::base_layout, session::SessionAuthority},
    application::{
        use_cases::integration_binding::{
            BindingKind, BindingTarget, GoogleSetupPhase, IntegrationBindings,
        },
        workflow::mcp::{GoogleCatalogReview, GoogleToolReview},
    },
};
use axum::{extract::State, http::HeaderMap};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DiscoveryForm {
    proposal: Uuid,
}

pub(super) async fn discover(
    workspace: IntegrationsWorkspace,
    State(sessions): State<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Form(form): Form<DiscoveryForm>,
) -> AppResult<Response> {
    let owner = super::super::ui_vault_connect::browser(&sessions, &headers).await?;
    let found = workspace
        .mcp_use_cases
        .refresh_google(workspace.user.id, owner, form.proposal)
        .await?;
    Ok(no_store_html(
        StatusCode::OK,
        base_layout(
            "Tools available for review",
            &format!(
                r#"<main class="mx-auto max-w-3xl p-6 space-y-3"><h1 class="text-2xl">Tool discovery complete</h1><p>The company manager can review {} available tools. The connection is disabled.</p><a class="link" href="/ui/profile/vault">Return to private vault</a></main>"#,
                found.discovered_tools.len(),
            ),
        ),
    ))
}

#[derive(Deserialize)]
pub(super) struct ReviewQuery {
    pub(super) company_id: Uuid,
}

pub(super) async fn review_page(
    workspace: IntegrationsWorkspace,
    State(bindings): State<Arc<dyn IntegrationBindings>>,
    Path(connection_id): Path<Uuid>,
    Query(query): Query<ReviewQuery>,
) -> AppResult<Response> {
    use crate::adapters::http::pages::{escape_html_attr, escape_html_text};
    use crate::application::integrations::manifests::GoogleMcpTool;

    let current = workspace
        .mcp_use_cases
        .get(workspace.user.id, query.company_id, connection_id)
        .await?;
    let source = bindings
        .source_info(
            workspace.user.id,
            BindingTarget {
                company: query.company_id,
                connection: connection_id,
                kind: BindingKind::Mcp,
            },
        )
        .await?;
    let setup = source.google_setup.ok_or(IntegrationError::Denied)?;
    let is_sheets = crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app);
    let phase_ok = matches!(
        setup.phase,
        GoogleSetupPhase::Discovered | GoogleSetupPhase::Reviewed
    ) || (is_sheets && setup.phase == GoogleSetupPhase::Active);
    if source.revision != current.revision || !phase_ok {
        return Err(IntegrationError::Conflict.into());
    }
    let previous = workspace
        .workflow
        .mcp_operations()
        .reviewed_mcp_operations(
            CompanyId::new(query.company_id),
            WorkflowActor::authenticated(workspace.user.id)?,
            McpOperationRead {
                connection: connection_id,
                catalog_revision: current.revision,
                selection: McpOperationSelection::Page { after: None },
            },
        )
        .await?;
    let mut html = String::new();
    let mut approval_options = String::new();
    use std::fmt::Write as _;
    for tool in &current.discovered_tools {
        let policy = GoogleMcpTool::for_app(&setup.app, tool.name.as_str())?;
        let previous = previous
            .operations
            .iter()
            .find(|item| item.operation.tool.contract.name.as_str() == tool.name.as_str());
        let checked = if previous.is_some() { " checked" } else { "" };
        let version = previous
            .map(|item| item.version.to_string())
            .unwrap_or_default();
        let name = escape_html_text(tool.name.as_str());
        let input = escape_html_text(&tool.input_schema.to_string());
        let output = escape_html_text(
            &tool
                .output_schema
                .as_ref()
                .ok_or(IntegrationError::Denied)?
                .to_string(),
        );
        let approval_required = previous.map_or(policy.approval_required(), |item| {
            item.operation.approval_required
        });
        let effect = match (policy.read_only(), approval_required) {
            (true, _) => "Read",
            (false, true) => "Write with approval",
            (false, false) => "Write without approval",
        };
        if policy == GoogleMcpTool::CreateDraft {
            let checked_opt = if approval_required { "" } else { " checked" };
            let _ = write!(
                approval_options,
                r#"<label class="block"><input class="checkbox" type="checkbox" name="draft_without_approval" value="true"{checked_opt}> Allow creating drafts without approval</label>"#
            );
        } else if policy == GoogleMcpTool::AppendValues {
            let checked_opt = if approval_required { "" } else { " checked" };
            let _ = write!(
                approval_options,
                r#"<label class="block"><input class="checkbox" type="checkbox" name="append_values_without_approval" value="true"{checked_opt}> Auto-allow append_values without approval (defaults to Require approval)</label>"#
            );
        } else if policy == GoogleMcpTool::UpdateValues {
            let checked_opt = if approval_required { "" } else { " checked" };
            let _ = write!(
                approval_options,
                r#"<label class="block"><input class="checkbox" type="checkbox" name="update_values_without_approval" value="true"{checked_opt}> Auto-allow update_values without approval (defaults to Require approval)</label>"#
            );
        }
        let _ = write!(
            html,
            r#"<fieldset class="border border-base-300 p-3"><legend class="font-medium">{name}</legend><label><input class="checkbox" type="checkbox" name="selection" value="{}:{version}"{checked}> Allow {name}</label><p>{effect}</p><p>{}</p><details><summary>Input and output schemas</summary><h2>Input</h2><pre class="whitespace-pre-wrap">{input}</pre><h2>Output</h2><pre class="whitespace-pre-wrap">{output}</pre></details></fieldset>"#,
            escape_html_attr(tool.name.as_str()),
            escape_html_text(&tool.description)
        );
    }
    let owner_notice = if is_sheets {
        if setup.phase == GoogleSetupPhase::Active {
            "Saving changes to an active Google Sheets connection disables it immediately and invalidates prior consent until the spreadsheet owner confirms the new revision."
        } else {
            "The spreadsheet owner will confirm the reviewed tools and per-file grants before the connection is enabled."
        }
    } else {
        "The mailbox or calendar owner will confirm the reviewed tools before the connection is enabled."
    };
    let sheet_grants_field = if is_sheets {
        let existing = setup
            .reviewed_sheets
            .iter()
            .map(|grant| format!("{}:{}", grant.spreadsheet_id.as_str(), grant.tool.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            r#"<fieldset class="border border-base-300 p-3 space-y-2"><legend class="font-medium">Granted spreadsheet and tool pairs</legend><p class="text-sm">Enter one <code>spreadsheet_id:tool_name</code> pair per line (max 128 pairs, 32 spreadsheets). Only files granted on this connection appear here.</p><textarea class="textarea w-full font-mono" name="sheet_grants" rows="6" required>{}</textarea></fieldset>"#,
            escape_html_text(&existing),
        )
    } else {
        String::new()
    };
    let page = format!(
        r#"<main class="mx-auto max-w-3xl p-6 space-y-4"><h1 class="text-2xl">Review Google MCP tools</h1><p>{slug} · {endpoint} · Catalogue revision {revision}</p><p>{owner_notice}</p><form method="post" class="space-y-3" action="/ui/integrations/google-mcp/{connection_id}/review" data-submit="busy-once" data-pending-label="Saving tool review…"><input type="hidden" name="company_id" value="{company}"><input type="hidden" name="expected_revision" value="{revision}">{html}{sheet_grants_field}{approval_options}<button type="submit" class="btn btn-primary"><span data-label>Save reviewed tools</span><span data-progress class="loading loading-spinner loading-xs hidden" aria-hidden="true"></span></button></form><a class="link" href="/ui/companies/{company}/connection-credentials/mcp/{connection_id}">Return to setup</a></main>"#,
        slug = escape_html_text(current.slug.as_str()),
        endpoint = escape_html_text(current.endpoint.as_str()),
        company = query.company_id,
        revision = current.revision,
    );
    Ok(no_store_html(
        StatusCode::OK,
        base_layout("Review Google MCP tools", &page),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewForm {
    company_id: Uuid,
    expected_revision: i64,
    selection: Vec<String>,
    #[serde(default)]
    draft_without_approval: bool,
    #[serde(default)]
    append_values_without_approval: bool,
    #[serde(default)]
    update_values_without_approval: bool,
    #[serde(default)]
    sheet_grants: String,
}

fn parse_sheet_grants(
    raw: &str,
) -> AppResult<Vec<crate::application::integrations::sheets::GoogleSheetGrant>> {
    use crate::application::integrations::sheets::GoogleSheetGrant;
    use crate::domain::integrations::SpreadsheetId;
    let mut grants = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (id, tool) = line.split_once(':').ok_or(IntegrationError::Invalid)?;
        let spreadsheet_id = SpreadsheetId::parse(id.trim())?;
        let tool = McpToolName::try_from(tool.trim().to_owned()).map_err(AppError::BadRequest)?;
        grants.push(GoogleSheetGrant {
            spreadsheet_id,
            tool,
        });
    }
    Ok(grants)
}

pub(super) async fn review_submit(
    workspace: IntegrationsWorkspace,
    Path(connection): Path<Uuid>,
    Form(form): Form<ReviewForm>,
) -> AppResult<Response> {
    let tools = form
        .selection
        .iter()
        .map(|selected| {
            let (name, version) = selected.split_once(':').ok_or(IntegrationError::Invalid)?;
            let name = McpToolName::try_from(name.to_owned()).map_err(AppError::BadRequest)?;
            let expected_version = if version.is_empty() {
                None
            } else {
                Some(Uuid::parse_str(version).map_err(|_| IntegrationError::Invalid)?)
            };
            let approval_required = match name.as_str() {
                "create_draft" => !form.draft_without_approval,
                "create_event" => true,
                "append_values" => !form.append_values_without_approval,
                "update_values" => !form.update_values_without_approval,
                _ => false,
            };
            Ok(GoogleToolReview {
                name,
                expected_version,
                approval_required,
            })
        })
        .collect::<AppResult<_>>()?;
    let sheet_grants = parse_sheet_grants(&form.sheet_grants)?;
    let saved = workspace
        .workflow
        .mcp_operations()
        .review_google_catalog(
            CompanyId::new(form.company_id),
            WorkflowActor::authenticated(workspace.user.id)?,
            GoogleCatalogReview {
                connection,
                catalog_revision: form.expected_revision,
                tools,
                sheet_grants,
            },
        )
        .await;
    match saved {
        Ok(()) => {}
        Err(AppError::Conflict(_)) => {
            let company = form.company_id;
            return Ok(no_store_html(
                StatusCode::CONFLICT,
                base_layout(
                    "Google MCP review changed",
                    &format!(
                        r#"<main class="mx-auto max-w-3xl p-6 space-y-3"><h1 class="text-2xl">Google MCP review changed</h1><p role="alert">Reload the latest tool catalogue before saving your review.</p><a class="btn" href="/ui/integrations/google-mcp/{connection}/review?company_id={company}">Review again</a><a class="link" href="/ui/companies/{company}/connection-credentials/mcp/{connection}">Return to setup</a></main>"#,
                    ),
                ),
            ));
        }
        Err(error) => return Err(error),
    }
    Ok(no_store_redirect(&format!(
        "/ui/companies/{}/connection-credentials/mcp/{connection}",
        form.company_id
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResetForm {
    company_id: Uuid,
    expected_revision: i64,
}

pub(super) async fn reset(
    workspace: IntegrationsWorkspace,
    State(bindings): State<Arc<dyn IntegrationBindings>>,
    Path(connection): Path<Uuid>,
    Form(form): Form<ResetForm>,
) -> AppResult<Response> {
    bindings
        .reset_google(
            workspace.user.id,
            form.company_id,
            connection,
            form.expected_revision,
        )
        .await?;
    Ok(no_store_redirect(&format!(
        "/ui/companies/{}/connection-credentials/mcp/{connection}",
        form.company_id
    )))
}
