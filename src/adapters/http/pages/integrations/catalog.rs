//! The `/ui/integrations` catalog page: connector search and entries, personal accounts.
use super::*;

/// Active company HTTP connection paired with its imported OpenAPI/GraphQL operations.
pub struct HttpConnectionSummary {
    pub connection: HttpConnection,
    pub operations: Vec<GeneratedConnectionOperation>,
    pub gateway_operations: Vec<String>,
}

/// Manager-scoped MCP directory install context shared identically by the full page and HTMX
/// catalog search fragment.
pub struct McpInstallUiContext<'a> {
    pub can_install_mcp: bool,
    pub mcp_directory_configured: bool,
    pub managed_units: &'a [ManagedUnit],
    pub default_unit: Option<Uuid>,
}

/// Summary of one deployment-configured external connector gateway.
pub struct ExternalGatewaySummary {
    pub kind: ExternalGatewayKind,
    pub origin: String,
    pub has_discovery_key: bool,
}

/// View model for `GET /ui/integrations`.
pub struct IntegrationsCatalogPage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub companies: &'a [Company],
    pub company: &'a Company,
    pub can_administer: bool,
    pub mcp_install: McpInstallUiContext<'a>,
    pub configured_gateways: &'a [ExternalGatewaySummary],
    pub query: &'a str,
    pub category: &'a str,
    pub entries: &'a [CatalogEntry],
    pub connectable_apps: &'a [ConnectApp],
    pub personal_accounts: &'a [ConnectedAccount],
    pub http_connections: &'a [HttpConnectionSummary],
    pub mcp_connections: &'a [CompanyMcpConnection],
    pub notice: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// Supported category filter chips for `/ui/integrations`.
pub const CATALOG_CATEGORIES: &[(&str, &str)] = &[
    ("", "All"),
    ("email", "Email"),
    ("calendar", "Calendar"),
    ("crm", "CRM"),
    ("payments", "Payments"),
    ("issue_tracking", "Issue Tracking"),
    ("docs", "Docs"),
    ("code", "Code"),
    ("mcp", "MCP Directory"),
    ("custom", "Custom OpenAPI / GraphQL"),
];

pub fn integrations_catalog_page(page: &IntegrationsCatalogPage<'_>) -> String {
    let content = integrations_catalog_content(page);
    ui_shell(&UiShell {
        title: "Integrations Catalog",
        user: page.user,
        company: Some(page.company),
        section: UiSection::Companies,
        content: &content,
    })
}

