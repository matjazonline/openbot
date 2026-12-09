//! The company HTTP and MCP connections section and the spec import wizard.
use super::*;

pub(super) fn render_company_connections_section(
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
