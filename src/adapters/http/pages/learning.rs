//! HTML views for managing feedback learnings and modes across department workspace,
//! desk settings, and workflow authoring (`plan/.archive/feedback-learning` 01 Batch D).
use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use super::{escape_html_attr, escape_html_text, format_date_time};
use crate::{
    application::{
        learning::{
            CAP_REACHED_CODE, CHAIN_CAP_REACHED_CODE, DepartmentLearningOverview,
            DeskLearningOverview, WorkflowLearningOverview, limits,
        },
        workflow::authoring::{ModelStepDescriptor, is_step_learning_orphaned},
    },
    entities::{
        access_level::AccessLevel,
        department::DepartmentId,
        learning::{
            LearningKind, LearningMode, LearningScope, LearningState, LearningView,
            PracticeRecentUse,
        },
        skill::{LayerSkillAttachment, SkillLayerUse, SkillWhereUsed},
    },
};

const OUTSIDER_RULE_COPY: &str = "Auto mode never applies changes influenced by runs answering outsiders; public desks always review. Active learnings still apply regardless of mode; retire a learning to stop it.";

fn is_cap_error(error: &str) -> bool {
    error.contains(CAP_REACHED_CODE) || error.contains(CHAIN_CAP_REACHED_CODE)
}

fn status_alert(
    status: Option<&str>,
    error: Option<&str>,
    fold_action: Option<(&str, &str)>,
) -> String {
    let mut out = String::new();
    if let Some(error) = error {
        let fold_cta = match fold_action {
            Some((href, hx_target)) if is_cap_error(error) => format!(
                r##" <a class="btn btn-outline btn-xs ml-2" href="{href}" hx-get="{href}" hx-target="{target}" hx-sync="{target}:drop" hx-swap="outerHTML">Fold learnings into a skill</a>"##,
                href = escape_html_attr(href),
                target = escape_html_attr(hx_target),
            ),
            _ => String::new(),
        };
        out.push_str(&format!(
            r#"<div role="alert" class="alert alert-error text-sm"><span>{}</span>{fold_cta}</div>"#,
            escape_html_text(error)
        ));
    }
    if let Some(status) = status {
        out.push_str(&format!(
            r#"<div role="status" class="alert alert-success text-sm">{}</div>"#,
            escape_html_text(status)
        ));
    }
    out
}

/// Renders recent-use count and accessible runs for a learning or skill revision
/// (`plan/.archive/feedback-learning` 05 Batch A). Links to `/ui/workflow-runs` are rendered
/// only when `usage.can_open_runs` is true (company admin/owner).
pub fn practice_recent_use_fragment(company_id: Uuid, usage: &PracticeRecentUse) -> String {
    let run_noun = if usage.run_count == 1 && !usage.truncated {
        "run"
    } else {
        "runs"
    };
    // Truncated counts cover only the newest runs examined, so they read as lower bounds.
    let plus = if usage.truncated { "+" } else { "" };
    let hidden_note = if usage.hidden_count > 0 {
        format!(
            r#" <span class="opacity-60">({}{plus} not shown above your access)</span>"#,
            usage.hidden_count
        )
    } else {
        String::new()
    };
    let summary = format!(
        r#"<p class="text-xs opacity-70">Used in {}{plus} {run_noun}.{hidden_note}</p>"#,
        usage.run_count
    );
    if usage.runs.is_empty() {
        return summary;
    }
    let items: String = usage
        .runs
        .iter()
        .map(|run| {
            let title_html = if usage.can_open_runs {
                format!(
                    r#"<a class="link font-semibold" href="/ui/workflow-runs?company_id={company_id}&amp;run_id={rid}">{title}</a>"#,
                    rid = run.run_id,
                    title = escape_html_text(&run.workflow_title),
                )
            } else {
                format!(
                    r#"<span class="font-semibold">{}</span>"#,
                    escape_html_text(&run.workflow_title),
                )
            };
            format!(
                r#"<li class="text-xs flex flex-wrap items-center gap-2">
                    {title_html}
                    <span class="badge badge-outline badge-xs">{state}</span>
                    <span class="opacity-60">{at}</span>
                </li>"#,
                state = escape_html_text(&run.state),
                at = escape_html_text(&format_date_time(run.created_at)),
            )
        })
        .collect();
    format!(r#"{summary}<ul class="mt-1 space-y-1">{items}</ul>"#)
}

fn access_level_options(selected: AccessLevel) -> String {
    AccessLevel::ALL
        .into_iter()
        .map(|level| {
            let sel = if level == selected { " selected" } else { "" };
            format!(
                r#"<option value="{v}"{sel}>{label}</option>"#,
                v = level.as_i16(),
                label = escape_html_text(level.label()),
            )
        })
        .collect()
}

fn mode_label(mode: LearningMode) -> &'static str {
    match mode {
        LearningMode::Off => "Off",
        LearningMode::Review => "Review",
        LearningMode::Auto => "Auto",
    }
}

fn origin_badge(view: &LearningView) -> String {
    let label = view.origin.kind().as_str();
    format!(
        r#"<span class="badge badge-ghost badge-xs">{}</span>"#,
        escape_html_text(label)
    )
}

fn render_sources(view: &LearningView) -> String {
    use crate::entities::learning::LearningSourceView;
    if view.sources.is_empty() {
        return String::new();
    }
    let rows: String = view
        .sources
        .iter()
        .map(|source| match source {
            LearningSourceView::Visible {
                kind,
                external,
                author,
                captured_at,
                ..
            } => {
                let outsider = if *external {
                    " · Outsider feedback"
                } else {
                    ""
                };
                format!(
                    r#"<li>{kind} · {author} · {captured_at}{outsider}</li>"#,
                    kind = escape_html_text(&kind.as_str().replace('_', " ")),
                    author = escape_html_text(&author.actor_name),
                    captured_at = escape_html_text(&format_date_time(*captured_at)),
                )
            }
            LearningSourceView::Restricted => "<li>Restricted source</li>".into(),
        })
        .collect();
    format!(
        r#"<details class="text-xs"><summary>Feedback sources</summary><ul>{rows}</ul></details>"#
    )
}

