//! The Departments workspace's pages with live work (UI-DEP-WS2-B4-F1): the real handlers over a
//! company with leads, members, runs in every open state and failures needing attention.
//! `department_workspace_live_`.
use super::*;
use crate::adapters::http::routes::department_workspace_get;
use crate::application::workflow::activation::{ActivationRequest, WorkflowJobId};
use crate::application::workflow::decisions::{DecisionId, WorkflowDecisions};
use axum::http::StatusCode;

/// The fixture's company with a person and an agent leading, members, and work on two desks.
struct Live {
    org: Org,
    /// Ops's runs: running, waiting, two failed and one succeeded.
    ops_runs: Vec<(RunStateName, RunId)>,
}

impl Live {
    async fn new() -> Self {
        let org = Box::pin(Org::new()).await;
        let p = org.p().clone();
        let departments = department_use_cases(&p);
        let agent = crate::adapters::persistence::department::tests::company_agent(
            &p,
            org.company,
            org.owner,
            "triage",
        )
        .await;
        let (colleague, colleague_principal) =
            person(&p, org.company, CompanyAccessRole::Member).await;
        for (user, name) in [
            (org.ops_lead, "dana.lee"),
            (org.support_lead, "sam.ortiz"),
            (colleague, "riley.chen"),
        ] {
            sqlx::query("UPDATE users SET username = $2 WHERE id = $1")
                .bind(user)
                .bind(name)
                .execute(p.pool())
                .await
                .unwrap();
        }
        for principal in [agent, colleague_principal] {
            departments
                .add_member(org.owner, org.company, org.support.id, principal)
                .await
                .unwrap();
        }
        departments
            .assign_role(
                org.owner,
                org.company,
                org.tier2.id,
                crate::application::ports::department::DepartmentRoleAssignment {
                    role: DepartmentRole::Lead,
                    principal: agent,
                    decider: false,
                },
            )
            .await
            .unwrap();
        let ops_desk = org.desk(&org.ops);
        let support_desk = org.desk(&org.support);
        let ops = org.binding_on(desk(ops_desk)).await;
        let support = org.binding_on(desk(support_desk)).await;
        let mut ops_runs = Vec::new();
        for (index, state) in [
            RunStateName::Running,
            RunStateName::Waiting,
            RunStateName::Failed,
            RunStateName::Failed,
            RunStateName::Succeeded,
        ]
        .into_iter()
        .enumerate()
        {
            let run = org
                .run(ops, desk(ops_desk), &format!("ops-{index}"), state)
                .await;
            ops_runs.push((state, run));
        }
        for (index, state) in [
            RunStateName::Running,
            RunStateName::Queued,
            RunStateName::Failed,
        ]
        .into_iter()
        .enumerate()
        {
            org.run(
                support,
                desk(support_desk),
                &format!("support-{index}"),
                state,
            )
            .await;
        }
        Self { org, ops_runs }
    }

    /// [`page`] in this fixture's company.
    async fn get(&self, user: Uuid, url: &str) -> String {
        page(&self.org, user, url).await
    }

    fn runs(&self, state: RunStateName) -> Vec<Uuid> {
        self.ops_runs
            .iter()
            .filter(|(run_state, _)| *run_state == state)
            .map(|(_, run)| run.as_uuid())
            .collect()
    }

    fn map(&self) -> String {
        format!(
            "/ui/departments?company_id={}&department_id={}",
            self.org.company, self.org.ops.id
        )
    }

    fn detail(&self, department: &Department, tab: &str) -> String {
        format!(
            "/ui/departments/{}?company_id={}&tab={tab}",
            department.id, self.org.company
        )
    }
}

