//! The runs workspace over the production engine and a database of its own: lineage and steps
//! of a run with a child, paging over runs on channels an admin cannot see, other tenants and
//! plain members, hostile content and the CSRF boundary. The controls, the event stream and the
//! page renderings have their own files below.
use super::*;
use crate::adapters::http::routes::workflows::bindings::{
    BindingRequest, configure_binding, set_binding_activity, start_command,
};
use crate::adapters::http::routes::workflows::definitions::{
    PublishRequest, publish_draft, save_draft,
};
use crate::adapters::http::routes::workflows::tests::{example, owner_and_company, teammate};
use crate::adapters::persistence::{
    PostgresPersistence,
    test_support::{OwnDatabase, own_database},
};
use crate::application::workflow::RelatedChannelId;
use crate::application::workflow::lifecycle::DraftContent;
use crate::infra::events::{MailboxEvent, MailboxEvents, RunScope};
use crate::use_cases::{agent::AgentUseCases, company::CompanyUseCases, user::UserUseCases};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_stream::StreamExt;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

#[path = "authorization_tests.rs"]
mod authorization_tests;
#[path = "board_view_tests.rs"]
mod board_view_tests;
#[path = "controls_tests.rs"]
mod controls_tests;
#[path = "events_tests.rs"]
mod events_tests;
#[path = "map_tests.rs"]
mod map_tests;
#[path = "pages_tests.rs"]
mod pages_tests;

struct Fixture {
    _db: OwnDatabase,
    persistence: PostgresPersistence,
    engine: Engine,
    workers: Arc<crate::infra::workflow::WorkflowEngine>,
    owner: Uuid,
    company: Uuid,
    admin: Uuid,
    member: Uuid,
    stranger: Uuid,
    /// The stranger's own company.
    other: Uuid,
}

impl Fixture {
    async fn new() -> Option<Self> {
        let db = own_database().await?;
        let persistence = PostgresPersistence::new(db.pool.clone());
        let (owner, company) = owner_and_company(&persistence, "Runs").await;
        let (stranger, other) = owner_and_company(&persistence, "Elsewhere").await;
        let admin = teammate(&persistence, company, "admin").await;
        let member = teammate(&persistence, company, "member").await;
        let workers = Arc::new(crate::infra::workflow::WorkflowEngine::for_tests(
            persistence.clone(),
        ));
        Some(Self {
            _db: db,
            engine: workers.services(),
            workers,
            persistence,
            owner,
            company,
            admin,
            member,
            stranger,
            other,
        })
    }

    fn ui(&self, user: Uuid) -> Ui {
        ui_over(&self.persistence, &self.engine, user)
    }

    fn query(&self) -> Query<CompanyQuery> {
        Query(CompanyQuery {
            company_id: self.company,
        })
    }

    fn actor(&self) -> WorkflowActor {
        WorkflowActor::authenticated(self.owner).unwrap()
    }

    /// `source` saved as a new draft and published; the version's id.
    async fn published(&self, workflow: Uuid, title: &str, source: &Value) -> Uuid {
        let draft = save_draft(
            &self.engine,
            self.company,
            self.actor(),
            workflow,
            None,
            DraftContent {
                title: title.into(),
                description: String::new(),
                source: serde_json::to_string_pretty(source).unwrap(),
            },
        )
        .await
        .unwrap();
        let key = Uuid::new_v4().to_string();
        publish_draft(
            &self.engine,
            self.company,
            self.actor(),
            workflow,
            PublishRequest {
                expected_revision: draft.revision().get(),
                command_key: &key,
                http: &[],
                mcp: &[],
                practice_moves: &[],
            },
        )
        .await
        .unwrap()
        .0
        .as_uuid()
    }

    /// An active binding of `version` in `association`.
    async fn bound(&self, version: Uuid, association: RelatedAssociation) -> Uuid {
        let binding = Uuid::new_v4();
        configure_binding(
            &self.engine,
            self.company,
            self.actor(),
            binding,
            BindingRequest {
                escalation: None,
                expected_state_revision: None,
                association,
                version,
                params: json!({}),
                resources: BTreeMap::new(),
                run_as: None,
                message_trigger: None,
            },
        )
        .await
        .unwrap();
        set_binding_activity(&self.engine, self.company, self.actor(), binding, 1, true)
            .await
            .unwrap();
        binding
    }

