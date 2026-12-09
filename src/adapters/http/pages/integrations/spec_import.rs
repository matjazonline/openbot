//! The OpenAPI / GraphQL import preview fragment.
use super::*;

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
    render_skipped_operations(&mut out, &view.preview.skipped);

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

/// Operations the specification declares that could not be compiled, each with why; the rest
/// import (finding 02 #6).
pub(super) fn render_skipped_operations(out: &mut String, skipped: &[SkippedOperation]) {
    if skipped.is_empty() {
        return;
    }
    let _ = write!(
        out,
        r##"<div class="space-y-1"><h4 class="text-sm font-semibold">Skipped ({count})</h4><ul class="text-xs space-y-1">"##,
        count = skipped.len()
    );
    for skip in skipped {
        let _ = write!(
            out,
            r##"<li><span class="font-mono">{operation}</span> <span class="opacity-70">{reason}</span></li>"##,
            operation = escape_html_text(&skip.operation),
            reason = escape_html_text(skip.reason.describe()),
        );
    }
    out.push_str("</ul></div>");
}

pub(super) fn render_preview_group(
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
