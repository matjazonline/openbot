//! Server-rendered HTMX authoring workspace for `/ui/integrations`, OpenAPI/GraphQL import
//! preview wizard, in-chat `ConnectAppCard` / `RequestSecretCard` fragments, and authenticated
//! `/ui/profile/vault/connect` & `/ui/profile/vault/request-secret` consent screens.
//!
//! Strictly CSP-safe (zero inline scripts or event handlers), escapes every untrusted text node
//! and attribute value, uses only daisyUI v5 / Tailwind classes already compiled in `assets/app.css`,
//! and never reflects submitted secrets in rendered markup.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use uuid::Uuid;

use super::{
    MailboxUser, UiSection, UiShell, base_layout, escape_html_attr, escape_html_text, ui_shell,
};
use crate::{
    application::{
        integrations::{
            ConnectApp,
            catalog::{CatalogAuthMode, CatalogEntry, CatalogSourceKind},
            spec_import::{GeneratedConnectionOperation, ParsedSpecPreview, SpecFormat},
        },
        workflow::http::HttpConnection,
    },
    domain::{
        entities::{
            company::Company,
            mcp::CompanyMcpConnection,
            transport::{InteractivePrompt, InteractivePromptKind},
        },
        integrations::{AccountStatus, ConnectedAccount},
    },
};

/// Active company HTTP connection paired with its imported OpenAPI/GraphQL operations.
pub struct HttpConnectionSummary {
    pub connection: HttpConnection,
    pub operations: Vec<GeneratedConnectionOperation>,
}

/// View model for `GET /ui/integrations`.
pub struct IntegrationsCatalogPage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub companies: &'a [Company],
    pub company: &'a Company,
    pub can_manage: bool,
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

    let subtitle = if page.can_manage {
        format!(
            "Browse first-party SaaS connectors, MCP directories, and custom OpenAPI/GraphQL imports for <strong>{company_name}</strong>."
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
    );

    // 2. Personal Vault accounts (strictly scoped to signed-in user)
    render_personal_accounts_section(&mut out, page.personal_accounts);

    // 3. Manager-only company HTTP & MCP connections, operation approval toggles, and OpenAPI/GraphQL wizard
    if page.can_manage {
        render_company_connections_section(
            &mut out,
            company_id,
            page.http_connections,
            page.mcp_connections,
        );
        render_spec_import_wizard(&mut out, company_id, page.http_connections);
    } else {
        out.push_str(
            r##"<section id="company-connections-readonly" class="rounded-box border border-base-300 p-5 space-y-2">
  <h2 class="text-lg font-semibold">Company Connections &amp; Governance</h2>
  <p class="text-sm opacity-70">Only company administrators can register company HTTP/MCP connections, import OpenAPI or GraphQL specifications, or change per-operation approval defaults.</p>
</section>"##,
        );
    }

    out.push_str("</div></main>");
    out
}

fn render_catalog_section(
    out: &mut String,
    company_id: Uuid,
    query: &str,
    category: &str,
    entries: &[CatalogEntry],
    connectable_apps: &[ConnectApp],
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
  <form method="get" action="/ui/integrations" hx-get="/ui/integrations/catalog" hx-target="#catalog-results" hx-swap="outerHTML" hx-indicator="#catalog-loading" class="grid grid-cols-1 gap-3 md:grid-cols-3">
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
    ));
    out.push_str("</section>");
}

/// HTMX fragment rendered for `GET /ui/integrations/catalog` and embedded in `GET /ui/integrations`.
pub fn catalog_results_fragment(
    company_id: Uuid,
    category: &str,
    entries: &[CatalogEntry],
    connectable_apps: &[ConnectApp],
) -> String {
    let mut out = String::with_capacity(4096);
    let configured_oauth: BTreeSet<&str> =
        connectable_apps.iter().map(|app| app.id.as_str()).collect();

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
            render_catalog_entry_card(&mut out, company_id, entry, &configured_oauth);
        }
    }

    out.push_str("</div>");
    out
}