pub fn integrations_catalog_content(page: &IntegrationsCatalogPage<'_>) -> String {
    let mut out = String::with_capacity(12_288);
    let company_id = page.company.id;
    let company_name = escape_html_text(&page.company.name);

    let subtitle = if page.can_administer {
        format!(
            "Browse first-party SaaS connectors, MCP directories, external gateways, and custom OpenAPI/GraphQL imports for <strong>{company_name}</strong>."
        )
    } else if page.mcp_install.can_install_mcp {
        format!(
            "Connect your private SaaS accounts or install and review MCP servers for your managed units in <strong>{company_name}</strong>."
        )
    } else {
        format!(
            "Connect your private SaaS accounts for <strong>{company_name}</strong>. Company connections and approval rules are managed by company administrators."
        )
    };

    let _ = write!(
        out,
        r##"<main id="integrations-workspace" class="min-w-0 flex-1 overflow-y-auto p-6 lg:p-10">
<div class="mx-auto max-w-5xl space-y-6">
<header class="flex flex-wrap items-center justify-between gap-4 border-b border-base-300 pb-4">
  <div>
    <h1 class="text-2xl font-bold">Integrations Catalog</h1>
    <p class="text-sm opacity-70">{subtitle}</p>
  </div>
  <div class="flex flex-wrap items-center gap-2">
    <a class="btn btn-sm btn-ghost" href="/ui/profile/vault">Personal Vault</a>
    <a class="btn btn-sm btn-ghost" href="/ui/integrations/messaging?company_id={company_id}">Messaging Integrations</a>
  </div>
</header>"##,
    );

    if page.companies.len() > 1 {
        out.push_str(
            r##"<nav aria-label="Company switcher" class="flex flex-wrap items-center gap-2 text-sm"><span class="opacity-70">Company:</span>"##,
        );
        for candidate in page.companies {
            let active_class = if candidate.id == company_id {
                "btn btn-xs btn-primary"
            } else {
                "btn btn-xs btn-ghost"
            };
            let _ = write!(
                out,
                r##"<a class="{active_class}" href="/ui/integrations?company_id={}">{}</a>"##,
                candidate.id,
                escape_html_text(&candidate.name),
            );
        }
        out.push_str("</nav>");
    }

    if let Some(notice) = page.notice {
        let _ = write!(
            out,
            r##"<div role="status" class="alert alert-success text-sm">{}</div>"##,
            escape_html_text(notice)
        );
    }
    if let Some(error) = page.error {
        let _ = write!(
            out,
            r##"<div role="alert" class="alert alert-error text-sm">{}</div>"##,
            escape_html_text(error)
        );
    }

    // 1. Searchable catalog section
    render_catalog_section(
        &mut out,
        company_id,
        page.query,
        page.category,
        page.entries,
        page.connectable_apps,
        &page.mcp_install,
    );

    // 2. Personal Vault accounts (strictly scoped to signed-in user)
    render_personal_accounts_section(&mut out, page.personal_accounts);

    // 3. Managed MCP connections (visible to unit managers AND company admins)
    if page.mcp_install.can_install_mcp {
        render_mcp_connections_section(&mut out, company_id, page.mcp_connections);
    }

    // 4. Company-admin-only HTTP connections, external gateways, and OpenAPI/GraphQL wizard
    if page.can_administer {
        render_company_connections_section(&mut out, company_id, page.http_connections);
        if !page.configured_gateways.is_empty() {
            render_external_gateways_section(
                &mut out,
                company_id,
                page.configured_gateways,
                page.http_connections,
            );
        }
        render_spec_import_wizard(&mut out, company_id, page.http_connections);
    } else {
        out.push_str(
            r##"<section id="company-connections-readonly" class="rounded-box border border-base-300 p-5 space-y-2">
  <h2 class="text-lg font-semibold">Company Connections &amp; Governance</h2>
  <p class="text-sm opacity-70">Only company administrators can connect external gateways, register company HTTP connections, import OpenAPI or GraphQL specifications, or change per-operation approval defaults.</p>
</section>"##,
        );
    }

    out.push_str("</div></main>");
    out
}

pub(super) fn render_catalog_section(
    out: &mut String,
    company_id: Uuid,
    query: &str,
    category: &str,
    entries: &[CatalogEntry],
    connectable_apps: &[ConnectApp],
    mcp_install: &McpInstallUiContext<'_>,
) {
    let _ = write!(
        out,
        r##"<section id="integrations-catalog" class="rounded-box border border-base-300 p-5 space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h2 class="text-lg font-semibold">Connector Catalog</h2>
      <p class="text-xs opacity-70">Every connector pins its exact HTTPS origin. Credentials are stored encrypted in your personal vault and never shared with models or company administrators.</p>
    </div>
  </div>
  <form method="get" action="/ui/integrations" hx-get="/ui/integrations/catalog" hx-sync="this:replace" hx-target="#catalog-results" hx-swap="outerHTML" hx-indicator="#catalog-loading" class="grid grid-cols-1 gap-3 md:grid-cols-3">
    <input type="hidden" name="company_id" value="{company_id}">
    <label class="block text-sm">
      <span class="block text-xs opacity-70">Search connectors</span>
      <input class="input w-full" type="search" name="q" value="{query_attr}" placeholder="Search Gmail, HubSpot, Stripe, GitHub, MCP..." maxlength="128">
    </label>
    <label class="block text-sm">
      <span class="block text-xs opacity-70">Category</span>
      <select class="select w-full" name="category">"##,
        query_attr = escape_html_attr(query),
    );
    for (value, label) in CATALOG_CATEGORIES {
        let selected = if category.eq_ignore_ascii_case(value) {
            " selected"
        } else {
            ""
        };
        let _ = write!(
            out,
            r##"<option value="{value}"{selected}>{label}</option>"##,
            value = escape_html_attr(value),
            label = escape_html_text(label),
        );
    }
    out.push_str(
        r##"</select>
    </label>
    <div class="flex items-end gap-2">
      <button class="btn btn-primary btn-sm" type="submit">Filter</button>
      <span id="catalog-loading" class="htmx-indicator text-xs opacity-70" role="status">Updating catalog...</span>
    </div>
  </form>"##,
    );

    out.push_str(&catalog_results_fragment(
        company_id,
        category,
        entries,
        connectable_apps,
        mcp_install,
    ));
    out.push_str("</section>");
}