fn render_active_learning_item(
    company_id: Uuid,
    view: &LearningView,
    supersede_action: &str,
    retire_action: &str,
    hx_target: &str,
) -> String {
    let id = view.id.as_uuid();
    let level = view.access_level.as_i16();
    let origin = origin_badge(view);
    if view.restricted {
        return format!(
            r#"<li class="rounded-box border border-base-300 bg-base-100 p-3 space-y-1">
                <div class="flex flex-wrap items-center gap-2 text-xs">
                    {origin}
                    <span class="badge badge-outline badge-xs">Level {level}</span>
                    <span class="font-mono opacity-60">{id}</span>
                </div>
                <p class="text-sm italic opacity-70">Restricted learning (above your access level).</p>
            </li>"#
        );
    }
    let text = view.text.as_deref().unwrap_or_default();
    let display = match view.label.as_deref() {
        Some(label) => format!(
            r#"<p class="text-sm"><span class="badge badge-info badge-xs mr-1">example</span>&ldquo;{text}&rdquo; &rarr; <span class="font-semibold">{label}</span></p>"#,
            text = escape_html_text(text),
            label = escape_html_text(label),
        ),
        None => format!(r#"<p class="text-sm">{}</p>"#, escape_html_text(text)),
    };
    let label_field = if view.kind == LearningKind::Example {
        format!(
            r#"<label class="flex flex-col gap-1" for="edit-label-{id}">
                <span class="text-xs">Expected label</span>
                <input id="edit-label-{id}" name="label" class="input input-sm w-full" maxlength="{max}" value="{val}" required>
            </label>"#,
            max = limits::MAX_EXAMPLE_LABEL_BYTES,
            val = escape_html_attr(view.label.as_deref().unwrap_or_default()),
        )
    } else {
        String::new()
    };
    let level_opts = access_level_options(view.access_level);
    let supersede_attr = escape_html_attr(supersede_action);
    let retire_attr = escape_html_attr(retire_action);
    let target_attr = escape_html_attr(hx_target);
    format!(
        r##"<li data-dw-key="learning-{id}" class="rounded-box border border-base-300 bg-base-100 p-3 space-y-2">
            <div class="flex flex-wrap items-center gap-2 text-xs">
                {origin}
                <span class="badge badge-outline badge-xs">Level {level}</span>
                <span class="font-mono opacity-60">{id}</span>
                <span class="opacity-60">{created}</span>
            </div>
            {display}
            {sources}
            <div class="flex flex-wrap items-center gap-2">
                <details class="flex-1 min-w-0">
                    <summary class="btn btn-ghost btn-xs">Edit</summary>
                    <form method="post" data-dw-draft data-dw-key="{supersede_attr}" action="{supersede_attr}" hx-post="{supersede_attr}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML" hx-disabled-elt="find button[type='submit']" class="mt-2 space-y-2">
                        <label class="flex flex-col gap-1" for="edit-text-{id}">
                            <span class="text-xs">Text</span>
                            <textarea id="edit-text-{id}" name="text" rows="2" class="textarea text-sm w-full" maxlength="{max_text}" required>{text_val}</textarea>
                        </label>
                        {label_field}
                        <label class="flex flex-col gap-1" for="edit-level-{id}">
                            <span class="text-xs">Access level</span>
                            <select id="edit-level-{id}" name="access_level" class="select select-sm">{level_opts}</select>
                        </label>
                        <button type="submit" class="btn btn-primary btn-xs">Save revision</button>
                    </form>
                </details>
                <form method="post" action="{retire_attr}" hx-post="{retire_attr}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML" hx-disabled-elt="find button[type='submit']">
                    <button type="submit" class="btn btn-ghost btn-xs text-error">Retire</button>
                </form>
            </div>
            <details class="text-xs"
                hx-get="/ui/learnings/{id}/usage?company_id={company_id}"
                hx-trigger="toggle"
                hx-target="#learning-usage-{id}" hx-sync="#learning-usage-{id}:replace"
                hx-swap="innerHTML">
                <summary class="cursor-pointer opacity-70">Recent runs</summary>
                <div id="learning-usage-{id}" class="mt-1 opacity-60">Loading recent runs…</div>
            </details>
        </li>"##,
        sources = render_sources(view),
        created = escape_html_text(&format_date_time(view.created_at)),
        max_text = limits::MAX_LEARNING_TEXT_BYTES,
        text_val = escape_html_text(text),
    )
}

pub fn retired_learning_history(
    company: Uuid,
    owner: crate::application::learning::LearningOwnerScope,
    page: &crate::application::learning::LearningHistoryPage,
) -> String {
    use crate::application::learning::LearningOwnerScope;
    let (scope, owner_id) = match owner {
        LearningOwnerScope::Department(id) => ("department", id.as_uuid()),
        LearningOwnerScope::Desk(id) => ("desk", id),
        LearningOwnerScope::Workflow(id) => ("workflow", id.as_uuid()),
    };
    let id = format!("retired-{scope}-{owner_id}");
    let rows = render_retired_list(&page.items);
    let next = if let Some(cursor) = page.next {
        let href = format!(
            "/ui/learnings/history?{}",
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("company_id", &company.to_string())
                .append_pair("scope", scope)
                .append_pair("owner_id", &owner_id.to_string())
                .append_pair("before", &cursor.retired_at.to_rfc3339())
                .append_pair("before_id", &cursor.id.to_string())
                .finish()
        );
        format!(
            r##"<button type="button" class="btn btn-ghost btn-xs" hx-get="{href}"
                hx-target="#{id}" hx-sync="#{id}:replace" hx-swap="outerHTML"
                hx-disabled-elt="this">Older learnings ({remaining} more)</button>"##,
            href = escape_html_attr(&href),
            remaining = page.remaining,
        )
    } else {
        String::new()
    };
    format!(r#"<div id="{id}" class="mt-2">{rows}{next}</div>"#)
}

fn render_retired_list(retired: &[LearningView]) -> String {
    if retired.is_empty() {
        return r#"<p class="text-xs opacity-60">No retired learnings yet.</p>"#.to_owned();
    }
    let items: String = retired
        .iter()
        .map(|view| {
            let reason = match &view.state {
                LearningState::Retired {
                    retired_at,
                    retired_by,
                    reason,
                } => format!(
                    "{} · {} · {}",
                    reason.as_str(),
                    retired_by.actor_name,
                    format_date_time(*retired_at)
                ),
                LearningState::Active => String::new(),
            };
            let body = if view.restricted {
                r#"<span class="italic opacity-70">Restricted learning</span>"#.to_owned()
            } else {
                escape_html_text(view.text.as_deref().unwrap_or_default())
            };
            format!(
                r#"<li class="text-xs border-b border-base-300 py-1.5 last:border-b-0">
                    <span class="badge badge-ghost badge-xs">{origin}</span>
                    <span class="badge badge-outline badge-xs">L{level}</span>
                    <span class="opacity-70">{reason}</span>
                    <p class="mt-0.5">{body}</p>
                    {sources}
                </li>"#,
                sources = render_sources(view),
                origin = escape_html_text(view.origin.kind().as_str()),
                level = view.access_level.as_i16(),
                reason = escape_html_text(&reason),
            )
        })
        .collect();
    format!(r#"<ul class="space-y-1">{items}</ul>"#)
}

#[derive(Default)]
pub struct LearningPanelFeedback<'a> {
    pub status: Option<&'a str>,
    pub error: Option<&'a str>,
    pub retry_add_key: Option<&'a str>,
}

impl LearningPanelFeedback<'_> {
    fn add_key(&self) -> String {
        self.retry_add_key
            .and_then(|key| crate::application::workflow::IdempotencyKey::parse(key).ok())
            .map_or_else(|| Uuid::new_v4().to_string(), |key| key.as_str().to_owned())
    }
}

/// Learning tab inside the department workspace detail page (`/ui/departments/{id}?tab=learning`).
pub fn department_learning_section(
    company_id: Uuid,
    department_id: DepartmentId,
    overview: &DepartmentLearningOverview,
    feedback: LearningPanelFeedback<'_>,
) -> String {
    let dept = department_id.as_uuid();
    let settings = &overview.settings;
    let mode_options: String = [LearningMode::Off, LearningMode::Review, LearningMode::Auto]
        .into_iter()
        .map(|m| {
            let sel = if m == settings.mode { " selected" } else { "" };
            format!(
                r#"<option value="{v}"{sel}>{label}</option>"#,
                v = m.as_str(),
                label = mode_label(m),
            )
        })
        .collect();
    let changed_note = match &settings.changed {
        Some(change) => format!(
            r#"<p class="text-xs opacity-70">Revision {rev} · last changed {at} — {reason}</p>"#,
            rev = settings.revision,
            at = escape_html_text(&format_date_time(change.changed_at)),
            reason = escape_html_text(&change.reason),
        ),
        None => format!(
            r#"<p class="text-xs opacity-70">Revision {} (default).</p>"#,
            settings.revision
        ),
    };
    let active_html = if overview.active.is_empty() {
        r#"<p class="text-xs opacity-60">No active department rules yet.</p>"#.to_owned()
    } else {
        let items: String = overview
            .active
            .iter()
            .map(|item| {
                render_active_learning_item(
                    company_id,
                    item,
                    &format!(
                        "/ui/departments/{dept}/learnings/{}/supersede?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    &format!(
                        "/ui/departments/{dept}/learnings/{}/retire?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    "#department-learning-section",
                )
            })
            .collect();
        format!(r#"<ul class="space-y-2">{items}</ul>"#)
    };
    let desks_html = if overview.desks.is_empty() {
        r#"<p class="text-xs opacity-60">No desks in this department.</p>"#.to_owned()
    } else {
        let rows: String = overview
            .desks
            .iter()
            .map(|desk| {
                let access = if desk.is_public { "Public" } else { "Members" };
                let override_label = desk
                    .override_mode
                    .map(mode_label)
                    .unwrap_or("Inherit");
                format!(
                    r#"<tr>
                        <td><a class="link" href="/ui/channels?company_id={company_id}&amp;channel_id={cid}">{name}</a></td>
                        <td>{access}</td>
                        <td>{override_label}</td>
                        <td><span class="badge badge-outline badge-xs">{effective}</span></td>
                        <td>{count}</td>
                    </tr>"#,
                    cid = desk.channel_id,
                    name = escape_html_text(&desk.name),
                    effective = mode_label(desk.effective_mode),
                    count = desk.active_count,
                )
            })
            .collect();
        format!(
            r#"<div class="overflow-x-auto"><table class="table table-xs"><thead><tr><th>Desk</th><th>Access</th><th>Override</th><th>Effective mode</th><th>Active rules</th></tr></thead><tbody>{rows}</tbody></table></div>"#
        )
    };
    let level_opts = access_level_options(AccessLevel::PUBLIC);
    let retired_html = retired_learning_history(
        company_id,
        crate::application::learning::LearningOwnerScope::Department(department_id),
        &overview.retired,
    );
    let fold_href = format!("/ui/departments/{dept}/learnings/fold?company_id={company_id}");
    let alerts = status_alert(
        feedback.status,
        feedback.error,
        Some((&fold_href, "#department-learning-section")),
    );
    let fold_btn = if overview.active.is_empty() {
        String::new()
    } else {
        format!(
            r##"<a class="btn btn-outline btn-xs" href="{href}" hx-get="{href}" hx-target="#department-learning-section" hx-sync="#department-learning-section:drop" hx-swap="outerHTML">Fold into a skill</a>"##,
            href = escape_html_attr(&fold_href),
        )
    };
    let cap_dropped = settings.cap_signals_dropped;
    let review_dropped = settings.review_signals_dropped;
    let dropped_alert = if cap_dropped > 0 || review_dropped > 0 {
        format!(
            r#"<div role="status" class="alert alert-warning text-sm">Feedback dropped over time. Queue limits {cap_dropped} · Review expired or cancelled twice {review_dropped}.</div>"#
        )
    } else {
        String::new()
    };
    let skipped_alert = if settings.last_skipped_above_level > 0 {
        let count = settings.last_skipped_above_level;
        let noun = if count == 1 { "signal" } else { "signals" };
        format!(
            r#"<div role="status" class="alert alert-warning text-sm">{count} pending {noun} skipped on the last pass because their access level exceeded the pass run's read ceiling.</div>"#
        )
    } else {
        String::new()
    };

    let current_interval = settings
        .pass_config
        .as_ref()
        .and_then(|c| c.interval_seconds)
        .unwrap_or(limits::PASS_INTERVAL_1H_SECONDS);
    let interval_options: String = [
        (limits::PASS_INTERVAL_1H_SECONDS, "1 hour"),
        (limits::PASS_INTERVAL_6H_SECONDS, "6 hours"),
        (limits::PASS_INTERVAL_24H_SECONDS, "24 hours"),
    ]
    .into_iter()
    .map(|(secs, label)| {
        let sel = if secs == current_interval {
            " selected"
        } else {
            ""
        };
        format!(r#"<option value="{secs}"{sel}>{label}</option>"#)
    })
    .collect();
    let selected_analyst = settings
        .pass_config
        .as_ref()
        .and_then(|c| c.analyst_agent_id);
    let mut analyst_options_html =
        String::from(r#"<option value="">Default (learning-analyst)</option>"#);
    for agent in &overview.analyst_options {
        let sel = if selected_analyst == Some(agent.id) {
            " selected"
        } else {
            ""
        };
        analyst_options_html.push_str(&format!(
            r#"<option value="{id}"{sel}>{name} ({slug})</option>"#,
            id = agent.id,
            name = escape_html_text(&agent.name),
            slug = escape_html_text(&agent.slug),
        ));
    }
    let next_pass_note = match settings.pass_config.as_ref() {
        Some(cfg) if cfg.schedule_enabled => match cfg.next_run_at {
            Some(next) => format!(
                "Next scheduled pass: {}.",
                escape_html_text(&format_date_time(next))
            ),
            None => "Pass schedule active.".to_owned(),
        },
        Some(_) => "Pass schedule paused (all learning modes are off).".to_owned(),
        None => "Pass schedule starts automatically when learning is turned on.".to_owned(),
    };
    let last_pass_html = match &settings.last_pass {
        Some(pass) => {
            let review_link = match pass.review_decision_id {
                Some(did) => format!(
                    r#" · <a class="link" href="/ui/workflow-decisions/{did}">Open review</a>"#
                ),
                None => String::new(),
            };
            format!(
                r#"<p class="text-xs">Last pass: {at} · <span class="badge badge-outline badge-xs">{state}</span> · {applied} applied{review_link}</p>
                   <p class="text-xs opacity-70">Skipped above level: {skipped} · Dropped signals: {cap_dropped} at queue limits · {review_dropped} after review deferrals</p>"#,
                at = escape_html_text(&format_date_time(pass.started_at)),
                state = escape_html_text(&pass.state),
                applied = pass.applied_count,
                skipped = settings.last_skipped_above_level,
            )
        }
        None => format!(
            r#"<p class="text-xs opacity-70">No analysis pass has run yet. Skipped above level: {skipped} · Dropped signals: {cap_dropped} at queue limits · {review_dropped} after review deferrals</p>"#,
            skipped = settings.last_skipped_above_level,
        ),
    };
    format!(
        r##"<section id="department-learning-section" data-dw-section hx-sync="unset" class="space-y-4">
            {alerts}
            {dropped_alert}
            {skipped_alert}
            <div class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
                <h2 class="font-semibold">Learning mode</h2>
                <p class="text-xs opacity-70">{OUTSIDER_RULE_COPY}</p>
                {changed_note}
                <form method="post" data-dw-draft data-dw-key="dept-{dept}-learning-mode" action="/ui/departments/{dept}/learning-mode?company_id={company_id}"
                    hx-post="/ui/departments/{dept}/learning-mode?company_id={company_id}"
                    hx-target="#department-learning-section" hx-sync="#department-learning-section:drop" hx-swap="outerHTML"
                    hx-disabled-elt="find button[type='submit']" class="flex flex-wrap items-end gap-3">
                    <input type="hidden" name="expected_revision" value="{rev}">
                    <label class="flex flex-col gap-1" for="dept-learning-mode">
                        <span class="text-xs">Mode</span>
                        <select id="dept-learning-mode" name="mode" class="select select-sm">{mode_options}</select>
                    </label>
                    <label class="flex flex-col gap-1 flex-1 min-w-0" for="dept-learning-reason">
                        <span class="text-xs">Reason</span>
                        <input id="dept-learning-reason" name="reason" class="input input-sm w-full" maxlength="{max_reason}" required placeholder="Why are you changing this mode?">
                    </label>
                    <button type="submit" class="btn btn-primary btn-sm">Save mode</button>
                </form>
            </div>
            <div class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
                <h2 class="font-semibold">Analysis pass</h2>
                <p class="text-xs opacity-70">{next_pass_note}</p>
                {last_pass_html}
                <form method="post" data-dw-draft data-dw-key="dept-{dept}-learning-pass" action="/ui/departments/{dept}/learning-pass?company_id={company_id}"
                    hx-post="/ui/departments/{dept}/learning-pass?company_id={company_id}"
                    hx-target="#department-learning-section" hx-sync="#department-learning-section:drop" hx-swap="outerHTML"
                    hx-disabled-elt="find button[type='submit']" class="flex flex-wrap items-end gap-3 border-t border-base-300 pt-3">
                    <label class="flex flex-col gap-1" for="dept-learning-interval">
                        <span class="text-xs">Pass interval</span>
                        <select id="dept-learning-interval" name="interval_seconds" class="select select-sm">{interval_options}</select>
                    </label>
                    <label class="flex flex-col gap-1 flex-1 min-w-0" for="dept-learning-analyst">
                        <span class="text-xs">Analyst agent</span>
                        <select id="dept-learning-analyst" name="analyst_agent_id" class="select select-sm w-full">{analyst_options_html}</select>
                    </label>
                    <button type="submit" class="btn btn-outline btn-sm">Save pass settings</button>
                </form>
            </div>
            <div class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
                <div class="flex items-center justify-between gap-2">
                    <h2 class="font-semibold">Active department rules ({active_count}/{cap})</h2>
                    {fold_btn}
                </div>
                {active_html}
                <form method="post" data-dw-draft data-dw-key="dept-{dept}-learnings" action="/ui/departments/{dept}/learnings?company_id={company_id}"
                    hx-post="/ui/departments/{dept}/learnings?company_id={company_id}"
                    hx-target="#department-learning-section" hx-sync="#department-learning-section:drop" hx-swap="outerHTML"
                    hx-disabled-elt="find button[type='submit']" class="space-y-2 border-t border-base-300 pt-3">
                    <input type="hidden" name="command_key" value="{add_key}">
                    <h3 class="text-xs font-semibold">Add department rule</h3>
                    <label class="flex flex-col gap-1" for="dept-new-learning-text">
                        <span class="text-xs">Rule text (1–{max_text} bytes)</span>
                        <textarea id="dept-new-learning-text" name="text" rows="2" class="textarea text-sm w-full" maxlength="{max_text}" required></textarea>
                    </label>
                    <label class="flex flex-col gap-1" for="dept-new-learning-level">
                        <span class="text-xs">Access level</span>
                        <select id="dept-new-learning-level" name="access_level" class="select select-sm">{level_opts}</select>
                    </label>
                    <button type="submit" class="btn btn-primary btn-sm">Add rule</button>
                </form>
            </div>
            <div id="department-layer-skills"
                hx-get="/ui/departments/{dept}/skills?company_id={company_id}"
                hx-trigger="load" hx-swap="outerHTML"
                class="rounded-box border border-base-300 bg-base-200 p-4 text-xs opacity-60">
                Loading department skills…
            </div>
            <div class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
                <h2 class="font-semibold">Desks in this department</h2>
                {desks_html}
            </div>
            <details class="rounded-box border border-base-300 bg-base-200 p-4">
                <summary class="cursor-pointer text-sm font-semibold">Retired history ({retired_count})</summary>
                {retired_html}
            </details>
        </section>"##,
        add_key = escape_html_attr(&feedback.add_key()),
        rev = settings.revision,
        max_reason = limits::MAX_MODE_REASON_CHARS,
        active_count = overview.active.len(),
        cap = limits::MAX_DEPARTMENT_RULES,
        max_text = limits::MAX_LEARNING_TEXT_BYTES,
        retired_count = overview.retired.items.len() as i64 + overview.retired.remaining,
    )
}

/// Learning card embedded inside desk settings (`/ui/channels/{id}/learning`).
pub fn desk_learning_card(
    company_id: Uuid,
    overview: &DeskLearningOverview,
    feedback: LearningPanelFeedback<'_>,
) -> String {
    let settings = &overview.settings;
    let cid = settings.channel_id;
    let mut mode_choices = vec![("", "Inherit from department")];
    mode_choices.push(("off", "Off"));
    mode_choices.push(("review", "Review"));
    if !settings.is_public {
        mode_choices.push(("auto", "Auto"));
    }
    let current_override = settings
        .override_mode
        .map(LearningMode::as_str)
        .unwrap_or("");
    let mode_options: String = mode_choices
        .into_iter()
        .map(|(val, label)| {
            let sel = if val == current_override {
                " selected"
            } else {
                ""
            };
            format!(r#"<option value="{val}"{sel}>{label}</option>"#)
        })
        .collect();
    let public_note = if settings.is_public {
        r#"<p class="text-xs opacity-70">Public desks cannot use automatic learning mode; inherited Auto runs as Review.</p>"#
    } else {
        r#"<p class="text-xs opacity-70">Auto mode applies only when no source run answered an outside correspondent. Active learnings still apply regardless of mode until retired.</p>"#
    };
    let active_html = if overview.active.is_empty() {
        r#"<p class="text-xs opacity-60">No active rules on this desk yet.</p>"#.to_owned()
    } else {
        let items: String = overview
            .active
            .iter()
            .map(|item| {
                render_active_learning_item(
                    company_id,
                    item,
                    &format!(
                        "/ui/channels/{cid}/learnings/{}/supersede?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    &format!(
                        "/ui/channels/{cid}/learnings/{}/retire?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    "#channel-learning-card",
                )
            })
            .collect();
        format!(r#"<ul class="space-y-2">{items}</ul>"#)
    };
    let level_opts = access_level_options(AccessLevel::PUBLIC);
    let retired_html = retired_learning_history(
        company_id,
        crate::application::learning::LearningOwnerScope::Desk(cid),
        &overview.retired,
    );
    let fold_href = format!("/ui/channels/{cid}/learnings/fold?company_id={company_id}");
    let alerts = status_alert(
        feedback.status,
        feedback.error,
        Some((&fold_href, "#channel-learning-card")),
    );
    let fold_btn = if overview.active.is_empty() {
        String::new()
    } else {
        format!(
            r##"<a class="btn btn-outline btn-xs" href="{href}" hx-get="{href}" hx-target="#channel-learning-card" hx-swap="outerHTML">Fold into a skill</a>"##,
            href = escape_html_attr(&fold_href),
        )
    };
    format!(
        r##"<div id="channel-learning-card" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-4">
            <div>
                <h3 class="font-semibold">Learning</h3>
                <p class="text-xs opacity-70">Effective mode: <span class="badge badge-outline badge-xs">{effective}</span> (department: {dept_mode}, revision {rev})</p>
                {public_note}
            </div>
            {alerts}
            <form method="post" action="/ui/channels/{cid}/learning-mode?company_id={company_id}"
                hx-post="/ui/channels/{cid}/learning-mode?company_id={company_id}"
                hx-target="#channel-learning-card" hx-swap="outerHTML"
                hx-disabled-elt="find button[type='submit']" class="flex flex-wrap items-end gap-2">
                <input type="hidden" name="expected_revision" value="{rev}">
                <label class="flex flex-col gap-1" for="desk-learning-mode-{cid}">
                    <span class="text-xs">Mode override</span>
                    <select id="desk-learning-mode-{cid}" name="mode" class="select select-sm">{mode_options}</select>
                </label>
                <label class="flex flex-col gap-1 flex-1 min-w-0" for="desk-learning-reason-{cid}">
                    <span class="text-xs">Reason</span>
                    <input id="desk-learning-reason-{cid}" name="reason" class="input input-sm w-full" maxlength="{max_reason}" required placeholder="Reason for mode change">
                </label>
                <button type="submit" class="btn btn-primary btn-sm">Save override</button>
            </form>
            <div class="space-y-2 border-t border-base-300 pt-3">
                <div class="flex items-center justify-between gap-2">
                    <h4 class="text-xs font-semibold">Desk rules ({active_count}/{cap})</h4>
                    {fold_btn}
                </div>
                {active_html}
                <form method="post" action="/ui/channels/{cid}/learnings?company_id={company_id}"
                    hx-post="/ui/channels/{cid}/learnings?company_id={company_id}"
                    hx-target="#channel-learning-card" hx-swap="outerHTML"
                    hx-disabled-elt="find button[type='submit']" class="space-y-2 pt-2">
                    <input type="hidden" name="command_key" value="{add_key}">
                    <label class="flex flex-col gap-1" for="desk-new-learning-text-{cid}">
                        <span class="text-xs">Add desk rule</span>
                        <textarea id="desk-new-learning-text-{cid}" name="text" rows="2" class="textarea text-sm w-full" maxlength="{max_text}" required></textarea>
                    </label>
                    <label class="flex flex-col gap-1" for="desk-new-learning-level-{cid}">
                        <span class="text-xs">Access level</span>
                        <select id="desk-new-learning-level-{cid}" name="access_level" class="select select-sm">{level_opts}</select>
                    </label>
                    <button type="submit" class="btn btn-primary btn-sm">Add desk rule</button>
                </form>
            </div>
            <div id="desk-layer-skills"
                hx-get="/ui/channels/{cid}/skills?company_id={company_id}"
                hx-trigger="load" hx-swap="outerHTML"
                class="border-t border-base-300 pt-3 text-xs opacity-60">
                Loading desk skills…
            </div>
            <details class="border-t border-base-300 pt-2">
                <summary class="cursor-pointer text-xs font-semibold">Retired history ({retired_count})</summary>
                {retired_html}
            </details>
        </div>"##,
        add_key = escape_html_attr(&feedback.add_key()),
        effective = mode_label(settings.effective_mode),
        dept_mode = mode_label(settings.department_mode),
        rev = settings.revision,
        max_reason = limits::MAX_MODE_REASON_CHARS,
        active_count = overview.active.len(),
        cap = limits::MAX_DESK_RULES,
        max_text = limits::MAX_LEARNING_TEXT_BYTES,
        retired_count = overview.retired.items.len() as i64 + overview.retired.remaining,
    )
}

/// Step learnings tab on the workflow authoring page, grouped by `step_key` with orphan detection
/// for both removed steps and removed classifier/decision labels (`plan/.archive/feedback-learning` 05 D).
pub fn workflow_learnings_panel(
    company_id: Uuid,
    overview: &WorkflowLearningOverview,
    active_model_steps: &BTreeMap<String, ModelStepDescriptor>,
    feedback: LearningPanelFeedback<'_>,
) -> String {
    let wf = overview.workflow_id.as_uuid();
    let mut current_grouped: BTreeMap<String, Vec<&LearningView>> = BTreeMap::new();
    let mut orphan_grouped: BTreeMap<String, Vec<&LearningView>> = BTreeMap::new();
    for item in &overview.active {
        if let LearningScope::Step { step_key, .. } = &item.scope {
            if is_step_learning_orphaned(item, active_model_steps) {
                orphan_grouped
                    .entry(step_key.clone())
                    .or_default()
                    .push(item);
            } else {
                current_grouped
                    .entry(step_key.clone())
                    .or_default()
                    .push(item);
            }
        }
    }
    let mut current_groups = String::new();
    for (step_key, items) in &current_grouped {
        let rendered_items: String = items
            .iter()
            .map(|item| {
                render_active_learning_item(
                    company_id,
                    item,
                    &format!(
                        "/ui/workflows/{wf}/learnings/{}/supersede?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    &format!(
                        "/ui/workflows/{wf}/learnings/{}/retire?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    "#workflow-learnings-panel",
                )
            })
            .collect();
        let fold_step_href = format!(
            "/ui/workflows/{wf}/learnings/fold?company_id={company_id}&step_key={}",
            url::form_urlencoded::byte_serialize(step_key.as_bytes()).collect::<String>(),
        );
        current_groups.push_str(&format!(
            r##"<div class="rounded-box border border-base-300 bg-base-200 p-3 space-y-2">
                <div class="flex flex-wrap items-center justify-between gap-2">
                    <h3 class="font-mono text-sm font-semibold">{step}</h3>
                    <a class="btn btn-outline btn-xs" href="{fold_href}" hx-get="{fold_href}" hx-target="#workflow-learnings-panel" hx-swap="outerHTML">Fold into a skill</a>
                </div>
                <ul class="space-y-2">{rendered_items}</ul>
            </div>"##,
            step = escape_html_text(step_key),
            fold_href = escape_html_attr(&fold_step_href),
        ));
    }
    if current_groups.is_empty() {
        current_groups =
            r#"<p class="text-xs opacity-60">No active step learnings on current model steps.</p>"#
                .to_owned();
    }
    let move_targets: String = active_model_steps
        .keys()
        .map(|key| {
            format!(
                r#"<option value="{v}">{label}</option>"#,
                v = escape_html_attr(key),
                label = escape_html_text(key),
            )
        })
        .collect();
    let mut orphan_groups = String::new();
    for (step_key, items) in &orphan_grouped {
        let rendered_items: String = items
            .iter()
            .map(|item| {
                render_active_learning_item(
                    company_id,
                    item,
                    &format!(
                        "/ui/workflows/{wf}/learnings/{}/supersede?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    &format!(
                        "/ui/workflows/{wf}/learnings/{}/retire?company_id={company_id}",
                        item.id.as_uuid()
                    ),
                    "#workflow-learnings-panel",
                )
            })
            .collect();
        let step_still_exists = active_model_steps.contains_key(step_key);
        let badge = if step_still_exists {
            r#"<span class="badge badge-warning badge-xs">label removed</span>"#
        } else {
            r#"<span class="badge badge-warning badge-xs">step removed</span>"#
        };
        let move_form = if !step_still_exists && !active_model_steps.is_empty() {
            let move_url = escape_html_attr(&format!(
                "/ui/workflows/{wf}/learnings/orphans/move?company_id={company_id}"
            ));
            format!(
                r##"<form method="post" action="{move_url}" hx-post="{move_url}" hx-target="#workflow-learnings-panel" hx-swap="outerHTML" hx-disabled-elt="find button[type='submit']" class="flex flex-wrap items-center gap-2">
                    <input type="hidden" name="from_step" value="{from}">
                    <select name="to_step" class="select select-sm" required>{move_targets}</select>
                    <button type="submit" class="btn btn-outline btn-xs">Move to step</button>
                </form>"##,
                from = escape_html_attr(step_key),
            )
        } else {
            String::new()
        };
        let retire_url = escape_html_attr(&format!(
            "/ui/workflows/{wf}/learnings/orphans/retire?company_id={company_id}"
        ));
        let retire_label = if step_still_exists {
            "Retire removed-label examples"
        } else {
            "Retire orphaned"
        };
        let retire_form = format!(
            r##"<form method="post" action="{retire_url}" hx-post="{retire_url}" hx-target="#workflow-learnings-panel" hx-swap="outerHTML" hx-disabled-elt="find button[type='submit']">
                <input type="hidden" name="from_step" value="{from}">
                <button type="submit" class="btn btn-ghost btn-xs text-error">{retire_label}</button>
            </form>"##,
            from = escape_html_attr(step_key),
        );
        orphan_groups.push_str(&format!(
            r#"<div class="rounded-box border border-base-300 bg-base-200 p-3 space-y-2">
                <div class="flex flex-wrap items-center justify-between gap-2">
                    <div class="flex items-center gap-2"><h3 class="font-mono text-sm font-semibold">{step}</h3>{badge}</div>
                    <div class="flex flex-wrap items-center gap-2">{move_form}{retire_form}</div>
                </div>
                <ul class="space-y-2">{rendered_items}</ul>
            </div>"#,
            step = escape_html_text(step_key),
        ));
    }
    let orphans_section = if orphan_groups.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="space-y-2">
                <h3 class="text-sm font-semibold">Orphaned step learnings</h3>
                <p class="text-xs opacity-70">These learnings stay active and are not used right now. If a later published version brings their step key or label back, they will apply again automatically.</p>
                {orphan_groups}
            </div>"#
        )
    };
    let step_datalist: String = active_model_steps
        .keys()
        .map(|key| format!(r#"<option value="{}"></option>"#, escape_html_attr(key)))
        .collect();
    let level_opts = access_level_options(AccessLevel::PUBLIC);
    let retired_html = retired_learning_history(
        company_id,
        crate::application::learning::LearningOwnerScope::Workflow(overview.workflow_id),
        &overview.retired,
    );
    let fold_href = format!("/ui/workflows/{wf}/learnings/fold?company_id={company_id}");
    let alerts = status_alert(
        feedback.status,
        feedback.error,
        Some((&fold_href, "#workflow-learnings-panel")),
    );
    format!(
        r##"<div id="workflow-learnings-panel" class="space-y-4">
            {alerts}
            <div class="space-y-2">
                <h3 class="text-sm font-semibold">Active step learnings</h3>
                {current_groups}
            </div>
            {orphans_section}
            <form method="post" action="/ui/workflows/{wf}/learnings?company_id={company_id}"
                hx-post="/ui/workflows/{wf}/learnings?company_id={company_id}"
                hx-target="#workflow-learnings-panel" hx-swap="outerHTML"
                hx-disabled-elt="find button[type='submit']"
                class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
                    <input type="hidden" name="command_key" value="{add_key}">
                <h3 class="text-sm font-semibold">Add step learning</h3>
                <div class="grid gap-3 sm:grid-cols-2">
                    <label class="flex flex-col gap-1" for="wf-learning-step-key">
                        <span class="text-xs">Step key</span>
                        <input id="wf-learning-step-key" name="step_key" list="wf-model-steps" class="input input-sm w-full" maxlength="{max_step}" required>
                        <datalist id="wf-model-steps">{step_datalist}</datalist>
                    </label>
                    <label class="flex flex-col gap-1" for="wf-learning-kind">
                        <span class="text-xs">Kind</span>
                        <select id="wf-learning-kind" name="kind" class="select select-sm">
                            <option value="rule">Rule</option>
                            <option value="example">Corrected example</option>
                        </select>
                    </label>
                </div>
                <label class="flex flex-col gap-1" for="wf-learning-text">
                    <span class="text-xs">Text (1–{max_text} bytes)</span>
                    <textarea id="wf-learning-text" name="text" rows="2" class="textarea text-sm w-full" maxlength="{max_text}" required></textarea>
                </label>
                <div class="grid gap-3 sm:grid-cols-2">
                    <label class="flex flex-col gap-1" for="wf-learning-label">
                        <span class="text-xs">Expected label (for corrected examples)</span>
                        <input id="wf-learning-label" name="label" class="input input-sm w-full" maxlength="{max_label}">
                    </label>
                    <label class="flex flex-col gap-1" for="wf-learning-level">
                        <span class="text-xs">Access level</span>
                        <select id="wf-learning-level" name="access_level" class="select select-sm">{level_opts}</select>
                    </label>
                </div>
                <button type="submit" class="btn btn-primary btn-sm">Add step learning</button>
            </form>
            <div id="workflow-layer-skills"
                hx-get="/ui/workflows/{wf}/skills?company_id={company_id}"
                hx-trigger="load" hx-swap="outerHTML"
                class="rounded-box border border-base-300 bg-base-200 p-4 text-xs opacity-60">
                Loading step skills…
            </div>
            <details class="rounded-box border border-base-300 bg-base-200 p-4">
                <summary class="cursor-pointer text-sm font-semibold">Retired history ({retired_count})</summary>
                {retired_html}
            </details>
        </div>"##,
        add_key = escape_html_attr(&feedback.add_key()),
        max_step = limits::MAX_STEP_KEY_BYTES,
        max_text = limits::MAX_LEARNING_TEXT_BYTES,
        max_label = limits::MAX_EXAMPLE_LABEL_BYTES,
        retired_count = overview.retired.items.len() as i64 + overview.retired.remaining,
    )
}

/// Parameters for rendering the manual fold-learnings-into-skill panel (`plan/.archive/feedback-learning` 05 B).
pub struct FoldPanelContext<'a> {
    pub container_id: &'a str,
    pub title: &'a str,
    pub post_action: &'a str,
    pub cancel_url: &'a str,
    pub step_key: Option<&'a str>,
    pub step_choices: &'a BTreeSet<String>,
    pub learnings: &'a [LearningView],
    pub attached_skills: &'a [LayerSkillAttachment],
    pub skill_usage: &'a BTreeMap<Uuid, SkillWhereUsed>,
    pub status: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub(crate) fn fold_attachment_scope(attachments: &[SkillLayerUse], hidden: u64) -> String {
    if attachments.is_empty() && hidden == 0 {
        return String::new();
    }
    let rows = attachments
        .iter()
        .map(|attachment| {
            let step = attachment
                .step_key
                .as_ref()
                .map(|step| format!(" · {}", escape_html_text(step)))
                .unwrap_or_default();
            format!(
                "<li>{} · {}{step}</li>",
                attachment.layer.as_str(),
                escape_html_text(&attachment.target_label)
            )
        })
        .collect::<String>();
    let hidden_note = if hidden > 0 {
        format!("<li>{hidden} more attachment(s) outside your view</li>")
    } else {
        String::new()
    };
    let fork = if attachments.len() as u64 + hidden > 1 {
        "<p>This fold creates a new skill for this scope and keeps the existing skill at its other attachments.</p>"
    } else {
        ""
    };
    format!(
        "<div class=\"text-xs\">{fork}<p>Current attachments</p><ul>{rows}{hidden_note}</ul></div>"
    )
}

/// Renders the manual fold form for a department, desk, or workflow step scope.
pub fn fold_learnings_panel(ctx: &FoldPanelContext<'_>) -> String {
    let alerts = status_alert(ctx.status, ctx.error, None);
    let target_attr = escape_html_attr(&format!("#{}", ctx.container_id));
    let post_attr = escape_html_attr(ctx.post_action);
    let cancel_attr = escape_html_attr(ctx.cancel_url);

    let step_selector = if !ctx.step_choices.is_empty() {
        let selected = ctx.step_key.unwrap_or("");
        let opts: String = ctx
            .step_choices
            .iter()
            .map(|key| {
                let sel = if key == selected { " selected" } else { "" };
                format!(
                    r#"<option value="{v}"{sel}>{label}</option>"#,
                    v = escape_html_attr(key),
                    label = escape_html_text(key),
                )
            })
            .collect();
        format!(
            r##"<label class="flex flex-col gap-1" for="fold-step-key">
                <span class="text-xs font-semibold">Step key</span>
                <select id="fold-step-key" name="step_key" class="select select-sm" required
                    hx-get="{post_attr}" hx-target="{target_attr}" hx-swap="outerHTML"
                    hx-sync="{target_attr}:replace" hx-disabled-elt="#fold-operands">{opts}</select>
            </label>"##
        )
    } else {
        String::new()
    };
    let step_field = if let Some(step_key) = ctx.step_key {
        format!(
            r#"<input type="hidden" name="step_key" value="{}">"#,
            escape_html_attr(step_key)
        )
    } else {
        String::new()
    };

    let visible_learnings: Vec<&LearningView> = ctx
        .learnings
        .iter()
        .filter(|item| !item.restricted)
        .filter(|item| match (ctx.step_key, &item.scope) {
            (Some(target_step), LearningScope::Step { step_key, .. }) => step_key == target_step,
            _ => true,
        })
        .collect();

    let learnings_html = if visible_learnings.is_empty() {
        r#"<p class="text-xs opacity-60">No visible active learnings available to fold in this scope.</p>"#
            .to_owned()
    } else {
        let items: String = visible_learnings
            .iter()
            .map(|item| {
                let id = item.id.as_uuid();
                let text = item.text.as_deref().unwrap_or_default();
                let step_badge = match &item.scope {
                    LearningScope::Step { step_key, .. } => format!(
                        r#"<span class="badge badge-ghost badge-xs font-mono">{}</span> "#,
                        escape_html_text(step_key)
                    ),
                    _ => String::new(),
                };
                format!(
                    r#"<label class="flex items-start gap-2 rounded-box border border-base-300 bg-base-100 p-2 text-xs cursor-pointer">
                        <input type="checkbox" name="absorbs" value="{id}" class="checkbox checkbox-sm mt-0.5" checked>
                        <span class="min-w-0 flex-1">{step_badge}<span class="badge badge-outline badge-xs mr-1">L{level}</span>{text}</span>
                    </label>"#,
                    level = item.access_level.as_i16(),
                    text = escape_html_text(text),
                )
            })
            .collect();
        format!(r#"<div class="space-y-2">{items}</div>"#)
    };

    let mut skill_opts = String::from(r#"<option value="">Create a new skill…</option>"#);
    let mut attachment_notes = String::new();
    for skill in ctx.attached_skills {
        let Some(usage) = ctx.skill_usage.get(&skill.skill_id) else {
            continue;
        };
        let val = format!("{}:{}", skill.skill_id, skill.current_revision_id);
        skill_opts.push_str(&format!(
            r#"<option value="{val}">Update: {name} ({slug} · Rev #{rev})</option>"#,
            val = escape_html_attr(&val),
            name = escape_html_text(&skill.skill_name),
            slug = escape_html_text(skill.skill_slug.as_str()),
            rev = skill.current_revision_number,
        ));
        attachment_notes.push_str(&format!(
            "<div><strong>{}</strong>{}</div>",
            escape_html_text(&skill.skill_name),
            fold_attachment_scope(&usage.layers, usage.hidden_layer_count)
        ));
    }

    format!(
        r##"<section id="{id}" data-dw-section hx-sync="unset" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-4">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <div>
                    <h2 class="font-semibold">{title}</h2>
                    <p class="text-xs opacity-70">Fold selected learnings into one skill revision at a level that covers its sources. Runs need clearance to use it.</p>
                </div>
                <a class="btn btn-ghost btn-xs" href="{cancel_attr}" hx-get="{cancel_attr}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML">Back</a>
            </div>
            {alerts}
            {step_selector}
            <form method="post" action="{post_attr}" hx-post="{post_attr}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML" hx-disabled-elt="{disabled}">
                <fieldset id="fold-operands" class="space-y-3">
                {step_field}
                <div class="space-y-1">
                    <span class="text-xs font-semibold">Learnings to absorb (1–{max_absorbs})</span>
                    {learnings_html}
                </div>
                <label class="flex flex-col gap-1" for="fold-target-skill">
                    <span class="text-xs font-semibold">Target skill</span>
                    <select id="fold-target-skill" name="target_skill" class="select select-sm w-full">{skill_opts}</select>
                </label>
                {attachment_notes}
                <div class="grid gap-2 sm:grid-cols-2">
                    <label class="flex flex-col gap-1" for="fold-new-slug">
                        <span class="text-xs">New skill slug (when creating new)</span>
                        <input id="fold-new-slug" name="new_slug" class="input input-sm w-full font-mono" maxlength="80" placeholder="e.g. billing-refund-rules">
                    </label>
                    <label class="flex flex-col gap-1" for="fold-new-name">
                        <span class="text-xs">New skill name (when creating new)</span>
                        <input id="fold-new-name" name="new_name" class="input input-sm w-full" maxlength="120" placeholder="e.g. Billing refund rules">
                    </label>
                </div>
                <label class="flex flex-col gap-1" for="fold-new-description">
                    <span class="text-xs">New skill description (when creating new)</span>
                    <input id="fold-new-description" name="new_description" class="input input-sm w-full" maxlength="500" placeholder="Short summary of what this skill covers">
                </label>
                <label class="flex flex-col gap-1" for="fold-instructions">
                    <span class="text-xs font-semibold">Full skill instructions (1–{max_bytes} bytes)</span>
                    <textarea id="fold-instructions" name="instructions" rows="6" class="textarea text-sm w-full" maxlength="{max_bytes}" required></textarea>
                </label>
                <div class="flex flex-wrap items-center gap-2">
                    <button type="submit" class="btn btn-primary btn-sm">Fold into skill</button>
                    <a class="btn btn-ghost btn-sm" href="{cancel_attr}" hx-get="{cancel_attr}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML">Cancel</a>
                </div>
                </fieldset>
            </form>
        </section>"##,
        disabled = if ctx.step_choices.is_empty() {
            "find button[type='submit']"
        } else {
            "#fold-step-key, find button[type='submit']"
        },
        id = escape_html_attr(ctx.container_id),
        title = escape_html_text(ctx.title),
        max_absorbs = limits::MAX_FOLD_ABSORBS,
        max_bytes = limits::MAX_FOLD_INSTRUCTIONS_BYTES,
    )
}
