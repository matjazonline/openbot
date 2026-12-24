//! The in-chat card fragment and the vault connect and secret consent pages.
use super::*;

/// Renders an in-chat `ConnectAppCard` or `RequestSecretCard` natively inside `/ui` Mailbox /
/// Rooms as a CSP-safe server-rendered HTMX card fragment with zero inline scripts.
///
/// Always invoked from the trusted structured `messages.interactive_prompt` column (never parsed
/// from message body text, preserving finding 02 #3).
pub fn render_chat_integration_card(prompt: &InteractivePrompt) -> String {
    let badge = match prompt.kind {
        InteractivePromptKind::ConnectAppCard => {
            r##"<span class="badge badge-outline badge-sm">Connect App</span>"##
        }
        InteractivePromptKind::RequestSecretCard => {
            r##"<span class="badge badge-warning badge-sm">Protected Credential</span>"##
        }
        InteractivePromptKind::HumanDecision | InteractivePromptKind::ActionApproval => {
            r##"<span class="badge badge-ghost badge-sm">Approval</span>"##
        }
    };

    let mut out = String::with_capacity(1024);
    let _ = write!(
        out,
        r##"<article class="rounded-box border border-base-300 bg-base-100 p-4 space-y-3" data-interactive-prompt="{prompt_id}" data-prompt-kind="{kind}">
  <header class="flex flex-wrap items-center justify-between gap-2">
    <h3 class="font-semibold text-base">{title}</h3>
    {badge}
  </header>
  <p class="text-sm opacity-70">{summary}</p>"##,
        prompt_id = prompt.prompt_id.as_uuid(),
        kind = escape_html_attr(prompt.kind.as_str()),
        title = escape_html_text(&prompt.title),
        summary = escape_html_text(&prompt.summary_markdown),
    );

    if !prompt.metadata.is_empty() {
        out.push_str(r##"<dl class="space-y-1 text-xs">"##);
        for pair in &prompt.metadata {
            let _ = write!(
                out,
                r##"<div><dt class="inline font-medium">{}:</dt> <dd class="inline font-mono break-all">{}</dd></div>"##,
                escape_html_text(&pair.key),
                escape_html_text(&pair.value),
            );
        }
        out.push_str("</dl>");
    }

    out.push_str(r##"<div class="flex flex-wrap items-center gap-2">"##);
    for action in &prompt.actions {
        let btn_class = match action.style {
            crate::entities::transport::InteractiveActionStyle::Primary => "btn btn-primary btn-sm",
            crate::entities::transport::InteractiveActionStyle::Danger => "btn btn-sm",
            crate::entities::transport::InteractiveActionStyle::Secondary => "btn btn-ghost btn-sm",
        };
        if let Some(url) = &action.action_url {
            let _ = write!(
                out,
                r##"<a class="{btn_class}" href="{href}">{label}</a>"##,
                href = escape_html_attr(url),
                label = escape_html_text(&action.label),
            );
        } else {
            let _ = write!(
                out,
                r##"<span class="badge badge-outline badge-sm">{label}</span>"##,
                label = escape_html_text(&action.label),
            );
        }
    }
    out.push_str("</div></article>");
    out
}

/// View model for `GET /ui/profile/vault/connect` (in-chat `ConnectAppCard` landing screen).
pub struct VaultConnectConsentPage<'a> {
    pub card_session: Option<Uuid>,
    pub google_proposal:
        Option<&'a crate::application::use_cases::integration_binding::BindingProposal>,
    pub company_id: Uuid,
    pub company_name: &'a str,
    pub app_slug: &'a str,
    pub destination: &'a str,
    pub scopes: &'a str,
    pub oauth_connectable: bool,
    pub ready_accounts: &'a [ConnectedAccount],
    pub proposal_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub correlation: Option<&'a str>,
    pub return_target: &'a str,
    pub notice: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub fn vault_connect_consent_page(view: &VaultConnectConsentPage<'_>) -> String {
    let mut body = String::with_capacity(2048);
    let _ = write!(
        body,
        r##"<main id="vault-connect-consent" class="mx-auto max-w-3xl p-6 space-y-5">
  <header class="space-y-1 border-b border-base-300 pb-4">
    <h1 class="text-2xl font-bold">Connect {app}</h1>
    <p class="text-sm opacity-70">Review exact company and destination origin before authorizing access.</p>
  </header>
  <dl class="rounded-box border border-base-300 bg-base-100 p-4 space-y-1 text-sm">
    <div><dt class="inline font-semibold">Company:</dt> <dd class="inline">{company}</dd></div>
    <div><dt class="inline font-semibold">App:</dt> <dd class="inline font-mono">{app}</dd></div>
    <div><dt class="inline font-semibold">Pinned HTTPS destination:</dt> <dd class="inline font-mono break-all">{destination}</dd></div>
    <div><dt class="inline font-semibold">Requested scopes:</dt> <dd class="inline font-mono break-all">{scopes}</dd></div>
  </dl>"##,
        app = escape_html_text(view.app_slug),
        company = escape_html_text(view.company_name),
        destination = escape_html_text(view.destination),
        scopes = escape_html_text(if view.scopes.trim().is_empty() {
            "Default app scopes"
        } else {
            view.scopes
        }),
    );

    if let Some(notice) = view.notice {
        let _ = write!(
            body,
            r##"<div role="status" class="alert alert-success text-sm">{}</div>"##,
            escape_html_text(notice)
        );
    }
    if let Some(error) = view.error {
        let _ = write!(
            body,
            r##"<div role="alert" class="alert alert-error text-sm">{}</div>"##,
            escape_html_text(error)
        );
    }

    let app_id = crate::domain::integrations::AppId::parse(view.app_slug);
    let google = app_id
        .as_ref()
        .is_ok_and(crate::application::integrations::manifests::is_google_mcp_app);
    let acceptance = app_id
        .map(|app| super::super::vault::google_screening_acceptance(&app))
        .unwrap_or_default();
    if let Some(proposal) = view.google_proposal {
        let _ = write!(
            body,
            "<section aria-label=\"Reviewed tools\"><p>Unit {} · Connection {} · Revision {}</p><ul>",
            escape_html_text(proposal.unit_name.as_deref().unwrap_or_default()),
            proposal.connection,
            proposal.connection_revision
        );
        for tool in &proposal.reviewed_tools {
            let policy = crate::application::integrations::manifests::GoogleMcpTool::for_app(
                &proposal.app,
                tool.name.as_str(),
            );
            let effect =
                super::super::vault::google_tool_effect(policy.ok(), tool.approval_required);
            let _ = write!(
                body,
                "<li>{} · {effect}</li>",
                escape_html_text(tool.name.as_str())
            );
        }
        body.push_str("</ul></section>");
    }

    if view.oauth_connectable {
        let _ = write!(
            body,
            r##"<section class="rounded-box border border-base-300 p-4 space-y-3">
  <h2 class="font-semibold">Step 1: Authorize via OAuth</h2>
  <p class="text-xs opacity-70">Sign in directly with the provider. Tokens are encrypted in your personal vault and never shared with models or company administrators.</p>
  <form method="post" action="/ui/profile/vault/apps/{app_attr}/connect" hx-post="/ui/profile/vault/apps/{app_attr}/connect" hx-sync="this:drop" hx-disabled-elt="find button">
    <input type="hidden" name="return_target" value="{return_attr}">{acceptance}
    <button class="btn btn-primary btn-sm" type="submit">Start OAuth consent for {app}</button>
  </form>
</section>"##,
            app_attr = escape_html_attr(view.app_slug),
            return_attr = escape_html_attr(view.return_target),
            app = escape_html_text(view.app_slug),
        );
    }

    if !view.ready_accounts.is_empty() {
        let _ = write!(
            body,
            r##"<section class="rounded-box border border-base-300 p-4 space-y-3">
  <h2 class="font-semibold">Authorize &amp; Resume Workflow</h2>
  <form method="post" action="/ui/profile/vault/connect/confirm" hx-disabled-elt="find button" class="space-y-3">
    <input type="hidden" name="company_id" value="{company_id}">
    <input type="hidden" name="app" value="{app_attr}">
    <input type="hidden" name="destination" value="{dest_attr}">
    <input type="hidden" name="proposal_id" value="{proposal_id}">
    <input type="hidden" name="run_id" value="{run_id}">
    <input type="hidden" name="correlation" value="{correlation}">
    <input type="hidden" name="card_session" value="{card_session}">{acceptance}
    <label class="block text-sm">Select your connected vault account
      <select class="select w-full" name="account_revision" required>"##,
            company_id = view.company_id,
            app_attr = escape_html_attr(view.app_slug),
            dest_attr = escape_html_attr(view.destination),
            proposal_id = view
                .proposal_id
                .map(|id| id.to_string())
                .unwrap_or_default(),
            run_id = view.run_id.map(|id| id.to_string()).unwrap_or_default(),
            correlation = escape_html_attr(view.correlation.unwrap_or("")),
            card_session = view
                .card_session
                .map(|id| id.to_string())
                .unwrap_or_default(),
        );
        for account in view.ready_accounts {
            let _ = write!(
                body,
                r##"<option value="{id}:{rev}">{label} ({key})</option>"##,
                id = account.id.as_uuid(),
                rev = account.authorization_revision.get(),
                label = escape_html_text(account.metadata.label()),
                key = escape_html_text(account.key.as_str()),
            );
        }
        body.push_str(
            r##"</select>
    </label>
    <button class="btn btn-primary btn-sm" type="submit">Confirm access &amp; resume</button>
  </form>
</section>"##,
        );
    } else if google && view.notice.is_none() {
        body.push_str(
            r##"<p class="text-xs opacity-70">The private account used for discovery is unavailable. Ask the company manager to reset setup and request consent again.</p>"##,
        );
    } else if !google {
        body.push_str(
            r##"<p class="text-xs opacity-70">No ready private account for this app yet. Complete OAuth authorization above or save a credential in your personal vault.</p>"##,
        );
    }

    let _ = write!(
        body,
        r##"<p class="text-xs"><a class="link" href="/ui/integrations?company_id={}">Back to Integrations Catalog</a> · <a class="link" href="/ui/profile/vault">Personal Vault</a></p></main>"##,
        view.company_id,
    );

    base_layout("Connect app", &body)
}

/// View model for `GET/POST /ui/profile/vault/request-secret` (`request_secret` protected flow).
pub struct VaultRequestSecretPage<'a> {
    pub company_id: Uuid,
    pub company_name: &'a str,
    pub key: &'a str,
    pub app: &'a str,
    pub label: &'a str,
    pub destination: &'a str,
    pub proposal_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub correlation: Option<&'a str>,
    pub notice: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub fn vault_request_secret_page(view: &VaultRequestSecretPage<'_>) -> String {
    let mut body = String::with_capacity(2048);
    let _ = write!(
        body,
        r##"<main id="vault-request-secret" class="mx-auto max-w-3xl p-6 space-y-5">
  <header class="space-y-1 border-b border-base-300 pb-4">
    <h1 class="text-2xl font-bold">Provide Protected Credential</h1>
    <p class="text-sm opacity-70">Secrets submitted here are encrypted directly in your personal vault and never stored in chat transcripts, workflow logs, model context, or audit events.</p>
  </header>
  <dl class="rounded-box border border-base-300 bg-base-100 p-4 space-y-1 text-sm">
    <div><dt class="inline font-semibold">Company:</dt> <dd class="inline">{company}</dd></div>
    <div><dt class="inline font-semibold">Pinned HTTPS destination:</dt> <dd class="inline font-mono break-all">{destination}</dd></div>
    <div><dt class="inline font-semibold">Authentication mode:</dt> <dd class="inline font-mono">{app}</dd></div>
  </dl>"##,
        company = escape_html_text(view.company_name),
        destination = escape_html_text(view.destination),
        app = escape_html_text(view.app),
    );

    if let Some(notice) = view.notice {
        let _ = write!(
            body,
            r##"<div role="status" class="alert alert-success text-sm">{}</div>"##,
            escape_html_text(notice)
        );
    }
    if let Some(error) = view.error {
        let _ = write!(
            body,
            r##"<div role="alert" class="alert alert-error text-sm">{}</div>"##,
            escape_html_text(error)
        );
    }

    let _ = write!(
        body,
        r##"<form method="post" action="/ui/profile/vault/request-secret" hx-disabled-elt="find button" class="rounded-box border border-base-300 p-5 space-y-3">
    <input type="hidden" name="company_id" value="{company_id}">
    <input type="hidden" name="app" value="{app_attr}">
    <input type="hidden" name="destination" value="{dest_attr}">
    <input type="hidden" name="proposal_id" value="{proposal_id}">
    <input type="hidden" name="run_id" value="{run_id}">
    <input type="hidden" name="correlation" value="{correlation}">
    <label class="block text-sm">Vault key
      <input class="input w-full" name="key" value="{key_attr}" maxlength="128" required autocomplete="off">
    </label>
    <label class="block text-sm">Label
      <input class="input w-full" name="label" value="{label_attr}" maxlength="256" required>
    </label>
    <label class="block text-sm">Secret value
      <input class="input w-full" type="password" name="value" value="" maxlength="16384" required autocomplete="off" spellcheck="false">
    </label>
    <button class="btn btn-primary btn-sm" type="submit">Save encrypted credential &amp; resume</button>
  </form>
  <p class="text-xs"><a class="link" href="/ui/profile/vault">Personal Vault</a> · <a class="link" href="/ui/integrations?company_id={company_id}">Integrations Catalog</a></p>
</main>"##,
        company_id = view.company_id,
        app_attr = escape_html_attr(view.app),
        dest_attr = escape_html_attr(view.destination),
        proposal_id = view
            .proposal_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        run_id = view.run_id.map(|id| id.to_string()).unwrap_or_default(),
        correlation = escape_html_attr(view.correlation.unwrap_or("")),
        key_attr = escape_html_attr(view.key),
        label_attr = escape_html_attr(view.label),
    );

    base_layout("Provide protected credential", &body)
}