    async fn start(&self, binding: Uuid, input: Value) -> Uuid {
        start_command(
            &self.engine,
            self.company,
            self.actor(),
            binding,
            super::super::super::bindings::StartDetails {
                selection: None,
                expected_binding_revision: None,
                association: None,
                input,
                key: Uuid::new_v4().to_string(),
                rerun_of: None,
                history_session: None,
            },
        )
        .await
        .unwrap()
        .0
        .as_uuid()
    }

    async fn state(&self, run: Uuid) -> (String, u64) {
        let (state, revision): (String, i64) =
            sqlx::query_as("SELECT state, revision FROM workflow_runs WHERE id = $1")
                .bind(run)
                .fetch_one(self.persistence.pool())
                .await
                .unwrap();
        (state, revision as u64)
    }

    /// Run the production workers until every run in `runs` is terminal.
    async fn run_until_done(&self, runs: &[Uuid]) {
        let shutdown = CancellationToken::new();
        let handles = self.workers.spawn(&shutdown);
        let settled = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let mut done = true;
                for run in runs {
                    let (state, _) = self.state(*run).await;
                    done &= matches!(state.as_str(), "succeeded" | "failed" | "cancelled");
                }
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        shutdown.cancel();
        for (name, handle) in handles {
            tokio::time::timeout(Duration::from_secs(10), handle)
                .await
                .unwrap_or_else(|_| panic!("{name} did not stop"))
                .unwrap();
        }
        assert!(settled.is_ok(), "the runs never finished");
    }

    async fn pane(&self, user: Uuid, run: Uuid) -> AppResult<String> {
        text(pane(self.ui(user), Path(run), pane_query(self.company, None)).await).await
    }

    /// The body a wake-up reloads.
    async fn body(&self, user: Uuid, run: Uuid) -> String {
        text(
            pane(
                self.ui(user),
                Path(run),
                pane_query(self.company, Some(PanePart::Body)),
            )
            .await,
        )
        .await
        .unwrap()
    }

    /// The list's first page, or with `after` the next page after a list holding `shown` rows.
    async fn list(&self, user: Uuid, after: Option<(Uuid, usize)>) -> String {
        list(
            self.ui(user),
            Query(ListQuery {
                goal_id: None,
                department_id: None,
                company_id: self.company,
                binding_id: None,
                workflow_id: None,
                agent_id: None,
                state: None,
                after: after.map(|(after, _)| after),
                run_id: None,
                shown: after.map(|(_, shown)| shown),
                part: after.map(|_| ListPart::More),
            }),
        )
        .await
        .unwrap()
        .0
    }

    /// The entries a wake-up reads again: `shown` rows, `selected` open in the pane.
    async fn entries(&self, user: Uuid, shown: usize, selected: Uuid) -> String {
        list(
            self.ui(user),
            Query(ListQuery {
                goal_id: None,
                department_id: None,
                company_id: self.company,
                binding_id: None,
                workflow_id: None,
                agent_id: None,
                state: None,
                after: None,
                run_id: Some(selected),
                shown: Some(shown),
                part: Some(ListPart::Entries),
            }),
        )
        .await
        .unwrap()
        .0
    }

    async fn channel(&self, name: &str, slug: &str, restricted: bool) -> Uuid {
        use crate::application::ports::channel::ChannelWrite;
        let channel = crate::adapters::persistence::test_support::create_channel(
            &self.persistence,
            self.company,
            ChannelWrite {
                name: name.into(),
                slug: slug.into(),
                enabled: false,
                ..ChannelWrite::default()
            },
        )
        .await
        .unwrap()
        .id;
        if restricted {
            crate::adapters::persistence::test_support::restrict_channel_to_configured_grants(
                self.persistence.pool(),
                channel,
            )
            .await;
        }
        channel
    }
}

/// How many links in `html` open a run in the pane, and how many of those lack the pane's replace
/// sync.
fn pane_links_without_sync(html: &str) -> (usize, usize) {
    let (mut links, mut unsynced) = (0, 0);
    for (at, _) in html.match_indices(r#"hx-get="/ui/workflow-runs/"#) {
        let tag = &html[at..at + html[at..].find('>').unwrap()];
        if tag.contains(r##"hx-target="#run-pane""##) {
            links += 1;
            if !tag.contains(r##"hx-sync="#run-pane:replace""##) {
                unsynced += 1;
            }
        }
    }
    (links, unsynced)
}

