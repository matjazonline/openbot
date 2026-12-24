//! The company HTTP and MCP connections section and the spec import wizard.
use super::*;

pub(super) fn render_company_connections_section(
    out: &mut String,
    company_id: Uuid,
    http_connections: &[HttpConnectionSummary],
) {
    let _ = write!(
        out,
        r##"<section id="company-connections" class="rounded-box border border-base-300 p-5 space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h2 class="text-lg font-semibold">Company HTTP Connections</h2>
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

    out.push_str("</section>");
}

pub(super) fn render_mcp_connections_section(
    out: &mut String,
    company_id: Uuid,
    mcp_connections: &[CompanyMcpConnection],
) {
    let _ = write!(
        out,
        r##"<section id="company-mcp-connections" class="rounded-box border border-base-300 p-5 space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h2 class="text-lg font-semibold">Managed MCP Connections</h2>
      <p class="text-xs opacity-70">Installed MCP servers stay disabled with zero tool grants until a manager reviews and approves their tools. Approved tools default to Require approval.</p>
    </div>
    <a class="btn btn-xs btn-ghost" href="/ui/companies/{company_id}/mcp-connections">MCP connection settings</a>
  </div>"##,
    );
    if mcp_connections.is_empty() {
        out.push_str(
            r##"<p class="text-sm opacity-70">No MCP connections in your managed units yet.</p>"##,
        );
    } else {
        out.push_str(r##"<div class="grid grid-cols-1 gap-3 md:grid-cols-2">"##);
        for mcp in mcp_connections {
            let google = crate::application::integrations::manifests::reserved_google_mcp(
                mcp.endpoint.as_str(),
            );
            let (configure_url, configure_label) = if google {
                (
                    format!(
                        "/ui/companies/{company_id}/connection-credentials/mcp/{}",
                        mcp.id
                    ),
                    "Google MCP setup",
                )
            } else {
                (
                    format!("/ui/companies/{company_id}/mcp-connections/{}", mcp.id),
                    "Review &amp; configure",
                )
            };
            let status_badge = if mcp.enabled {
                r##"<span class="badge badge-success badge-sm">Enabled</span>"##
            } else {
                r##"<span class="badge badge-warning badge-sm">Disabled (pending review)</span>"##
            };
            let _ = write!(
                out,
                r##"<article class="rounded-box border border-base-300 p-4 space-y-3" data-mcp-connection="{id}">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <span class="font-medium text-sm">{slug}</span>
      <p class="font-mono text-xs opacity-70 break-all">{endpoint}</p>
    </div>
    <div class="flex items-center gap-2">
      {status_badge}
      <a class="link text-xs" href="{configure_url}">{configure_label}</a>
    </div>
  </div>"##,
                id = mcp.id,
                slug = escape_html_text(mcp.slug.as_str()),
                endpoint = escape_html_text(mcp.endpoint.as_str()),
            );
            if !google && !mcp.discovered_tools.is_empty() {
                let granted: BTreeSet<&str> = mcp.tool_grants.iter().map(|g| g.as_str()).collect();
                let _ = write!(
                    out,
                    r##"<form method="post" action="/ui/integrations/mcp-connections/{id}/approve-tools" hx-disabled-elt="find button" class="rounded-box border border-base-300 bg-base-200 p-3 space-y-2">
  <input type="hidden" name="company_id" value="{company_id}">
  <input type="hidden" name="expected_revision" value="{revision}">
  <p class="text-xs font-medium">Approve discovered tools (default: Require approval)</p>
  <div class="space-y-1">"##,
                    id = mcp.id,
                    revision = mcp.revision,
                );
                for tool in &mcp.discovered_tools {
                    let checked = if granted.contains(tool.name.as_str()) {
                        " checked"
                    } else {
                        ""
                    };
                    let _ = write!(
                        out,
                        r##"<label class="flex items-center gap-2 text-xs font-mono"><input type="checkbox" class="checkbox checkbox-xs" name="tool_names" value="{name_attr}"{checked}><span>{name_text}</span></label>"##,
                        name_attr = escape_html_attr(tool.name.as_str()),
                        name_text = escape_html_text(tool.name.as_str()),
                    );
                }
                let enable_checked = if mcp.enabled { " checked" } else { "" };
                let _ = write!(
                    out,
                    r##"</div>
  <label class="flex items-center gap-2 text-xs"><input type="checkbox" class="checkbox checkbox-xs" name="enable" value="true"{enable_checked}><span>Enable connection after approval</span></label>
  <button class="btn btn-primary btn-xs" type="submit">Approve selected tools</button>
</form>"##,
                );
            }
            out.push_str("</article>");
        }
        out.push_str("</div>");
    }
    out.push_str("</section>");
}

pub(super) fn render_external_gateways_section(
    out: &mut String,
    company_id: Uuid,
    configured_gateways: &[ExternalGatewaySummary],
    http_connections: &[HttpConnectionSummary],
) {
    let _ = write!(
        out,
        r##"<section id="external-connector-gateways" class="rounded-box border border-base-300 p-5 space-y-4">
  <div>
    <h2 class="text-lg font-semibold">External Connector Gateways</h2>
    <p class="text-xs opacity-70">Administrator-only BYOK gateway bridges. Gateway keys are stored encrypted in your personal vault and bound to a pinned HTTPS HTTP connection. Non-read imported actions default to Require approval.</p>
  </div>
  <form method="post" action="/ui/integrations/gateways/connect" hx-disabled-elt="find button" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
    <input type="hidden" name="company_id" value="{company_id}">
    <h3 class="font-semibold text-sm">Connect external gateway</h3>
    <div class="grid grid-cols-1 gap-3 md:grid-cols-3">
      <label class="block text-xs">Gateway<select class="select select-sm w-full" name="gateway">"##,
    );
    for gw in configured_gateways {
        let _ = write!(
            out,
            r##"<option value="{kind}">{label} ({origin})</option>"##,
            kind = escape_html_attr(gw.kind.as_str()),
            label = escape_html_text(gw.kind.display_name()),
            origin = escape_html_text(&gw.origin),
        );
    }
    out.push_str(
        r##"</select></label>
      <label class="block text-xs">Connection slug<input class="input input-sm w-full" name="slug" placeholder="actions-crm" maxlength="64" required></label>
      <label class="block text-xs">Gateway API key<input class="input input-sm w-full" type="password" name="api_key" maxlength="4096" required autocomplete="off" spellcheck="false"></label>
    </div>
    <button class="btn btn-primary btn-sm" type="submit">Connect gateway</button>
  </form>"##,
    );

    let gateway_conns: Vec<(&HttpConnectionSummary, &ExternalGatewaySummary)> = http_connections
        .iter()
        .filter_map(|summary| {
            configured_gateways
                .iter()
                .find(|gw| gw.origin == summary.connection.origin.as_str())
                .map(|gw| (summary, gw))
        })
        .collect();
    if !gateway_conns.is_empty() {
        out.push_str(r##"<div class="space-y-3">"##);
        for (summary, gw) in gateway_conns {
            let conn = &summary.connection;
            let status_badge = if conn.enabled {
                r##"<span class="badge badge-success badge-sm">Enabled</span>"##
            } else {
                r##"<span class="badge badge-warning badge-sm">Disabled</span>"##
            };
            let _ = write!(
                out,
                r##"<article id="gateway-connection-{id}" class="rounded-box border border-base-300 bg-base-100 p-4 space-y-3" data-gateway-connection="{id}">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div>
      <h3 class="font-semibold text-sm">{slug} · {gw_name}</h3>
      <p class="font-mono text-xs opacity-70">{origin}</p>
    </div>
    <div class="flex items-center gap-2">
      {status_badge}
      <form method="post" action="/ui/integrations/gateways/{id}/disable" hx-disabled-elt="find button">
        <input type="hidden" name="company_id" value="{company_id}">
        <input type="hidden" name="expected_revision" value="{revision}">
        <button class="btn btn-xs btn-error btn-outline" type="submit">Disable &amp; revoke</button>
      </form>
    </div>
  </div>"##,
                id = conn.id,
                slug = escape_html_text(conn.slug.as_str()),
                gw_name = escape_html_text(gw.kind.display_name()),
                origin = escape_html_text(conn.origin.as_str()),
                revision = conn.revision,
            );
            if !summary.gateway_operations.is_empty() {
                let ops_list = summary
                    .gateway_operations
                    .iter()
                    .map(|op| escape_html_text(op))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = write!(
                    out,
                    r##"<p class="text-xs opacity-70">Imported gateway operations: <span class="font-mono">{ops_list}</span></p>"##,
                );
            }
            let key_hint = if gw.has_discovery_key {
                "Optional override discovery API key (leave blank to use deployment key)"
            } else {
                "Gateway API key for action discovery (required when no deployment discovery key is configured)"
            };
            let _ = write!(
                out,
                r##"<form method="post" action="/ui/integrations/gateways/{id}/import" hx-disabled-elt="find button" class="rounded-box border border-base-300 bg-base-200 p-3 space-y-2">
  <input type="hidden" name="company_id" value="{company_id}">
  <label class="block text-xs">Action slugs to import (comma-separated)<input class="input input-sm w-full font-mono" name="action_slugs_csv" placeholder="salesforce.list_accounts, salesforce.create_lead" maxlength="2048" required></label>
  <label class="block text-xs">{key_hint}<input class="input input-sm w-full" type="password" name="discovery_api_key" maxlength="4096" autocomplete="off" spellcheck="false"></label>
  <button class="btn btn-primary btn-xs" type="submit">Import selected actions</button>
</form>
</article>"##,
                id = conn.id,
            );
        }
        out.push_str("</div>");
    }
    out.push_str("</section>");
}

pub(super) fn render_spec_import_wizard(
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