/// HTMX fragment rendered for `GET /ui/integrations/catalog` and embedded in `GET /ui/integrations`.
pub fn catalog_results_fragment(
    company_id: Uuid,
    category: &str,
    entries: &[CatalogEntry],
    connectable_apps: &[ConnectApp],
    mcp_install: &McpInstallUiContext<'_>,
) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str(r##"<div id="catalog-results" class="grid grid-cols-1 gap-4 md:grid-cols-2">"##);

    if category.eq_ignore_ascii_case("custom") {
        out.push_str(
            r##"<article class="rounded-box border border-base-300 bg-base-100 p-4 space-y-3">
  <div class="flex items-center justify-between gap-2">
    <h3 class="font-semibold">Custom OpenAPI 3.x / GraphQL API</h3>
    <span class="badge badge-outline badge-sm">Custom Spec</span>
  </div>
  <p class="text-sm opacity-70">Paste an OpenAPI 3.x YAML/JSON document, GraphQL SDL, or fetch a public HTTPS spec URL to generate deterministic workflow and agent operations pinned to one HTTPS origin.</p>
  <a class="btn btn-primary btn-sm" href="#spec-import-wizard">Open import wizard</a>
</article>"##,
        );
    } else if entries.is_empty() {
        out.push_str(
            r##"<p class="text-sm opacity-70">No connectors match your search filter. Try clearing the search box or import a custom OpenAPI/GraphQL specification below.</p>"##,
        );
    } else {
        for entry in entries {
            let configured = connectable_apps
                .iter()
                .find(|app| app.id.as_str() == entry.entry_id);
            render_catalog_entry_card(&mut out, company_id, entry, configured, mcp_install);
        }
    }

    out.push_str("</div>");
    out
}