/// A page answer's HTML.
pub(super) async fn text(answer: AppResult<Response>) -> AppResult<String> {
    let bytes = axum::body::to_bytes(answer?.into_body(), 8 << 20)
        .await
        .unwrap();
    Ok(String::from_utf8(bytes.to_vec()).unwrap())
}

pub(super) fn pane_query(company_id: Uuid, part: Option<PanePart>) -> Query<PaneQuery> {
    Query(PaneQuery {
        company_id,
        part,
        epoch: None,
    })
}

/// The runs UI for `user` over `persistence` and its engine.
pub(super) fn ui_over(persistence: &PostgresPersistence, engine: &Engine, user: Uuid) -> Ui {
    let shared = Arc::new(persistence.clone());
    let reads = super::super::test_reads(persistence);
    Ui {
        engine: engine.clone(),
        companies: Arc::new(CompanyUseCases::new(shared.clone())),
        users: Arc::new(UserUseCases::new(
            Arc::new(crate::infra::argon2_password_hasher()),
            shared.clone(),
            ("test-attempt-secret").into(),
        )),
        agents: Arc::new(AgentUseCases::new(
            shared.clone(),
            shared.clone(),
            shared.clone(),
            crate::use_cases::agent::SpamScanning::Unavailable,
        )),
        departments: reads.0,
        attention: reads.1,
        learning: Some(Arc::new(
            crate::application::learning::LearningUseCases::new(shared.clone()),
        )),
        skills: Some(Arc::new(crate::use_cases::skill::SkillUseCases::new(
            shared.clone(),
            shared.clone(),
            shared,
        ))),
        config: crate::adapters::http::routes::ui::stream_tests::test_config(),
        user,
    }
}

fn form(fields: &[(&str, &str)]) -> axum::body::Bytes {
    axum::body::Bytes::from(
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish(),
    )
}

