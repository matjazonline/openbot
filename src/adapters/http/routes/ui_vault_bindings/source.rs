use super::*;

pub(in crate::adapters::http::routes) async fn page(
    State(bindings): State<Arc<dyn IntegrationBindings>>,
    State(gateway): State<Arc<dyn IntegrationGateway>>,
    user: AuthenticatedUser,
    Path(target): Path<BindingTarget>,
) -> AppResult<Html<String>> {
    let current = bindings.source_info(user.id, target).await?;
    let apps = gateway.binding_apps().await?;
    let choices = apps
        .iter()
        .filter(|app| {
            app.purposes.contains(&target.kind.purpose())
                && current
                    .google_setup
                    .as_ref()
                    .is_none_or(|setup| setup.app == app.id)
                && (app.destinations.is_empty() || app.destinations.contains(&current.destination))
        })
        .map(|app| {
            format!(
                "<option value=\"{}\">{}</option>",
                escape_html_attr(app.id.as_str()),
                escape_html_text(app.id.as_str())
            )
        })
        .collect::<String>();
    let google_reset_required = current
        .google_setup
        .as_ref()
        .is_some_and(|setup| setup.phase != GoogleSetupPhase::Pending && !setup.reconfirm_pending)
        && !matches!(&current.source, CurrentCredentialSource::Vault { status: Some(status), .. }
            if status.status == AccountStatus::Ready && status.authorization_current && status.grant_enabled);
    let configured = match &current.source {
        CurrentCredentialSource::Owned => {
            "<p>This connection uses its own authentication settings.</p>".to_owned()
        }
        CurrentCredentialSource::Vault {
            account,
            status: None,
        } => format!(
            "<p>Configured vault account: {account}. Account or consent is unavailable.</p>",
            account = account.as_uuid()
        ),
        CurrentCredentialSource::Vault {
            status: Some(status),
            ..
        } => {
            let account_status = match status.status {
                AccountStatus::Ready if google_reset_required => "Confirmation required",
                AccountStatus::Ready => "Ready",
                AccountStatus::ReconnectRequired => "Reconnect required",
                AccountStatus::Disconnected => "Disconnected",
            };
            format!(
                "<p>Configured account: {} · {} · {}. {}</p>",
                escape_html_text(&status.label),
                escape_html_text(status.app.as_str()),
                account_status,
                if status.status == AccountStatus::Ready
                    && status.authorization_current
                    && status.grant_enabled
                {
                    "Owner consent recorded."
                } else {
                    "Fresh owner confirmation is required."
                }
            )
        }
    };
    let setup = current.google_setup.as_ref();
    let review = setup
        .filter(|setup| {
            !google_reset_required
                && (matches!(
                    setup.phase,
                    GoogleSetupPhase::Discovered | GoogleSetupPhase::Reviewed
                ) || (crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app)
                    && setup.phase == GoogleSetupPhase::Active))
        })
        .map(|setup| {
            let label = if setup.phase == GoogleSetupPhase::Active {
                "Edit files & tools"
            } else {
                "Review discovered tools"
            };
            format!(
                r#"<a class="btn btn-primary" href="/ui/integrations/google-mcp/{}/review?company_id={}">{label}</a>"#,
                target.connection, target.company,
            )
        })
        .unwrap_or_default();
    let sheets_summary = setup
        .filter(|setup| {
            crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app)
                && !setup.reviewed_sheets.is_empty()
        })
        .map(|setup| {
            let items = setup
                .reviewed_sheets
                .iter()
                .map(|grant| {
                    format!(
                        "<li class=\"font-mono text-xs\">{} · {}</li>",
                        escape_html_text(grant.spreadsheet_id.as_str()),
                        escape_html_text(grant.tool.as_str()),
                    )
                })
                .collect::<String>();
            format!(
                r#"<section class="rounded-box border border-base-300 p-4 space-y-2"><h2 class="font-semibold">Granted spreadsheets on this connection</h2><ul>{items}</ul></section>"#
            )
        })
        .unwrap_or_default();
    let (purpose, button) = match setup.map(|setup| setup.phase) {
        Some(GoogleSetupPhase::Pending) => (
            "Share the next page with the account owner. Their confirmation allows the disabled connection to list tools.",
            "Request discovery consent",
        ),
        Some(GoogleSetupPhase::Reviewed) => (
            "Share the next page with the same account owner. Their confirmation enables the reviewed tools.",
            "Request final consent",
        ),
        Some(_) => ("", ""),
        None => (
            "The next page lists your compatible accounts and asks you to confirm this company's use. Selecting an app does not grant access.",
            "Choose private account",
        ),
    };
    let form = if google_reset_required || button.is_empty() {
        String::new()
    } else if choices.is_empty() {
        "<p>No registered app supports this connection type.</p>".to_owned()
    } else {
        format!(
            r#"<form data-submit="busy-once" data-pending-label="Requesting confirmation…" method="post" action="/ui/profile/vault/binding-proposals" class="space-y-3"><input type="hidden" name="company" value="{company}"><input type="hidden" name="connection" value="{connection}"><input type="hidden" name="kind" value="{kind}"><input type="hidden" name="expected_revision" value="{revision}"><label class="block">App<select class="select w-full" name="app" required>{choices}</select></label><p>{purpose}</p><button class="btn btn-primary" type="submit"><span data-label>{button}</span><span data-progress class="loading loading-spinner loading-xs hidden" aria-hidden="true"></span></button></form>"#,
            company = target.company,
            connection = target.connection,
            kind = target.kind.as_str(),
            revision = current.revision
        )
    };
    let phase = if google_reset_required {
        r#"<p role="status">Reset setup to request fresh owner consent.</p>"#
    } else {
        match setup.map(|setup| setup.phase) {
            Some(GoogleSetupPhase::Pending) => {
                r#"<p role="status">Disabled · Waiting for owner consent to list tools</p>"#
            }
            Some(GoogleSetupPhase::Discovering) => {
                r#"<p role="status">Disabled · Waiting for the account owner to list tools</p>"#
            }
            Some(GoogleSetupPhase::Discovered) => {
                r#"<p role="status">Disabled · Tools ready for review</p>"#
            }
            Some(GoogleSetupPhase::Reviewed) if setup.is_some_and(|s| s.reconfirm_pending) => {
                r#"<p role="status">Disabled · Policy edited — waiting for fresh owner consent</p>"#
            }
            Some(GoogleSetupPhase::Reviewed) => {
                r#"<p role="status">Disabled · Waiting for final owner consent</p>"#
            }
            Some(GoogleSetupPhase::Active) => {
                r#"<p role="status">Final owner consent recorded</p>"#
            }
            None => "",
        }
    };
    let reset = setup.filter(|setup| setup.phase != GoogleSetupPhase::Pending).map(|_| format!(
        r#"<form method="post" action="/ui/integrations/google-mcp/{}/reset" data-submit="busy-once" data-pending-label="Resetting setup…"><input type="hidden" name="company_id" value="{}"><input type="hidden" name="expected_revision" value="{}"><p>Reset setup if tool discovery was interrupted, a request expires, or the owner reconnects. Reset disables the connection and clears the tool review.</p><button class="btn btn-sm" type="submit"><span data-label>Reset setup</span><span data-progress class="loading loading-spinner loading-xs hidden" aria-hidden="true"></span></button></form>"#,
        target.connection, target.company, current.revision,
    )).unwrap_or_default();
    let content = format!(
        r#"<main class="mx-auto max-w-3xl p-6 space-y-4"><h1 class="text-2xl">Credential source</h1><p>Exact destination: {}</p>{phase}{configured}{sheets_summary}{review}{form}{reset}<a class="link" href="/ui/profile/vault">Manage your private accounts</a></main>"#,
        escape_html_text(current.destination.as_str())
    );
    Ok(Html(crate::adapters::http::pages::base_layout(
        "Credential source",
        &content,
    )))
}
