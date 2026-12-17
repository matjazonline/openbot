//! The deployment operator's companies: what each is running now, and the limits they work under.
//!
//! The live part of each page refreshes itself and holds no form, so a refresh never clears a
//! limit that is being typed.

use url::form_urlencoded;
use uuid::Uuid;

use super::{
    chart::thousands,
    dashboard::{Stat, panel, relative_time, stat, stat_row},
    error_alert, escape_html_text,
    mailbox::{MailboxUser, UiSection, UiShell, ui_shell},
    workflow_runs::run_state_badge,
};
use crate::{
    application::{
        company_load::{
            CompanyActivity, CompanyLoad, MAX_OPEN_RUNS, OpenRun, OpenRunStatus, RunPlace,
            WorkerSlots,
        },
        workflow::{
            capacity::{InstalledCapacity, MAX_TOTAL_JOBS},
            work_limits::{WorkLimit, WorkLimits},
        },
    },
    entities::dashboard::DashboardWindow,
    services::inbound_event_worker::WORKER_CONCURRENCY,
    use_cases::operator_companies::{
        COMPANIES_PER_PAGE, CompaniesOverview, CompanySearch, CompanyWork, MAX_COMPANY_PAGE,
        MAX_COMPANY_SEARCH,
    },
};

pub const OPERATOR_COMPANIES_PATH: &str = "/ui/operator/companies";

/// A refused submission: why it was not saved, and what was typed unless the form should show
/// what is stored now.
pub struct RefusedLimits {
    pub typed: Option<TypedLimits>,
    pub error: String,
}

pub struct TypedLimits {
    pub total: String,
    pub per_company: String,
    pub work: WorkLimits<String>,
}

pub struct RefusedCompanyLimits {
    pub typed: Option<TypedCompanyLimits>,
    pub error: String,
}

pub struct TypedCompanyLimits {
    pub jobs: String,
    pub work: WorkLimits<String>,
}

pub fn operator_company_path(company: Uuid) -> String {
    format!("{OPERATOR_COMPANIES_PATH}/{company}")
}

pub fn operator_companies_page(
    user: &MailboxUser<'_>,
    overview: &CompaniesOverview,
    search: &CompanySearch,
    refused: Option<&RefusedLimits>,
) -> String {
    let content = format!(
        r##"<main class="flex-1 overflow-auto p-8"><div class="mx-auto max-w-6xl space-y-6">
            <div>
                <h1 class="text-2xl font-bold">Companies and limits</h1>
                <p class="opacity-70">What every company is running, and how much each may run at once.</p>
            </div>
            {limits}
            <form method="get" action="{OPERATOR_COMPANIES_PATH}" class="flex items-end gap-2">
                <label class="block text-sm">Find a company
                    <input class="input input-sm w-full" type="search" name="q" maxlength="{MAX_COMPANY_SEARCH}" value="{q}" placeholder="Name or slug">
                </label>
                <button class="btn btn-sm" type="submit">Search</button>
            </form>
            <div id="operator-companies-live" class="space-y-6" hx-get="{OPERATOR_COMPANIES_PATH}/live{query}"
                hx-trigger="every 15s" hx-swap="innerHTML" hx-sync="this:replace">{live}</div>
        </div></main>"##,
        limits = limits_form(&overview.capacity, refused),
        q = escape_html_text(search.text.as_deref().unwrap_or("")),
        query = escape_html_text(&search_query(search, search.page)),
        live = operator_companies_live(overview, search),
    );
    operator_shell("Companies and limits", user, &content)
}

/// The part of the list page that refreshes.
pub fn operator_companies_live(overview: &CompaniesOverview, search: &CompanySearch) -> String {
    let policy = overview.capacity.policy;
    let running = overview.load.running_jobs;
    let slots = overview
        .load
        .workers
        .map_or_else(|| "—".to_owned(), |workers| workers.slots.to_string());
    format!(
        "{usage}{note}{table}{pager}",
        usage = stat_row(
            "Workflow jobs right now",
            &format!(
                "{}{}{}",
                stat(Stat::new(
                    "Running",
                    &format!("{running} / {}", policy.global()),
                    "of the total limit",
                )),
                stat(Stat::new(
                    "Per company",
                    &policy.company().to_string(),
                    "default limit",
                )),
                stat(Stat::new(
                    "Worker slots",
                    &slots,
                    &worker_caption(overview.load.workers),
                )),
            ),
        ),
        note = slots_note(policy.global(), overview.load.workers),
        table = companies_table(overview, search),
        pager = pager(search, overview.more),
    )
}