pub(super) fn render_catalog_entry_card(
    out: &mut String,
    company_id: Uuid,
    entry: &CatalogEntry,
    configured_app: Option<&ConnectApp>,
    mcp_install: &McpInstallUiContext<'_>,
) {
    let source_badge = match entry.source_kind {
        CatalogSourceKind::FirstPartyManifest => "First-party",
        CatalogSourceKind::McpDirectory => "MCP Directory",
        CatalogSourceKind::ExternalGateway { gateway } => gateway.display_name(),
    };
    let auth_label = auth_modes_label(&entry.auth_modes);
    let origins = entry.install_preview.pinned_origins.join(", ");
    let scopes = if let Some(app) = configured_app.filter(|app| !app.requested_scopes.is_empty()) {
        app.requested_scopes.join(" ")
    } else if entry.capabilities.is_empty() {
        "Default connection scope".to_string()
    } else {
        entry.capabilities.join(", ")
    };

    let is_oauth = entry
        .auth_modes
        .iter()
        .any(|m| matches!(m, CatalogAuthMode::OAuth2Pkce));
    let static_app_id = if entry.source_kind == CatalogSourceKind::FirstPartyManifest
        && entry.auth_modes.iter().any(|m| {
            matches!(
                m,
                CatalogAuthMode::BearerToken
                    | CatalogAuthMode::BasicAuth
                    | CatalogAuthMode::ApiKeyHeader { .. }
            )
        }) {
        Some(entry.entry_id.as_str())
    } else {
        entry.auth_modes.iter().find_map(|m| match m {
            CatalogAuthMode::BearerToken | CatalogAuthMode::BasicAuth => Some("static-bearer"),
            CatalogAuthMode::ApiKeyHeader { .. } => Some("static-api-key"),
            _ => None,
        })
    };

    let _ = write!(
        out,
        r##"<article class="rounded-box border border-base-300 bg-base-100 p-4 space-y-3" data-catalog-entry="{id_attr}">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h3 class="font-semibold">{name}</h3>
    <div class="flex flex-wrap items-center gap-1">
      <span class="badge badge-ghost badge-sm">{category}</span>
      <span class="badge badge-outline badge-sm">{source_badge}</span>
    </div>
  </div>
  <p class="text-sm opacity-70">{description}</p>
  <dl class="space-y-1 text-xs">
    <div><dt class="inline font-medium">Authentication:</dt> <dd class="inline">{auth_label}</dd></div>
    <div><dt class="inline font-medium">Pinned HTTPS origin:</dt> <dd class="inline font-mono break-all">{origins}</dd></div>
    <div><dt class="inline font-medium">Scopes:</dt> <dd class="inline font-mono break-all">{scopes}</dd></div>
  </dl>"##,
        id_attr = escape_html_attr(&entry.entry_id),
        name = escape_html_text(&entry.display_name),
        category = escape_html_text(&entry.category),
        source_badge = escape_html_text(source_badge),
        description = escape_html_text(&entry.description),
        auth_label = escape_html_text(&auth_label),
        origins = escape_html_text(&origins),
        scopes = escape_html_text(&scopes),
    );

    if entry.source_kind == CatalogSourceKind::FirstPartyManifest
        && entry.install_preview.connection_kind
            == crate::application::integrations::catalog::CatalogConnectionKind::Mcp
    {
        if configured_app.is_some() {
            if mcp_install.can_install_mcp {
                render_mcp_install_form(
                    out,
                    company_id,
                    entry,
                    mcp_install,
                    "/ui/integrations/google-mcp/install",
                );
            }
            out.push_str(r#"<a class="link text-xs" href="/ui/profile/vault">Connect your private account</a>"#);
        } else {
            out.push_str(r#"<p role="status">OAuth client not configured</p>"#);
        }
    } else if is_oauth {
        let consent_href = {
            let mut qs = url::form_urlencoded::Serializer::new(String::new());
            qs.append_pair("company_id", &company_id.to_string());
            qs.append_pair("app", &entry.entry_id);
            qs.append_pair("destination", &entry.verified_origin);
            if !entry.capabilities.is_empty() {
                qs.append_pair("scopes", &entry.capabilities.join(" "));
            }
            format!("/ui/profile/vault/connect?{}", qs.finish())
        };
        if configured_app.is_some() {
            let _ = write!(
                out,
                r##"<div class="flex flex-wrap items-center gap-2">
  <form method="post" action="/ui/profile/vault/apps/{app_attr}/connect" hx-post="/ui/profile/vault/apps/{app_attr}/connect" hx-sync="this:drop" hx-disabled-elt="find button">
    <input type="hidden" name="return_target" value="/ui/integrations">
    <button class="btn btn-primary btn-sm" type="submit">Connect {name}</button>
  </form>
  <a class="btn btn-ghost btn-xs" href="{consent_attr}">Review consent details</a>
</div>"##,
                app_attr = escape_html_attr(&entry.entry_id),
                consent_attr = escape_html_attr(&consent_href),
                name = escape_html_text(&entry.display_name),
            );
        } else {
            let _ = write!(
                out,
                r##"<div class="flex flex-wrap items-center gap-2">
  <span class="badge badge-warning badge-sm">OAuth client not configured</span>
  <a class="link text-xs" href="{consent_attr}">Consent preview</a>
</div>"##,
                consent_attr = escape_html_attr(&consent_href),
            );
        }
    } else if let Some(vault_app) = static_app_id {
        let default_key = sanitize_key(&entry.entry_id);
        let _ = write!(
            out,
            r##"<details class="rounded-box border border-base-300 bg-base-200 p-3">
  <summary class="cursor-pointer text-sm font-medium">Connect {name} with static credential</summary>
  <form method="post" action="/ui/integrations/static-connect" hx-disabled-elt="find button" class="mt-3 space-y-2">
    <input type="hidden" name="company_id" value="{company_id}">
    <input type="hidden" name="app" value="{vault_app}">
    <input type="hidden" name="destination" value="{origin_attr}">
    <p class="text-xs opacity-70">Pinned destination origin: <span class="font-mono break-all">{origin_text}</span>. Stored encrypted in your private vault and never shown back.</p>
    <label class="block text-xs">Vault key<input class="input w-full" name="key" value="{default_key}" maxlength="128" required autocomplete="off"></label>
    <label class="block text-xs">Label<input class="input w-full" name="label" value="{name_attr} credential" maxlength="256" required></label>
    <label class="block text-xs">Secret token or API key<input class="input w-full" type="password" name="value" maxlength="16384" required autocomplete="off" spellcheck="false"></label>
    <button class="btn btn-primary btn-sm" type="submit">Save to personal vault</button>
  </form>
</details>"##,
            name = escape_html_text(&entry.display_name),
            name_attr = escape_html_attr(&entry.display_name),
            origin_attr = escape_html_attr(&entry.verified_origin),
            origin_text = escape_html_text(&entry.verified_origin),
            default_key = escape_html_attr(&default_key),
        );
    } else if entry.source_kind == CatalogSourceKind::McpDirectory
        && mcp_install.can_install_mcp
        && mcp_install.mcp_directory_configured
    {
        render_mcp_install_form(
            out,
            company_id,
            entry,
            mcp_install,
            "/ui/integrations/mcp-directory/install",
        );
    }

    out.push_str("</article>");
}

fn render_mcp_install_form(
    out: &mut String,
    company_id: Uuid,
    entry: &CatalogEntry,
    mcp_install: &McpInstallUiContext<'_>,
    action: &'static str,
) {
    let default_slug = sanitize_key(&entry.entry_id);
    let _ = write!(
        out,
        r##"<form method="post" action="{action}" data-submit="busy-once" data-pending-label="Installing connection…" class="rounded-box border border-base-300 bg-base-200 p-3 space-y-2">
  <input type="hidden" name="company_id" value="{company_id}">
  <input type="hidden" name="entry_id" value="{entry_id_attr}">
  <label class="block text-xs">Connection slug<input class="input input-sm w-full" name="slug" value="{slug_attr}" maxlength="64" required></label>"##,
        entry_id_attr = escape_html_attr(&entry.entry_id),
        slug_attr = escape_html_attr(&default_slug),
    );
    if mcp_install.managed_units.len() > 1 {
        out.push_str(
            r##"<label class="block text-xs">Unit<select class="select select-sm w-full" name="unit_id">"##,
        );
        for unit in mcp_install.managed_units {
            let unit_uuid = unit.id.as_uuid();
            let selected = if mcp_install.default_unit == Some(unit_uuid) {
                " selected"
            } else {
                ""
            };
            let _ = write!(
                out,
                r##"<option value="{id}"{selected}>{name}</option>"##,
                id = unit_uuid,
                name = escape_html_text(&unit.name),
            );
        }
        out.push_str("</select></label>");
    } else if let Some(unit_id) = mcp_install
        .default_unit
        .or_else(|| mcp_install.managed_units.first().map(|u| u.id.as_uuid()))
    {
        let _ = write!(
            out,
            r##"<input type="hidden" name="unit_id" value="{unit_id}">"##
        );
    }
    out.push_str(
        r##"<p class="text-xs opacity-70">Installs disabled with zero tool grants. Review discovered tools before enabling.</p>
  <button class="btn btn-primary btn-sm" type="submit"><span data-label>Install pending tool review</span><span data-progress class="loading loading-spinner loading-xs hidden" aria-hidden="true"></span></button>
</form>"##,
    );
}

pub(super) fn render_personal_accounts_section(
    out: &mut String,
    personal_accounts: &[ConnectedAccount],
) {
    out.push_str(
        r##"<section id="personal-vault-grants" class="rounded-box border border-base-300 p-5 space-y-3">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h2 class="text-lg font-semibold">Your Personal Vault Accounts</h2>
      <p class="text-xs opacity-70">Only your own connected accounts are visible here. Inspect or revoke company grants from your personal vault at any time.</p>
    </div>
    <a class="btn btn-sm btn-ghost" href="/ui/profile/vault">Manage vault</a>
  </div>"##,
    );

    if personal_accounts.is_empty() {
        out.push_str(
            r##"<p class="text-sm opacity-70">You have not saved any private vault accounts yet.</p>"##,
        );
    } else {
        out.push_str(r##"<div class="grid grid-cols-1 gap-3 md:grid-cols-2">"##);
        for account in personal_accounts {
            let (status_badge, status_text) = match account.status {
                AccountStatus::Ready => ("badge-success", "Ready"),
                AccountStatus::ReconnectRequired => ("badge-warning", "Reconnect required"),
                AccountStatus::Disconnected => ("badge-ghost", "Disconnected"),
            };
            let _ = write!(
                out,
                r##"<div class="rounded-box border border-base-300 p-3 space-y-1">
  <div class="flex items-center justify-between gap-2">
    <span class="font-medium text-sm">{label}</span>
    <span class="badge {status_badge} badge-sm">{status_text}</span>
  </div>
  <p class="font-mono text-xs opacity-70">{key} · {provider}</p>
  <p class="text-xs"><a class="link" href="/ui/profile/vault/{id}">Inspect &amp; revoke company grants</a></p>
</div>"##,
                label = escape_html_text(account.metadata.label()),
                key = escape_html_text(account.key.as_str()),
                provider = escape_html_text(account.provider_id.as_str()),
                id = account.id.as_uuid(),
            );
        }
        out.push_str("</div>");
    }

    out.push_str("</section>");
}