/// The value of the first `name="<field>" value="…"` in a page.
fn field_value(html: &str, field: &str) -> String {
    let marker = format!(r#"name="{field}" value=""#);
    let start = html
        .find(&marker)
        .unwrap_or_else(|| panic!("{field} in {html}"))
        + marker.len();
    html[start..start + html[start..].find('"').unwrap()].to_owned()
}

/// A child that maps its text input, and a parent that calls it.
async fn parent_and_child(f: &Fixture) -> (Uuid, Uuid) {
    let child = Uuid::new_v4();
    let mut source = example("data.map", child);
    source["input_schema"] = json!({"type": "object", "properties": {"text": {"type": "string", "maxLength": 128}}, "required": ["text"]});
    source["output_schema"] = json!(true);
    let child_version = f.published(child, "Child", &source).await;
    let parent = Uuid::new_v4();
    let mut source = example("workflow.call", parent);
    source["steps"]["start"]["child_workflow_id"] = json!(child.to_string());
    source["steps"]["start"]["child_version_id"] = json!(child_version.to_string());
    let parent_version = f.published(parent, "Parent", &source).await;
    (parent_version, child_version)
}

fn step_query(company_id: Uuid) -> Query<StepQuery> {
    Query(StepQuery {
        company_id,
        gmail_after: None,
        calendar_after: None,
    })
}

#[tokio::test]
async fn a_run_with_a_child_shows_its_lineage_steps_and_controls_through_the_parent() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (parent_version, _) = parent_and_child(&f).await;
    let binding = f.bound(parent_version, RelatedAssociation::Company).await;
    let run = f.start(binding, json!({"note": "first"})).await;
    f.run_until_done(&[run]).await;
    let child: Uuid = sqlx::query_scalar(
        "SELECT child_run_id FROM workflow_run_parents WHERE parent_run_id = $1",
    )
    .bind(run)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();

    let parent_pane = f.pane(f.owner, run).await.unwrap();
    assert!(
        parent_pane.starts_with(r#"<section id="run-pane""#),
        "{parent_pane}"
    );
    // Wake-ups reload the body alone; a finished run has no tick, and its finished steps keep
    // their place across those reloads.
    assert!(
        parent_pane.contains(&format!(
            r#"hx-trigger="sse:run-{run}, sse:resync, sse:run-{child}""#
        )),
        "{parent_pane}"
    );
    assert!(parent_pane.contains(&format!(
        "/ui/workflow-runs/{run}?company_id={}&amp;part=body",
        f.company
    )));
    // The reload's sync sits on an empty leaf: nothing inherits it, so no write joins it.
    assert!(parent_pane.contains(
        r##"hx-target="#run-body" hx-swap="outerHTML" hx-sync="#run-body:replace" hx-include="#run-epoch"></span>"##
    ));
    assert!(!parent_pane.contains("this:replace"), "{parent_pane}");
    assert!(parent_pane.contains("data-run-execution="));
    assert!(!parent_pane.contains(r#"hx-preserve="true""#));
    let reloaded = f.body(f.owner, run).await;
    assert!(
        reloaded.starts_with(r#"<div id="run-body""#) && !reloaded.contains(r#"id="run-pane""#),
        "{reloaded}"
    );
    assert!(parent_pane.contains("succeeded") && parent_pane.contains("Child runs"));
    assert!(parent_pane.contains(&pages::short_id(child)));
    assert!(parent_pane.contains("Rerun") && !parent_pane.contains("Cancel run"));
    assert!(parent_pane.contains("Timeline") && parent_pane.contains("Run created"));
    assert!(
        parent_pane.contains("<svg"),
        "the graph from the run's bundle"
    );

    // Every link that opens a run in the pane joins the pane's replace group (the parent pane
    // links its child; the child pane links its parent).
    let (links, unsynced) = pane_links_without_sync(&parent_pane);
    assert!(links >= 1 && unsynced == 0, "{parent_pane}");
    assert!(parent_pane.contains(&format!(
        r#"<input type="hidden" id="run-selected" name="run_id" value="{run}">"#
    )));
    // Opening a run tells the list to move its highlight; a wake-up's body read does not.
    let opened = pane(f.ui(f.owner), Path(run), pane_query(f.company, None))
        .await
        .unwrap();
    assert_eq!(
        opened.headers().get("HX-Trigger-After-Settle").unwrap(),
        "run-selected"
    );
    let woken = pane(
        f.ui(f.owner),
        Path(run),
        pane_query(f.company, Some(PanePart::Body)),
    )
    .await
    .unwrap();
    assert!(woken.headers().get("HX-Trigger-After-Settle").is_none());

    let child_pane = f.pane(f.owner, child).await.unwrap();
    assert_eq!(pane_links_without_sync(&child_pane).1, 0, "{child_pane}");
    assert!(child_pane.contains("Child of run"), "{child_pane}");
    assert!(child_pane.contains("controlled through its parent"));
    assert!(!child_pane.contains("/cancel?") && !child_pane.contains("/rerun?"));

    // The parent's step opens to what it froze, its output and the child it started.
    let execution: Uuid = sqlx::query_scalar(
        "SELECT parent_execution_id FROM workflow_run_parents WHERE child_run_id = $1",
    )
    .bind(child)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    let body = step(f.ui(f.owner), Path((run, execution)), step_query(f.company))
        .await
        .unwrap()
        .0;
    assert!(
        body.contains("Inputs (frozen when the step started)"),
        "{body}"
    );
    assert!(body.contains("Output") && body.contains("Child runs"));
    assert!(body.contains(&pages::short_id(child)));
    assert_eq!(pane_links_without_sync(&body), (1, 0), "{body}");
    // A child's own control is refused with the parent named.
    let refused = cancel(
        f.ui(f.owner),
        Path(child),
        f.query(),
        form(&[("expected_revision", "1"), ("command_key", "child-cancel")]),
    )
    .await
    .unwrap()
    .0;
    assert!(
        refused.contains("controlled through its parent run"),
        "{refused}"
    );
}

#[tokio::test]
async fn the_list_pages_over_runs_an_admin_cannot_see_and_labels_reruns_and_children() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Map", &example("data.map", workflow))
        .await;
    let board = f.channel("Board", "board", true).await;
    let shown = f.bound(version, RelatedAssociation::Company).await;
    let hidden = f
        .bound(
            version,
            RelatedAssociation::Channel(RelatedChannelId::new(board)),
        )
        .await;
    // 51 queued runs (no workers), the oldest few on the hidden channel.
    let mut runs = Vec::new();
    for index in 0..51 {
        let binding = if index < 3 { hidden } else { shown };
        runs.push(f.start(binding, json!({})).await);
    }
    let owner_first = f.list(f.owner, None).await;
    assert!(owner_first.contains(r#"id="run-list""#), "{owner_first}");
    // Wake-ups and opening another run read the entries again in place, as far as the list had
    // read, with the open run highlighted; the reload's sync sits on an empty leaf.
    assert!(owner_first.contains(r#"hx-trigger="sse:runs, sse:resync, run-selected from:body""#));
    assert!(owner_first.contains(
        r##"hx-target="#run-list-entries" hx-swap="innerHTML" hx-sync="#run-list:replace"
                hx-include="#run-list-shown, #run-selected, #run-list-filters"></span>"##
    ));
    assert!(owner_first.contains(r#"id="run-list-shown" name="shown" value="50""#));
    assert!(!owner_first.contains("this:replace"));
    assert!(owner_first.contains("Load more"));
    // The admin's first page holds the newest 50; its second page holds the oldest, hidden one.
    let admin_first = f.list(f.admin, None).await;
    assert!(admin_first.contains("Load more"), "{admin_first}");
    assert!(admin_first.contains("2 runs of these are on desks you cannot see"));
    // "Load more" names only its cursor; the filter form supplies the rest.
    assert!(
        admin_first.contains(
            r##"hx-include="#run-list-shown, #run-selected, #run-list-filters">Load more"##
        )
    );
    let next = field_after(&admin_first, "list?after=");
    let admin_second = f.list(f.admin, Some((next, 50))).await;
    assert!(!admin_second.contains(r#"id="run-list""#), "entries only");
    assert!(admin_second.contains("1 run of these is on desks you cannot see"));
    assert!(!admin_second.contains("Load more"));
    // "Load more" tells the list how far it has read now (50 sent back + 1).
    assert!(
        admin_second.contains(r#"id="run-list-shown" name="shown" value="51" hx-swap-oob="true""#),
        "{admin_second}"
    );
    // A wake-up after "Load more" reads all 51 again, the open run still highlighted.
    let again = f.entries(f.admin, 51, runs[10]).await;
    assert!(again.contains(r#"id="run-list-shown" name="shown" value="51" hx-swap-oob="true""#));
    // A list first drawn with fewer rows grows on wake-up; Load more must send back the new
    // count, otherwise it appends correctly but the next wake-up collapses it to page one.
    let grown = f.entries(f.admin, 5, runs[10]).await;
    assert!(grown.contains(r#"id="run-list-shown" name="shown" value="50" hx-swap-oob="true""#));
    assert!(!again.contains("Load more") && !again.contains(r#"id="run-list""#));
    assert!(again.contains("3 runs of these are on desks you cannot see"));
    assert_eq!(again.matches("menu-active").count(), 1);
    let active = again.find("menu-active").unwrap();
    let anchor = again[..active].rfind("<a ").unwrap();
    assert!(again[anchor..active].contains(&runs[10].to_string()));
    // An admin reaches no run on a channel they cannot see, read or write.
    assert!(matches!(
        f.pane(f.admin, runs[0]).await,
        Err(AppError::NotFound(_))
    ));
    let (_, hidden_revision) = f.state(runs[0]).await;
    assert!(matches!(
        cancel(
            f.ui(f.admin),
            Path(runs[0]),
            f.query(),
            form(&[
                ("expected_revision", &hidden_revision.to_string()),
                ("command_key", "admin-cancel"),
            ]),
        )
        .await,
        Err(WorkflowError::App(AppError::NotFound(_)))
    ));
    assert!(matches!(
        rerun(
            f.ui(f.admin),
            Path(runs[0]),
            f.query(),
            form(&[("command_key", "admin-rerun")]),
        )
        .await,
        Err(WorkflowError::App(AppError::NotFound(_)))
    ));
    assert!(matches!(
        step(
            f.ui(f.admin),
            Path((runs[0], Uuid::new_v4())),
            step_query(f.company)
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    assert_eq!(
        f.state(runs[0]).await,
        ("queued".to_owned(), hidden_revision)
    );
    // A rerun is labelled in the list and on its page.
    let cancelled = runs[50];
    let (_, revision) = f.state(cancelled).await;
    let answered = cancel(
        f.ui(f.owner),
        Path(cancelled),
        f.query(),
        form(&[
            ("expected_revision", &revision.to_string()),
            ("command_key", "cancel-last"),
        ]),
    )
    .await
    .unwrap()
    .0;
    assert!(answered.contains("Cancelled (revision"), "{answered}");
    let rerun = rerun(
        f.ui(f.owner),
        Path(cancelled),
        f.query(),
        form(&[("command_key", "rerun-last")]),
    )
    .await
    .unwrap();
    let pushed = rerun
        .headers()
        .get("HX-Push-Url")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let page = String::from_utf8(
        axum::body::to_bytes(rerun.into_body(), 8 << 20)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(page.contains("as a rerun of"), "{page}");
    assert!(page.contains("A rerun of"));
    let new_run: Uuid = pushed.rsplit("run_id=").next().unwrap().parse().unwrap();
    let rerun_of: Option<Uuid> =
        sqlx::query_scalar("SELECT rerun_of_run_id FROM workflow_runs WHERE id = $1")
            .bind(new_run)
            .fetch_one(f.persistence.pool())
            .await
            .unwrap();
    assert_eq!(rerun_of, Some(cancelled));
    let first = f.list(f.owner, None).await;
    assert!(first.contains(&format!("rerun of {}", pages::short_id(cancelled))));
}

/// The cursor after `marker` in a page (up to the next `&` or `"`).
fn field_after(html: &str, marker: &str) -> Uuid {
    let start = html.find(marker).unwrap() + marker.len();
    let end = start + html[start..].find(['&', '"']).unwrap();
    html[start..end].parse().unwrap()
}

#[tokio::test]
async fn other_tenants_and_plain_members_reach_no_run_and_hostile_content_is_escaped() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let hostile = format!("<{}>alert(1)</script>", "script");
    let escaped = "&lt;script&gt;alert(1)&lt;/script&gt;";
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, &hostile, &example("data.map", workflow))
        .await;
    let binding = f.bound(version, RelatedAssociation::Company).await;
    let run = f.start(binding, json!({"note": hostile})).await;
    f.run_until_done(&[run]).await;
    let shown = f.pane(f.owner, run).await.unwrap();
    assert!(
        !shown.contains(&hostile) && shown.contains(escaped),
        "{shown}"
    );
    let execution: Uuid =
        sqlx::query_scalar("SELECT id FROM workflow_executions WHERE run_id = $1")
            .bind(run)
            .fetch_one(f.persistence.pool())
            .await
            .unwrap();
    let body = step(f.ui(f.owner), Path((run, execution)), step_query(f.company))
        .await
        .unwrap()
        .0;
    assert!(!body.contains(&hostile), "{body}");

    for (user, company) in [(f.member, f.company), (f.stranger, f.other)] {
        let query = || {
            Query(CompanyQuery {
                company_id: company,
            })
        };
        for part in [None, Some(PanePart::Body)] {
            assert!(matches!(
                pane(f.ui(user), Path(run), pane_query(company, part)).await,
                Err(AppError::NotFound(_))
            ));
        }
        assert!(matches!(
            step(f.ui(user), Path((run, execution)), step_query(company)).await,
            Err(AppError::NotFound(_))
        ));
        let cancelled = cancel(
            f.ui(user),
            Path(run),
            query(),
            form(&[("expected_revision", "1"), ("command_key", "x-cancel")]),
        )
        .await;
        assert!(matches!(
            cancelled,
            Err(WorkflowError::App(AppError::NotFound(_)))
        ));
        let rerun = rerun(
            f.ui(user),
            Path(run),
            query(),
            form(&[("command_key", "x-rerun")]),
        )
        .await;
        assert!(matches!(
            rerun,
            Err(WorkflowError::App(AppError::NotFound(_)))
        ));
        let retried = retry(
            f.ui(user),
            Path(run),
            query(),
            form(&[("expected_revision", "1"), ("command_key", "x-retry")]),
        )
        .await;
        assert!(
            matches!(retried, Err(WorkflowError::App(AppError::NotFound(_)))),
            "{retried:?}"
        );
        // The list and the event stream answer only a company the caller manages.
        let listed = list(
            f.ui(user),
            Query(ListQuery {
                goal_id: None,
                department_id: None,
                company_id: company,
                binding_id: None,
                workflow_id: None,
                agent_id: None,
                state: None,
                after: None,
                run_id: Some(run),
                shown: None,
                part: None,
            }),
        )
        .await;
        match listed {
            Ok(html) => assert!(!html.0.contains(&run.to_string()), "{}", html.0),
            Err(error) => assert!(matches!(error, AppError::NotFound(_)), "{error:?}"),
        }
        for target in [company, f.company] {
            let opened =
                events::authorized_stream(MailboxEvents::new().subscribe(), f.ui(user), target)
                    .await;
            assert_eq!(
                opened.is_ok(),
                user == f.stranger && target == f.other,
                "{user} on {target}"
            );
        }
    }
    let reruns: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workflow_runs WHERE rerun_of_run_id = $1")
            .bind(run)
            .fetch_one(f.persistence.pool())
            .await
            .unwrap();
    assert_eq!(reruns, 0, "nobody without access started a rerun");
}

#[tokio::test]
async fn every_runs_write_refuses_a_cross_origin_cookie_post() {
    let mut app = Router::new();
    for pattern in WRITE_ROUTES {
        app = app.route(pattern, post(|| async { StatusCode::NO_CONTENT }));
    }
    let app = app.layer(axum::middleware::from_fn_with_state(
        crate::adapters::http::routes::ui::stream_tests::test_config(),
        crate::adapters::http::security::browser_security,
    ));
    for pattern in WRITE_ROUTES {
        let path = pattern.replace("{run_id}", &Uuid::new_v4().to_string());
        assert!(!path.contains('{'), "{path}");
        let request = |origin: &str| {
            Request::post(path.as_str())
                .header(header::HOST, "localhost")
                .header(header::COOKIE, "session=signed")
                .header(header::ORIGIN, origin)
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let foreign = app
            .clone()
            .oneshot(request("https://foreign.example"))
            .await
            .unwrap();
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN, "{path}");
        let same = app
            .clone()
            .oneshot(request("http://localhost"))
            .await
            .unwrap();
        assert_eq!(same.status(), StatusCode::NO_CONTENT, "{path}");
    }
}

/// 01-departments 04B.4: the department filter resolves company-scoped — another company's
/// department is not found — and the waiting view renders for the company's own.
#[tokio::test]
async fn department_views_runs_department_scope_is_company_scoped() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let departments =
        crate::adapters::persistence::test_support::department_use_cases(&f.persistence);
    let write = |slug: &str| crate::application::ports::department::DepartmentWrite {
        name: slug.into(),
        slug: slug.into(),
        ..Default::default()
    };
    let mine = departments
        .create_department(f.owner, f.company, write("mine"), None)
        .await
        .unwrap();
    let theirs = departments
        .create_department(f.stranger, f.other, write("theirs"), None)
        .await
        .unwrap();
    let ui = f.ui(f.owner);
    let scope = ui
        .scope(
            f.company,
            ScopeIds {
                department: Some(mine.id.as_uuid()),
                ..ScopeIds::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(scope.department, Some(mine.id));
    assert!(matches!(
        ui.scope(
            f.company,
            ScopeIds {
                department: Some(theirs.id.as_uuid()),
                ..ScopeIds::default()
            },
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let options = ui.scope_options(f.company).await.unwrap();
    let root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.company)
            .fetch_one(f.persistence.pool())
            .await
            .unwrap();
    let mut actual: Vec<_> = options.departments.iter().map(|option| option.id).collect();
    let mut expected = vec![root, mine.id.as_uuid()];
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
    let html = waiting_workspace(
        f.ui(f.owner),
        WorkspaceQuery {
            goal_id: None,
            company_id: Some(f.company),
            run_id: None,
            binding_id: None,
            workflow_id: None,
            agent_id: None,
            department_id: Some(mine.id.as_uuid()),
            state: None,
            view: Some("waiting".into()),
            window: None,
            part: None,
            reload: None,
        },
    )
    .await
    .unwrap()
    .0;
    assert!(html.contains(">Waiting on a person</a>"), "{html}");
    assert!(html.contains(&format!(r#"<option value="{}" selected>"#, mine.id)));
}
