//! Shared classification control; options reflect current authority, the write rechecks it.
use super::{escape_html_attr, escape_html_text};
use crate::application::workflow::http::HttpConnection;
use crate::entities::access_level::{AccessLevel, LevelActor, may_assign_connection_level};
use uuid::Uuid;

pub(crate) fn level_form(
    action: &str,
    revision: i64,
    current: AccessLevel,
    actor: LevelActor,
    draft: Option<i16>,
) -> String {
    let selected = draft.unwrap_or(current.as_i16());
    let attempted = draft
        .filter(|level| match AccessLevel::try_from(*level) {
            Ok(level) => may_assign_connection_level(actor, current, level).is_err(),
            Err(_) => true,
        })
        .map(|level| format!("<p>Requested access level: {level}. Choose a permitted level.</p>"))
        .unwrap_or_default();
    // Only the connection unit's managers reach this form; the write rechecks the unit.
    if may_assign_connection_level(actor, current, current).is_err() {
        return format!(
            "<p>Access level: {}. A teammate with a sufficient level can change it.</p>{attempted}",
            current.as_i16()
        );
    }
    let options = AccessLevel::ALL
        .into_iter()
        .filter(|level| may_assign_connection_level(actor, current, *level).is_ok())
        .map(|level| {
            format!(
                "<option value=\"{}\"{}>{}</option>",
                level.as_i16(),
                if level.as_i16() == selected {
                    " selected"
                } else {
                    ""
                },
                level.as_i16()
            )
        })
        .collect::<String>();
    format!(
        r#"{attempted}<form method="post" action="{}" data-submit="busy-once" data-pending-label="Saving…" class="space-y-3"><h2 class="text-xl">Access level</h2><input type="hidden" name="expected_revision" value="{revision}"><label>Maximum content this connection may receive<select class="select" name="access_level">{options}</select></label><button class="btn btn-primary" type="submit">Save access level</button></form>"#,
        escape_html_attr(action)
    )
}

#[derive(Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HttpConnectionDraft {
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub bearer: Option<String>,
    #[serde(default)]
    pub unit_id: Option<String>,
}

pub(crate) fn http_catalog(
    company: Uuid,
    connections: &[HttpConnection],
    draft: &HttpConnectionDraft,
    unit_field: &str,
) -> String {
    let rows = connections
        .iter()
        .map(|c| {
            format!(
                r#"<li><a class="link" href="/ui/companies/{company}/http-connections/{}">{}</a> · {} · access level {}</li>"#,
                c.id,
                escape_html_text(c.slug.as_str()),
                escape_html_text(c.origin.as_str()),
                c.access_level.as_i16()
            )
        })
        .collect::<String>();
    let bearer_checked = if draft.bearer.is_some() {
        " checked"
    } else {
        ""
    };
    let slug_edited = if draft.slug.trim().is_empty() {
        ""
    } else {
        r#" data-edited="true""#
    };
    format!(
        r#"<p>HTTP connections used by workflow actions.</p><ul>{rows}</ul><h2 class="text-xl">Add HTTP connection</h2><form data-submit="busy-once" data-pending-label="Saving…" method="post" action="/ui/companies/{company}/http-connections" class="space-y-3"><label class="block">Origin URL<input class="input w-full" type="url" name="origin" required maxlength="2048" data-input="origin-slugify" value="{origin}"></label><label class="block">Slug<input class="input w-full" name="slug" required maxlength="100" data-input="slug-edited"{slug_edited} value="{slug}"></label>{unit_field}<label class="flex gap-2"><input class="checkbox" type="checkbox" name="bearer"{bearer_checked}>Bearer token</label><button class="btn btn-primary" type="submit">Add HTTP connection</button></form>"#,
        origin = escape_html_attr(&draft.origin),
        slug = escape_html_attr(&draft.slug),
    )
}

pub(crate) fn http_detail(
    connection: &HttpConnection,
    actor: LevelActor,
    draft: Option<i16>,
    draft_slug: Option<&str>,
) -> String {
    let company = connection.company.as_uuid();
    let id = connection.id;
    let source = if connection.origin.as_str().starts_with("https://") {
        format!(
            "<a class=\"link\" href=\"/ui/companies/{company}/connection-credentials/http/{id}\">Choose credential source</a>"
        )
    } else {
        "<p>Vault credentials require an HTTPS destination.</p>".into()
    };
    let slug_value = draft_slug.unwrap_or(connection.slug.as_str());
    let slug_form = format!(
        r#"<form method="post" action="/ui/companies/{company}/http-connections/{id}/slug" data-submit="busy-once" data-pending-label="Saving…" class="space-y-3"><h2 class="text-xl">Connection slug</h2><input type="hidden" name="expected_revision" value="{revision}"><label class="block">Slug<input class="input w-full" name="slug" required maxlength="100" value="{slug}"></label><button class="btn btn-primary" type="submit">Save slug</button></form>"#,
        revision = connection.revision,
        slug = escape_html_attr(slug_value),
    );
    format!(
        r#"<a class="link" href="/ui/companies/{company}/http-connections">All HTTP connections</a><p><strong>{}</strong> · {}</p>{slug_form}{}{source}"#,
        escape_html_text(connection.slug.as_str()),
        escape_html_text(connection.origin.as_str()),
        level_form(
            &format!("/ui/companies/{company}/http-connections/{id}/access-level"),
            connection.revision,
            connection.access_level,
            actor,
            draft
        )
    )
}