fn worker_caption(workers: Option<WorkerSlots>) -> String {
    match workers {
        Some(WorkerSlots { machines: 1, .. }) => "on 1 machine".into(),
        Some(WorkerSlots { machines, .. }) => format!("on {machines} machines"),
        None => "no machine reported in the last minute".into(),
    }
}

/// The total limit is only half of capacity: without a free worker slot no job starts.
fn slots_note(total: u16, workers: Option<WorkerSlots>) -> String {
    match workers {
        Some(workers) if workers.slots < i64::from(total) => format!(
            r#"<p class="text-sm opacity-70">At most {slots} jobs run at once, because there are only {slots} worker slots. To use more of the total limit, raise <code>WORKFLOW_WORKER_SLOTS</code> or add machines.</p>"#,
            slots = workers.slots,
        ),
        _ => String::new(),
    }
}

/// One limit's number field.
struct LimitField<'a> {
    name: &'a str,
    label: &'a str,
    hint: &'a str,
    min: u16,
    max: u16,
    value: &'a str,
    /// What a blank field means; `None` where it may not be blank.
    default: Option<u16>,
}

fn limit_field(field: &LimitField<'_>) -> String {
    let blank = field.default.map_or_else(
        || "required".to_owned(),
        |default| format!(r#"placeholder="Default: {default}""#),
    );
    format!(
        r#"<div><label class="block text-sm">{label}
            <input class="input input-sm w-full" type="number" name="{name}" min="{min}" max="{max}" {blank} value="{value}" aria-describedby="{name}-hint"></label>
            <p id="{name}-hint" class="mt-1 text-xs opacity-70">{hint}</p></div>"#,
        label = escape_html_text(field.label),
        name = field.name,
        min = field.min,
        max = field.max,
        value = escape_html_text(field.value),
        hint = escape_html_text(field.hint),
    )
}

fn work_limit_hint(limit: WorkLimit) -> String {
    match limit {
        WorkLimit::TriggerRuns => {
            "Active at once. Past this, webhook deliveries wait and watchers check again later.".into()
        }
        WorkLimit::QueuedRuns => "Past this, messages, schedules and webhooks wait for up to 24 hours, and starting a run by hand is refused.".into(),
        WorkLimit::InboundEvents => format!(
            "Slack, Teams, WhatsApp and Resend email events. Each machine handles {WORKER_CONCURRENCY} at once for all companies."
        ),
        WorkLimit::MemoryCalls => "Recall and memory tools, at once on each machine. A machine's last free slot stays for other companies.".into(),
        WorkLimit::BackgroundMemoryCalls => "Saves and setup, at once. The last free slot stays for other companies.".into(),
    }
}

/// The fields of every limit but the job limits. `default` is `None` on the form that sets them.
fn work_limit_fields(values: &WorkLimits<String>, default: Option<&WorkLimits>) -> String {
    WorkLimit::ALL
        .iter()
        .map(|limit| {
            limit_field(&LimitField {
                name: limit.key(),
                label: limit.label(),
                hint: &work_limit_hint(*limit),
                min: 1,
                max: limit.max(),
                value: values.get(*limit),
                default: default.map(|default| *default.get(*limit)),
            })
        })
        .collect()
}

fn limits_panel(
    action: &str,
    revision: i64,
    error: Option<&str>,
    fields: &str,
    note: &str,
) -> String {
    panel(
        "Limits",
        &format!(
            r##"<div class="space-y-3 p-4">{error}
            <form method="post" action="{action}" data-submit="busy-once" data-pending-label="Saving…" class="space-y-3">
                <input type="hidden" name="expected_revision" value="{revision}">
                <div class="grid items-start gap-4 sm:grid-cols-2 md:grid-cols-3">{fields}</div>
                <button class="btn btn-primary btn-sm" type="submit"><span data-label>Save limits</span></button>
            </form>
            <p class="text-sm opacity-70">{note}</p></div>"##,
            error = error.map(error_alert).unwrap_or_default(),
            note = escape_html_text(note),
        ),
    )
}

fn limits_form(capacity: &InstalledCapacity, refused: Option<&RefusedLimits>) -> String {
    let stored = TypedLimits {
        total: capacity.policy.global().to_string(),
        per_company: capacity.policy.company().to_string(),
        work: WorkLimits::from_fn(|limit| capacity.work.get(limit).to_string()),
    };
    let shown = refused
        .and_then(|refused| refused.typed.as_ref())
        .unwrap_or(&stored);
    let changed = match &capacity.changed {
        Some(change) => format!(
            "Last changed {} by {}.",
            relative_time(change.at),
            change.by.as_deref().unwrap_or("a deleted account"),
        ),
        None => "These are the defaults.".into(),
    };
    let jobs = [
        LimitField {
            name: "total",
            label: "Total jobs",
            hint: "Workflow jobs running at once, across all companies.",
            min: 2,
            max: MAX_TOTAL_JOBS,
            value: &shown.total,
            default: None,
        },
        LimitField {
            name: "per_company",
            label: "Jobs per company",
            hint: "Must be below the total.",
            min: 1,
            max: MAX_TOTAL_JOBS - 1,
            value: &shown.per_company,
            default: None,
        },
    ]
    .iter()
    .map(limit_field)
    .collect::<String>();
    limits_panel(
        &format!("{OPERATOR_COMPANIES_PATH}/limits"),
        capacity.revision,
        refused.map(|refused| refused.error.as_str()),
        &(jobs + &work_limit_fields(&shown.work, None)),
        &format!(
            "All but the total apply to each company without its own limit. A change applies to new work; what already runs finishes. {changed}"
        ),
    )
}

fn companies_table(overview: &CompaniesOverview, search: &CompanySearch) -> String {
    if overview.companies.is_empty() {
        let message = if search.text.is_some() {
            "No company matches that search."
        } else {
            "No companies here."
        };
        return panel(
            "Companies",
            &format!(r#"<p class="p-4 text-sm opacity-70">{message}</p>"#),
        );
    }
    let rows: String = overview
        .companies
        .iter()
        .map(|company| company_row(&overview.capacity, company))
        .collect();
    panel(
        "Companies, busiest first",
        &format!(
            r#"<div class="overflow-x-auto"><table class="table table-sm dw-work-table"><thead><tr>
                <th scope="col">Company</th><th scope="col">Running jobs</th><th scope="col">Queued jobs</th>
                <th scope="col">Active runs</th><th scope="col">Waiting runs</th><th scope="col">Failed runs (24h)</th>
            </tr></thead><tbody>{rows}</tbody></table></div>"#
        ),
    )
}

fn company_row(capacity: &InstalledCapacity, company: &CompanyLoad) -> String {
    let own = if company.own_limit.is_some() {
        r#" <span class="badge badge-ghost badge-sm">own limit</span>"#
    } else {
        ""
    };
    format!(
        r#"<tr><th scope="row"><a class="link link-hover" href="{href}">{name}</a><span class="block text-xs font-normal">{slug}</span></th>
            <td>{running} / {limit}{own}</td><td>{ready}</td><td>{active}</td><td>{waiting}</td><td>{failed}</td></tr>"#,
        href = operator_company_path(company.id),
        name = escape_html_text(&company.name),
        slug = escape_html_text(&company.slug),
        running = company.running_jobs,
        limit = capacity.policy.company_limit(company.own_limit),
        ready = company.ready_jobs,
        active = company.active_runs,
        waiting = company.waiting_runs,
        failed = company.failed_runs,
    )
}

fn search_query(search: &CompanySearch, page: i64) -> String {
    let mut query = form_urlencoded::Serializer::new(String::new());
    if let Some(text) = &search.text {
        query.append_pair("q", text);
    }
    if page > 0 {
        query.append_pair("page", &page.to_string());
    }
    let query = query.finish();
    if query.is_empty() {
        query
    } else {
        format!("?{query}")
    }
}

fn pager(search: &CompanySearch, more: bool) -> String {
    let link = |label: &str, page: i64| {
        format!(
            r#"<a class="btn btn-sm" href="{OPERATOR_COMPANIES_PATH}{}">{label}</a>"#,
            escape_html_text(&search_query(search, page))
        )
    };
    let previous = (search.page > 0).then(|| link("Previous", search.page - 1));
    let next = (more && search.page < MAX_COMPANY_PAGE).then(|| link("Next", search.page + 1));
    if previous.is_none() && next.is_none() {
        return String::new();
    }
    format!(
        r#"<nav class="flex items-center gap-2" aria-label="Companies pages">{}{}<span class="text-sm opacity-70">Page {}, {COMPANIES_PER_PAGE} companies each</span></nav>"#,
        previous.unwrap_or_default(),
        next.unwrap_or_default(),
        search.page + 1,
    )
}

pub fn operator_company_page(
    user: &MailboxUser<'_>,
    work: &CompanyWork,
    activity: &CompanyActivity,
    refused: Option<&RefusedCompanyLimits>,
) -> String {
    let company = &work.load;
    let content = format!(
        r##"<main class="flex-1 overflow-auto p-8"><div class="mx-auto max-w-6xl space-y-6">
            <div>
                <a class="link text-sm" href="{OPERATOR_COMPANIES_PATH}">All companies</a>
                <h1 class="text-2xl font-bold">{name}</h1>
                <p class="text-sm opacity-70">{slug} · <a class="link" href="/ui/dashboard?company_id={id}&amp;window={window}">Queue, latency and delivery metrics</a></p>
            </div>
            {limit}
            <div id="operator-company-live" class="space-y-6" hx-get="{path}/live"
                hx-trigger="every 15s" hx-swap="innerHTML" hx-sync="this:replace">{live}</div>
            {activity}
        </div></main>"##,
        name = escape_html_text(&company.name),
        slug = escape_html_text(&company.slug),
        id = company.id,
        window = DashboardWindow::last_day().slug(),
        limit = company_limits_form(work, refused),
        path = operator_company_path(company.id),
        live = operator_company_live(work),
        activity = activity_panels(activity, &work.own.limits.work.over(work.capacity.work)),
    );
    operator_shell(&company.name, user, &content)
}

fn company_limits_form(work: &CompanyWork, refused: Option<&RefusedCompanyLimits>) -> String {
    let policy = work.capacity.policy;
    let own = &work.own.limits;
    let text = |limit: Option<u16>| limit.map(|limit| limit.to_string()).unwrap_or_default();
    let stored = TypedCompanyLimits {
        jobs: text(own.jobs),
        work: WorkLimits::from_fn(|limit| text(*own.work.get(limit))),
    };
    let shown = refused
        .and_then(|refused| refused.typed.as_ref())
        .unwrap_or(&stored);
    let applied = policy.company_limit(own.jobs);
    let clamped = match own.jobs {
        Some(limit) if limit > applied => format!(
            " This company's job limit is {limit}, but only {applied} applies while the total is {}.",
            policy.global()
        ),
        _ => String::new(),
    };
    let jobs = limit_field(&LimitField {
        name: "jobs",
        label: "Jobs at once",
        hint: &format!("Must be below the total of {}.", policy.global()),
        min: 1,
        max: policy.global() - 1,
        value: &shown.jobs,
        default: Some(policy.company()),
    });
    limits_panel(
        &format!("{}/limits", operator_company_path(work.load.id)),
        work.own.revision,
        refused.map(|refused| refused.error.as_str()),
        &(jobs + &work_limit_fields(&shown.work, Some(&work.capacity.work))),
        &format!("Leave a limit blank to use the default.{clamped}"),
    )
}

/// The part of a company's page that refreshes.
pub fn operator_company_live(work: &CompanyWork) -> String {
    let load = &work.load;
    let limit = work.capacity.policy.company_limit(load.own_limit);
    format!(
        "{stats}{runs}",
        stats = stat_row(
            "Right now",
            &format!(
                "{}{}{}{}",
                stat(Stat::new(
                    "Running jobs",
                    &format!("{} / {limit}", load.running_jobs),
                    "of this company's limit",
                )),
                stat(Stat::new(
                    "Queued jobs",
                    &load.ready_jobs.to_string(),
                    "due, not started",
                )),
                stat(Stat::new(
                    "Active runs",
                    &load.active_runs.to_string(),
                    "queued or running",
                )),
                stat(Stat::new(
                    "Waiting runs",
                    &load.waiting_runs.to_string(),
                    "parked, using no job slot",
                )),
            ),
        ),
        runs = open_runs_panel(&work.runs),
    )
}

fn open_runs_panel(runs: &[OpenRun]) -> String {
    if runs.is_empty() {
        return panel(
            "Current runs",
            r#"<p class="p-4 text-sm opacity-70">No unfinished runs.</p>"#,
        );
    }
    let rows: String = runs.iter().map(open_run_row).collect();
    let cut = if runs.len() as i64 >= MAX_OPEN_RUNS {
        format!(
            r#"<p class="px-4 pb-3 text-xs opacity-70">Only {MAX_OPEN_RUNS} runs are listed: active ones first, then waiting ones, oldest first in each.</p>"#
        )
    } else {
        String::new()
    };
    panel(
        "Current runs",
        &format!(
            r#"<div class="overflow-x-auto"><table class="table table-sm dw-work-table"><thead><tr>
                <th scope="col">Workflow</th><th scope="col">Where</th><th scope="col">Status</th><th scope="col">Step</th><th scope="col">Started</th><th scope="col">Deadline (UTC)</th><th scope="col">Run</th>
            </tr></thead><tbody>{rows}</tbody></table></div>{cut}"#
        ),
    )
}

fn open_run_row(run: &OpenRun) -> String {
    let place = match &run.place {
        RunPlace::Desk(name) => name.as_str(),
        RunPlace::Direct => "Direct conversation",
        RunPlace::CompanyWide => "Company-wide",
    };
    let status = match &run.status {
        OpenRunStatus::Running => run_state_badge("running", None),
        OpenRunStatus::Queued => run_state_badge("queued", None),
        OpenRunStatus::Waiting(reason) => run_state_badge("waiting", reason.as_deref()),
    };
    format!(
        r#"<tr><th scope="row">{workflow}</th><td>{place}</td><td>{status}</td><td>{step}</td><td>{started}</td><td>{deadline}</td><td class="font-mono text-xs">{id}</td></tr>"#,
        workflow = escape_html_text(&run.workflow),
        place = escape_html_text(place),
        step = escape_html_text(run.step.as_deref().unwrap_or("—")),
        started = relative_time(run.created_at),
        deadline = run.deadline.format("%b %-d %H:%M"),
        id = run.id,
    )
}

fn activity_panels(activity: &CompanyActivity, limits: &WorkLimits) -> String {
    format!(
        "{held}{runs}{usage}",
        held = stat_row(
            "Held against this company's limits",
            &format!(
                "{}{}",
                stat(Stat::new(
                    WorkLimit::TriggerRuns.label(),
                    &format!("{} / {}", activity.trigger_runs, limits.trigger_runs),
                    "active",
                )),
                stat(Stat::new(
                    WorkLimit::QueuedRuns.label(),
                    &format!("{} / {}", activity.waiting_to_start, limits.queued_runs),
                    "top-level runs",
                )),
            ),
        ),
        runs = stat_row(
            "Runs finished in the last 24 hours",
            &format!(
                "{}{}{}",
                stat(Stat::new(
                    "Succeeded",
                    &thousands(activity.succeeded_runs),
                    "top-level runs",
                )),
                stat(
                    Stat::new("Failed", &thousands(activity.failed_runs), "top-level runs")
                        .alarming(activity.failed_runs > 0)
                ),
                stat(Stat::new(
                    "Cancelled",
                    &thousands(activity.cancelled_runs),
                    "top-level runs",
                )),
            ),
        ),
        usage = stat_row(
            "Model use in the last 24 hours",
            &format!(
                "{}{}{}",
                stat(Stat::new(
                    "Model calls",
                    &thousands(activity.model_calls),
                    "requested",
                )),
                stat(Stat::new(
                    "Input tokens",
                    &thousands(activity.input_tokens),
                    "settled calls",
                )),
                stat(Stat::new(
                    "Output tokens",
                    &thousands(activity.output_tokens),
                    "settled calls",
                )),
            ),
        ),
    )
}

fn operator_shell(title: &str, user: &MailboxUser<'_>, content: &str) -> String {
    ui_shell(&UiShell {
        title,
        user,
        company: None,
        section: UiSection::Dashboard,
        content,
    })
}