/// One GET of `url` as `user` in `org`, through the route's extractor and handler.
async fn page(org: &Org, user: Uuid, url: &str) -> String {
    let p = org.p();
    sqlx::query("UPDATE users SET email_verified_at = now() WHERE id = $1")
        .bind(user)
        .execute(p.pool())
        .await
        .unwrap();
    let account = crate::use_cases::user::UserPersistence::get_by_id(p, user)
        .await
        .unwrap()
        .unwrap();
    let (status, body) = department_workspace_get(
        account,
        Arc::new(workspace(p)),
        Arc::new(crate::use_cases::company::CompanyUseCases::new(Arc::new(
            p.clone(),
        ))),
        url,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{url}: {body}");
    body
}

/// The number in the summary's `class` indicator.
fn metric<'a>(body: &'a str, class: &str) -> &'a str {
    let rest = &body[body.find(&format!(r#"class="dw-metric {class}""#)).unwrap()..];
    let start = rest.find("<strong>").unwrap() + "<strong>".len();
    &rest[start..start + rest[start..].find("</strong>").unwrap()]
}

/// The map card of `department`.
fn node(body: &str, department: DepartmentId) -> &str {
    let at = body
        .find(&format!(r#"data-dw-node="{department}""#))
        .unwrap();
    &body[at..at + body[at..].find("</article>").unwrap()]
}

/// From `start` to the end of its section.
fn section<'a>(body: &'a str, start: &str) -> &'a str {
    let at = body.find(start).unwrap();
    &body[at..at + body[at..].find("</section>").unwrap()]
}

/// With live work, every count agrees across the summary, the map card and the department page;
/// rows name their workflow, desk, owner and state; an administrator gets Review and run links
/// and a manager who is not one gets the same items without them; leads show as a person or an
/// AI with an avatar.
#[tokio::test]
async fn department_workspace_live_pages_show_work_attention_leads_and_members() {
    let live = Box::pin(Live::new()).await;
    let org = &live.org;
    let company = org.company;
    let run_link = |run: Uuid| format!("/ui/workflow-runs?company_id={company}&amp;run_id={run}");

    let map = live.get(org.owner, &live.map()).await;
    let ops_card = node(&map, org.ops.id);
    for shown in ["1 running", "1 waiting", "2 attention"] {
        assert!(ops_card.contains(shown), "{shown}: {ops_card}");
    }
    assert!(ops_card.contains("<strong>dana.lee</strong><small>Person · Lead</small>"));
    assert!(node(&map, org.support.id).contains("1 running"));
    let tier2_card = node(&map, org.tier2.id);
    assert!(
        tier2_card.contains("<strong>Agent triage</strong><small>AI · Lead</small>"),
        "an agent leads Tier 2: {tier2_card}"
    );
    assert_eq!(
        (metric(&map, "running"), metric(&map, "attention")),
        ("2", "3"),
        "the company summary adds Support's running run and failure"
    );
    // The inspector previews three items, attention first, then the newest open run.
    let inspector = &map[map.find(r#"data-dw-key="inspector""#).unwrap()..];
    for failed in live.runs(RunStateName::Failed) {
        assert!(inspector.contains(&format!(r#"href="{}">Review"#, run_link(failed))));
    }
    let newest = live.runs(RunStateName::Waiting)[0];
    assert!(inspector.contains(&format!(r#"data-dw-key="run-{newest}""#)));
    assert_eq!(
        ["running", "waiting", "attention", "done"].map(|class| metric(inspector, class)),
        ["1", "1", "2", "1"],
        "the inspector agrees with the card"
    );

    let overview = live
        .get(org.owner, &live.detail(&org.ops, "overview"))
        .await;
    assert_eq!(
        ["running", "waiting", "attention", "done"].map(|class| metric(&overview, class)),
        ["1", "1", "2", "1"],
        "the page agrees with the card"
    );
    assert!(overview.contains(r#"<div class="avatar avatar-placeholder shrink-0">"#));
    let attention = section(&overview, "Needs attention");
    for failed in live.runs(RunStateName::Failed) {
        assert!(
            attention.contains(&format!(
                r#"<a class="btn btn-primary btn-sm" href="{}">Review"#,
                run_link(failed)
            )),
            "{attention}"
        );
    }
    let work = section(&overview, "Work in progress");
    for (state, run) in [
        (RunStateName::Running, "running"),
        (RunStateName::Waiting, "waiting"),
    ] {
        let run_id = live.runs(state)[0];
        let row = &work[work
            .find(&format!(r#"data-dw-key="run-{run_id}""#))
            .unwrap()..];
        let row = &row[..row.find("</li>").unwrap()];
        assert!(row.contains(&format!(
            r#"<a href="{}"><strong>Workflow</strong></a>"#,
            run_link(run_id)
        )));
        assert!(row.contains("<small>Unassigned · Ops</small>"), "{row}");
        assert!(row.contains(&format!(r#"<span class="dw-status {run}">{run}</span>"#)));
    }

    let led = live
        .get(org.ops_lead, &live.detail(&org.ops, "overview"))
        .await;
    assert_eq!(
        metric(&led, "attention"),
        "2",
        "the lead sees the same items"
    );
    let attention = section(&led, "Needs attention");
    assert_eq!(attention.matches("no page to open from here").count(), 2);
    assert!(
        !attention.contains("Review<"),
        "no Review link for a non-administrator"
    );
    assert!(
        !section(&led, "Work in progress").contains("/ui/workflow-runs"),
        "run pages are administration"
    );

    let activity = live
        .get(org.owner, &live.detail(&org.ops, "activity"))
        .await;
    for (_, run) in &live.ops_runs {
        assert!(activity.contains(&format!(r#"data-dw-key="event-{run}-1""#)));
        assert!(activity.contains(&run_link(run.as_uuid())));
    }
    assert!(activity.contains("<small>admitted · Ops · workflow_owner</small>"));
    assert!(!activity.contains("<time><time"));

    let members = live
        .get(org.owner, &live.detail(&org.support, "members"))
        .await;
    assert!(members.contains("<h2>Members · 1 AI agent · 1 person</h2>"));
    assert!(members.contains("<strong>sam.ortiz</strong><small>Person · Lead</small>"));
    assert!(members.contains("<strong>riley.chen</strong><small>Person</small>"));
    assert!(members.contains("<strong>Agent triage</strong><small>AI</small>"));
}

/// The decision `run` parks, as production parks it.
async fn park(p: &PostgresPersistence, company: Uuid, run: RunId) -> DecisionId {
    let (execution, job): (Uuid, Uuid) = sqlx::query_as(
        "SELECT execution.id, task.id FROM workflow_executions AS execution \
         JOIN background_tasks AS task ON task.workflow_execution_id = execution.id \
         WHERE execution.company_id = $1 AND execution.run_id = $2",
    )
    .bind(company)
    .bind(run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let scope = ActivationRequest {
        company: CompanyId::new(company),
        run,
        execution: ExecutionId::new(execution),
        job: WorkflowJobId(job),
    };
    p.park_decision(
        scope,
        &super::super::super::approval_test_support::notices(p),
    )
    .await
    .unwrap()
    .unwrap();
    DecisionId(
        sqlx::query_scalar(
            "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
        )
        .bind(company)
        .bind(run.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap(),
    )
}

/// A decision on a desk links from a lead's Needs attention to its page, though the lead is not
/// its reviewer, because that page opens for whoever can read the desk and a manager's items are
/// on desks they read (ws2 B1-F6). The page's own read admits the Ops lead and the Support lead,
/// a member of a child department who reads the members-only Ops desk without being listed, and
/// refuses a member outside Ops.
#[tokio::test]
async fn department_workspace_live_a_lead_opens_a_decision_on_a_managed_desk() {
    let org = Box::pin(Org::deciding()).await;
    let p = org.p();
    let ops_desk = org.desk(&org.ops);
    let binding = org.binding_on(desk(ops_desk)).await;
    let run = org
        .run(binding, desk(ops_desk), "decide", RunStateName::Queued)
        .await;
    let decision = park(p, org.company, run).await;

    let led = page(
        &org,
        org.ops_lead,
        &format!(
            "/ui/departments/{}?company_id={}&tab=overview",
            org.ops.id, org.company
        ),
    )
    .await;
    let attention = section(&led, "Needs attention");
    assert!(
        attention.contains(&format!(
            r#"<a class="btn btn-primary btn-sm" href="/ui/workflow-decisions/{}">Review"#,
            decision.0
        )),
        "{attention}"
    );
    let read = async |user: Uuid| {
        p.read_decision(
            CompanyId::new(org.company),
            WorkflowActor::authenticated(user).unwrap(),
            decision,
        )
        .await
    };
    for reader in [org.ops_lead, org.support_lead] {
        let view = read(reader).await.unwrap();
        assert_eq!(
            (view.decision, view.can_submit),
            (decision, false),
            "it opens, read-only, for a reader who is not its reviewer"
        );
    }
    let refused = read(org.member).await;
    assert!(
        matches!(
            refused,
            Err(crate::application::app_error::AppError::NotFound(_))
        ),
        "the decision page stays closed to a member outside Ops: {refused:?}"
    );
}

/// Exports the live pages for `scripts/tests/departments-browser.mjs` into
/// `$DEPARTMENT_BROWSER_FIXTURES/live`, with their own `manifest.json` and `ids.json`. Run with
/// `department_workspace_export_browser_fixtures` by `check_browser_fixtures` and CI.
#[tokio::test]
#[ignore = "exports browser fixtures; run by check_browser_fixtures before departments-browser.mjs"]
async fn department_workspace_export_browser_fixtures_live() {
    let folder = std::path::PathBuf::from(
        std::env::var("DEPARTMENT_BROWSER_FIXTURES")
            .expect("DEPARTMENT_BROWSER_FIXTURES names the export folder"),
    )
    .join("live");
    std::fs::create_dir_all(&folder).unwrap();
    let live = Box::pin(Live::new()).await;
    let org = &live.org;
    sqlx::query("UPDATE companies SET name = 'Acme' WHERE id = $1")
        .bind(org.company)
        .execute(org.p().pool())
        .await
        .unwrap();
    let urls = [
        live.map(),
        format!("{}&view=directory", live.map()),
        format!("{}&view=building", live.map()),
        format!("{}&view=building&floor=0", live.map()),
        live.detail(&org.ops, "overview"),
        live.detail(&org.ops, "work"),
        live.detail(&org.ops, "activity"),
        live.detail(&org.support, "members"),
    ];
    let mut manifest = Vec::new();
    for url in urls {
        let body = live.get(org.owner, &url).await;
        let file = format!("page-{}.html", manifest.len());
        std::fs::write(folder.join(&file), &body).unwrap();
        manifest.push(serde_json::json!({"url": url, "file": file}));
    }
    std::fs::write(
        folder.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(
        folder.join("ids.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "company": org.company,
            "ops": org.ops.id,
            "support": org.support.id,
            "tier2": org.tier2.id,
        }))
        .unwrap(),
    )
    .unwrap();
}