fn render_catalog_entry_card(
    out: &mut String,
    company_id: Uuid,
    entry: &CatalogEntry,
    configured_oauth: &BTreeSet<&str>,
) {
    let source_badge = match entry.source_kind {
        CatalogSourceKind::FirstPartyManifest => "First-party",
        CatalogSourceKind::McpDirectory => "MCP Directory",
        CatalogSourceKind::ExternalGateway { gateway } => gateway.display_name(),
    };
    let auth_label = auth_modes_label(&entry.auth_modes);
    let origins = entry.install_preview.pinned_origins.join(", ");
    let scopes = if entry.capabilities.is_empty() {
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

    if is_oauth {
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
        if configured_oauth.contains(entry.entry_id.as_str()) {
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
    }

    out.push_str("</article>");
}

fn render_personal_accounts_section(out: &mut String, personal_accounts: &[ConnectedAccount]) {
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

fn render_company_connections_section(
    out: &mut String,
    company_id: Uuid,
    http_connections: &[HttpConnectionSummary],
    mcp_connections: &[CompanyMcpConnection],
) {
    let _ = write!(
        out,
        r##"<section id="company-connections" class="rounded-box border border-base-300 p-5 space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h2 class="text-lg font-semibold">Company HTTP &amp; MCP Connections</h2>
      <p class="text-xs opacity-70">Configure per-operation approval defaults (Auto-allow vs. Require approval) and review pinned HTTPS destinations.</p>
    </div>
    <a class="btn btn-xs btn-ghost" href="/ui/companies/{company_id}/http-connections">HTTP connection settings</a>
  </div>"##,
    );

    if http_connections.is_empty() {
        out.push_str(
            r##"<p class="text-sm opacity-70">No company HTTP connections registered yet. Use the OpenAPI/GraphQL import wizard below to create one and import operations.</p>"##,
        );
    } else {
        out.push_str(r##"<div class="space-y-4">"##);
        for summary in http_connections {
            let conn = &summary.connection;
            let status_badge = if conn.enabled {
                r##"<span class="badge badge-success badge-sm">Enabled</span>"##
            } else {
                r##"<span class="badge badge-warning badge-sm">Disabled</span>"##
            };
            let _ = write!(
                out,
                r##"<article class="rounded-box border border-base-300 bg-base-100 p-4 space-y-3" data-http-connection="{conn_id}">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h3 class="font-semibold text-base">{slug}</h3>
      <p class="font-mono text-xs opacity-70">{origin}</p>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      {status_badge}
      <span class="badge badge-outline badge-sm">Access level {level}</span>
      <a class="link text-xs" href="/ui/companies/{company_id}/connection-credentials/http/{conn_id}">Credential binding</a>
    </div>
  </div>"##,
                conn_id = conn.id,
                slug = escape_html_text(conn.slug.as_str()),
                origin = escape_html_text(conn.origin.as_str()),
                level = conn.access_level.as_i16(),
            );

            if summary.operations.is_empty() {
                out.push_str(
                    r##"<p class="text-xs opacity-70">No OpenAPI or GraphQL operations imported on this connection yet.</p>"##,
                );
            } else {
                out.push_str(r##"<div class="space-y-2">"##);
                for op in &summary.operations {
                    let effect_badge = if op.read_only {
                        r##"<span class="badge badge-outline badge-sm">Read</span>"##
                    } else {
                        r##"<span class="badge badge-warning badge-sm">Mutating</span>"##
                    };
                    let approval_badge = if op.requires_approval {
                        r##"<span class="badge badge-warning badge-sm">Require approval</span>"##
                    } else {
                        r##"<span class="badge badge-success badge-sm">Auto-allow</span>"##
                    };
                    let next_approval = if op.requires_approval {
                        "false"
                    } else {
                        "true"
                    };
                    let toggle_label = if op.requires_approval {
                        "Switch to Auto-allow"
                    } else {
                        "Switch to Require approval"
                    };
                    let _ = write!(
                        out,
                        r##"<div class="rounded-box border border-base-300 bg-base-200 p-3 flex flex-wrap items-center justify-between gap-3" data-operation-slug="{slug_attr}">
  <div class="space-y-1">
    <div class="flex flex-wrap items-center gap-2">
      <span class="badge badge-ghost badge-sm font-mono">{method}</span>
      <span class="font-mono text-xs font-semibold">{slug_text}</span>
      {effect_badge}
      {approval_badge}
    </div>
    <p class="font-mono text-xs opacity-70">{path}</p>
    <p class="text-xs opacity-70">{description}</p>
  </div>
  <form method="post" action="/ui/integrations/http-connections/{conn_id}/operations/{slug_attr}/approval" hx-disabled-elt="find button">
    <input type="hidden" name="company_id" value="{company_id}">
    <input type="hidden" name="expected_revision" value="{revision}">
    <input type="hidden" name="requires_approval" value="{next_approval}">
    <button class="btn btn-xs btn-ghost" type="submit">{toggle_label}</button>
  </form>
</div>"##,
                        slug_attr = escape_html_attr(op.operation_slug.as_str()),
                        slug_text = escape_html_text(op.operation_slug.as_str()),
                        method = escape_html_text(op.method.as_str()),
                        path = escape_html_text(&op.path_template),
                        description = escape_html_text(&op.description),
                        conn_id = conn.id,
                        revision = conn.revision,
                    );
                }
                out.push_str("</div>");
            }
            out.push_str("</article>");
        }
        out.push_str("</div>");
    }

    if !mcp_connections.is_empty() {
        out.push_str(
            r##"<div class="space-y-2"><h3 class="font-semibold text-sm">Company MCP Connections</h3><div class="grid grid-cols-1 gap-3 md:grid-cols-2">"##,
        );
        for mcp in mcp_connections {
            let status_badge = if mcp.enabled {
                r##"<span class="badge badge-success badge-sm">Enabled</span>"##
            } else {
                r##"<span class="badge badge-warning badge-sm">Disabled</span>"##
            };
            let _ = write!(
                out,
                r##"<div class="rounded-box border border-base-300 p-3 space-y-1">
  <div class="flex items-center justify-between gap-2">
    <span class="font-medium text-sm">{slug}</span>
    {status_badge}
  </div>
  <p class="font-mono text-xs opacity-70 break-all">{endpoint}</p>
</div>"##,
                slug = escape_html_text(mcp.slug.as_str()),
                endpoint = escape_html_text(mcp.endpoint.as_str()),
            );
        }
        out.push_str("</div></div>");
    }

    out.push_str("</section>");
}

fn render_spec_import_wizard(
    out: &mut String,
    company_id: Uuid,
    http_connections: &[HttpConnectionSummary],
) {
    let _ = write!(
        out,
        r##"<section id="spec-import-wizard" class="rounded-box border border-base-300 p-5 space-y-4">
  <div>
    <h2 class="text-lg font-semibold">OpenAPI / GraphQL Tool Import Wizard</h2>
    <p class="text-xs opacity-70">Paste an OpenAPI 3.x YAML/JSON spec or GraphQL SDL/introspection JSON, or fetch a public HTTPS URL (SSRF-protected, zero redirects, 2 MiB max). Read operations default to Auto-allow; mutating operations default to Require approval.</p>
  </div>
  <form method="post" action="/ui/integrations/spec/preview" hx-post="/ui/integrations/spec/preview" hx-target="#spec-import-preview" hx-swap="outerHTML" hx-indicator="#spec-preview-loading" hx-disabled-elt="find button" class="space-y-3">
    <input type="hidden" name="company_id" value="{company_id}">
    <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
      <label class="block text-sm">
        <span class="block text-xs opacity-70">Target HTTP connection</span>
        <select class="select w-full" name="connection_id">
          <option value="">Create new HTTP connection below</option>"##,
    );
    for summary in http_connections {
        let _ = write!(
            out,
            r##"<option value="{id}">{slug} ({origin})</option>"##,
            id = summary.connection.id,
            slug = escape_html_text(summary.connection.slug.as_str()),
            origin = escape_html_text(summary.connection.origin.as_str()),
        );
    }
    out.push_str(
        r##"</select>
      </label>
      <label class="block text-sm">
        <span class="block text-xs opacity-70">Specification format</span>
        <select class="select w-full" name="format">
          <option value="auto">Auto-detect</option>
          <option value="openapi">OpenAPI 3.x (YAML / JSON)</option>
          <option value="graphql_sdl">GraphQL SDL</option>
          <option value="graphql_introspection">GraphQL Introspection JSON</option>
        </select>
      </label>
    </div>
    <div class="grid grid-cols-1 gap-3 md:grid-cols-3">
      <label class="block text-sm">
        <span class="block text-xs opacity-70">New connection slug (if creating)</span>
        <input class="input w-full" name="new_connection_slug" placeholder="billing-api" maxlength="64">
      </label>
      <label class="block text-sm">
        <span class="block text-xs opacity-70">Pinned HTTPS origin (required when creating a new connection)</span>
        <input class="input w-full" name="approved_origin" placeholder="https://api.example.com" maxlength="2048">
      </label>
      <label class="block text-sm">
        <span class="block text-xs opacity-70">GraphQL endpoint path (optional)</span>
        <input class="input w-full" name="graphql_path" placeholder="/graphql" maxlength="256">
      </label>
    </div>
    <label class="block text-sm">
      <span class="block text-xs opacity-70">Public HTTPS spec URL (optional — leave blank to paste spec below)</span>
      <input class="input w-full" type="url" name="spec_url" placeholder="https://api.example.com/openapi.json" maxlength="2048">
    </label>
    <label class="block text-sm">
      <span class="block text-xs opacity-70">Raw OpenAPI YAML/JSON or GraphQL SDL / Introspection JSON</span>
      <textarea class="textarea w-full font-mono text-xs" name="spec_text" rows="6" placeholder="openapi: 3.1.0 ..."></textarea>
    </label>
    <div class="flex flex-wrap items-center gap-3">
      <button class="btn btn-primary btn-sm" type="submit">Preview discovered operations</button>
      <span id="spec-preview-loading" class="htmx-indicator text-xs opacity-70" role="status">Parsing specification...</span>
    </div>
  </form>
  <div id="spec-import-preview"></div>
</section>"##,
    );
}

/// View model for rendering the HTMX OpenAPI/GraphQL preview fragment (`#spec-import-preview`).
pub struct SpecImportPreviewView<'a> {
    pub company_id: Uuid,
    pub connection_id: Option<Uuid>,
    pub expected_revision: Option<i64>,
    pub new_connection_slug: &'a str,
    pub approved_origin: &'a str,
    pub format_value: &'a str,
    pub graphql_path: &'a str,
    pub spec_url: &'a str,
    pub spec_text: &'a str,
    pub spec_digest: &'a str,
    pub preview: &'a ParsedSpecPreview,
}

pub fn spec_import_preview_fragment(view: &SpecImportPreviewView<'_>) -> String {
    let mut out = String::with_capacity(4096);
    let read_ops: Vec<&GeneratedConnectionOperation> = view
        .preview
        .operations
        .iter()
        .filter(|op| op.read_only)
        .collect();
    let write_ops: Vec<&GeneratedConnectionOperation> = view
        .preview
        .operations
        .iter()
        .filter(|op| !op.read_only)
        .collect();
    let format_label = match view.preview.format {
        SpecFormat::OpenApiJson => "OpenAPI 3.x (JSON)",
        SpecFormat::OpenApiYaml => "OpenAPI 3.x (YAML)",
        SpecFormat::GraphQlSdl => "GraphQL SDL",
        SpecFormat::GraphQlIntrospectionJson => "GraphQL Introspection JSON",
    };

    let _ = write!(
        out,
        r##"<div id="spec-import-preview" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h3 class="font-semibold text-base">Preview: {title}</h3>
      <p class="text-xs opacity-70">{format_label} · Pinned HTTPS origin: <span class="font-mono">{origin}</span> · {total} operations discovered ({reads} read, {writes} mutating)</p>
    </div>
  </div>
  <form method="post" action="/ui/integrations/spec/commit" hx-disabled-elt="find button" class="space-y-4">
    <input type="hidden" name="company_id" value="{company_id}">
    <input type="hidden" name="connection_id" value="{conn_id}">
    <input type="hidden" name="expected_revision" value="{revision}">
    <input type="hidden" name="new_connection_slug" value="{new_slug}">
    <input type="hidden" name="approved_origin" value="{origin_attr}">
    <input type="hidden" name="format" value="{format_val}">
    <input type="hidden" name="graphql_path" value="{graphql_path}">
    <input type="hidden" name="spec_url" value="{spec_url}">
    <input type="hidden" name="spec_digest" value="{spec_digest}">
    <textarea class="hidden" name="spec_text">{spec_text}</textarea>"##,
        title = escape_html_text(view.preview.title.as_deref().unwrap_or("API Specification")),
        origin = escape_html_text(&view.preview.pinned_origin),
        total = view.preview.operations.len(),
        reads = read_ops.len(),
        writes = write_ops.len(),
        company_id = view.company_id,
        conn_id = view
            .connection_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        revision = view
            .expected_revision
            .map(|r| r.to_string())
            .unwrap_or_default(),
        new_slug = escape_html_attr(view.new_connection_slug),
        origin_attr = escape_html_attr(view.approved_origin),
        format_val = escape_html_attr(view.format_value),
        graphql_path = escape_html_attr(view.graphql_path),
        spec_url = escape_html_attr(view.spec_url),
        spec_digest = escape_html_attr(view.spec_digest),
        spec_text = escape_html_text(view.spec_text),
    );

    render_preview_group(
        &mut out,
        "Read operations (Auto-allow default)",
        &read_ops,
        "badge-success",
    );
    render_preview_group(
        &mut out,
        "Mutating operations (Require approval default)",
        &write_ops,
        "badge-warning",
    );

    out.push_str(
        r##"<div class="flex flex-wrap items-center gap-3">
      <button class="btn btn-primary btn-sm" type="submit">Import selected operations</button>
      <span class="text-xs opacity-70">Pinned origin and schemas are re-verified on commit.</span>
    </div>
  </form>
</div>"##,
    );
    out
}

fn render_preview_group(
    out: &mut String,
    heading: &str,
    ops: &[&GeneratedConnectionOperation],
    badge_class: &str,
) {
    if ops.is_empty() {
        return;
    }
    let _ = write!(
        out,
        r##"<div class="space-y-2"><h4 class="font-semibold text-sm">{heading}</h4>"##,
        heading = escape_html_text(heading),
    );
    for op in ops {
        let approval_label = if op.requires_approval {
            "Require approval"
        } else {
            "Auto-allow"
        };
        let _ = write!(
            out,
            r##"<label class="rounded-box border border-base-300 bg-base-100 p-3 flex items-start gap-3 cursor-pointer">
  <input class="checkbox" type="checkbox" name="selected_slugs" value="{slug_attr}" checked>
  <span class="space-y-1 text-xs">
    <span class="flex flex-wrap items-center gap-2">
      <span class="badge badge-ghost badge-sm font-mono">{method}</span>
      <span class="font-mono font-semibold">{slug_text}</span>
      <span class="badge {badge_class} badge-sm">{approval_label}</span>
    </span>
    <span class="block font-mono opacity-70">{path}</span>
    <span class="block opacity-70">{description}</span>
  </span>
</label>"##,
            slug_attr = escape_html_attr(op.operation_slug.as_str()),
            slug_text = escape_html_text(op.operation_slug.as_str()),
            method = escape_html_text(op.method.as_str()),
            path = escape_html_text(&op.path_template),
            description = escape_html_text(&op.description),
        );
    }
    out.push_str("</div>");
}

pub fn spec_import_error_fragment(message: &str) -> String {
    format!(
        r##"<div id="spec-import-preview" role="alert" class="alert alert-error text-sm">{}</div>"##,
        escape_html_text(message)
    )
}

/// Renders an in-chat `ConnectAppCard` or `RequestSecretCard` natively inside `/ui` Mailbox /
/// Rooms as a CSP-safe server-rendered HTMX card fragment with zero inline scripts.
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

    if view.oauth_connectable {
        let _ = write!(
            body,
            r##"<section class="rounded-box border border-base-300 p-4 space-y-3">
  <h2 class="font-semibold">Step 1: Authorize via OAuth</h2>
  <p class="text-xs opacity-70">Sign in directly with the provider. Tokens are encrypted in your personal vault and never shared with models or company administrators.</p>
  <form method="post" action="/ui/profile/vault/apps/{app_attr}/connect" hx-post="/ui/profile/vault/apps/{app_attr}/connect" hx-sync="this:drop" hx-disabled-elt="find button">
    <input type="hidden" name="return_target" value="{return_attr}">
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
    } else {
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

fn auth_modes_label(modes: &[CatalogAuthMode]) -> String {
    modes
        .iter()
        .map(|mode| match mode {
            CatalogAuthMode::OAuth2Pkce => "OAuth 2.0 (PKCE)".to_string(),
            CatalogAuthMode::ApiKeyHeader { header } => format!("API Key ({header})"),
            CatalogAuthMode::BearerToken => "Bearer Token".to_string(),
            CatalogAuthMode::BasicAuth => "HTTP Basic Auth".to_string(),
            CatalogAuthMode::McpNone => "MCP (No Auth)".to_string(),
            CatalogAuthMode::McpBearer => "MCP (Bearer)".to_string(),
            CatalogAuthMode::GatewayManaged { gateway } => {
                format!("Gateway ({})", gateway.display_name())
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn sanitize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('-');
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "api-credential".to_string()
    } else {
        trimmed
    }
}
