//! The bindings tab and the channel card: a keyed create that a double submit cannot repeat,
//! schema-driven params, refusals that keep every choice, a version change that re-renders the
//! form, configure and activation at the revision seen, channels an admin cannot see, other
//! tenants and plain members, and hostile names.
use super::*;
use crate::application::workflow::reads::BindingUse;

#[path = "root_escalation_tests.rs"]
mod root_escalation_tests;

/// A source whose parameters the form shows as fields.
fn with_params(workflow: Uuid, extra: serde_json::Value) -> String {
    let mut source = example("data.map", workflow);
    let mut properties = json!({
        "reviewer": {"type": "string", "maxLength": 64, "description": "Who reviews"},
        "tone": {"enum": ["warm", "brief"]},
        "limit": {"type": "integer"}
    });
    for (name, schema) in extra.as_object().unwrap() {
        properties[name] = schema.clone();
    }
    source["parameter_schema"] = json!({
        "type": "object",
        "properties": properties,
        "required": ["reviewer"],
        "additionalProperties": false
    });
    serde_json::to_string_pretty(&source).unwrap()
}

impl Fixture {
    async fn save_binding(&self, user: Uuid, workflow: Uuid, fields: &[(&str, &str)]) -> String {
        save_binding(self.ui(user), Path(workflow), self.query(), form(fields))
            .await
            .unwrap()
            .0
    }

    async fn activity(
        &self,
        user: Uuid,
        workflow: Uuid,
        binding: Uuid,
        revision: u64,
        active: bool,
    ) -> WorkflowResult<String> {
        let form = axum::Form(ActivityForm {
            expected_state_revision: revision,
        });
        let path = Path((workflow, binding));
        if active {
            activate_binding(self.ui(user), path, self.query(), form).await
        } else {
            deactivate_binding(self.ui(user), path, self.query(), form).await
        }
        .map(|html| html.0)
    }

    async fn usage(&self, workflow: Uuid) -> Vec<BindingUse> {
        self.engine
            .authoring_reads()
            .workflow_usage(CompanyId::new(self.company), WorkflowId::new(workflow))
            .await
            .unwrap()
            .bindings
    }
}

#[tokio::test]
async fn a_binding_is_created_once_paused_then_activated_at_the_revision_seen() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Support", &with_params(workflow, json!({})))
        .await
        .to_string();
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    assert!(
        pane.contains("Not bound: nothing runs this workflow"),
        "{pane}"
    );
    assert!(pane.contains(r#"name="param:reviewer""#) && pane.contains(r#"maxlength="64""#));
    assert!(pane.contains("reviewer (required)") && pane.contains("Who reviews"));
    assert!(pane.contains(r#"<option value="warm">warm</option>"#));
    // The owner names the run-as; the fields carry the form's key.
    assert!(pane.contains(r#"name="run_as""#));
    let key = field_value(&pane, "form_key");
    let fields = [
        ("form_key", key.as_str()),
        ("version_id", version.as_str()),
        ("association", "company"),
        ("param:reviewer", "rev-1"),
        ("param:tone", "warm"),
        ("param:limit", ""),
        ("message_trigger", ""),
    ];
    let saved = f.save_binding(f.owner, workflow, &fields).await;
    assert!(saved.contains("Saved binding"), "{saved}");
    assert!(saved.contains("paused until you activate it"));
    assert!(saved.contains("paused: admits nothing") && !saved.contains("Not bound"));
    let usage = f.usage(workflow).await;
    assert_eq!(usage.len(), 1);
    assert_eq!(
        usage[0].binding.params,
        json!({"reviewer": "rev-1", "tone": "warm"})
    );
    assert_eq!(usage[0].binding.run_as, f.owner);
    // A double submit of the same form creates nothing more.
    let again = f.save_binding(f.owner, workflow, &fields).await;
    assert!(again.contains("was already created"), "{again}");
    assert_eq!(f.usage(workflow).await.len(), 1);

    let binding = usage[0].binding.binding.as_uuid();
    let revision = usage[0].binding.state_revision;
    let active = f
        .activity(f.owner, workflow, binding, revision, true)
        .await
        .unwrap();
    assert!(active.contains("Activated binding"), "{active}");
    assert!(active.contains(">Deactivate</button>"));
    // The page's revision is stale now: nothing changes, and the row says why.
    let stale = f
        .activity(f.owner, workflow, binding, revision, false)
        .await
        .unwrap();
    assert!(
        stale.contains("This binding changed since the page was shown"),
        "{stale}"
    );
    assert!(f.usage(workflow).await[0].binding.active);
    let paused = f
        .activity(f.owner, workflow, binding, revision + 1, false)
        .await
        .unwrap();
    assert!(paused.contains("Deactivated binding"), "{paused}");
}

#[tokio::test]
async fn a_refused_binding_keeps_every_choice_and_says_why() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Support", &with_params(workflow, json!({})))
        .await
        .to_string();
    let base = |limit: &'static str, reviewer: &'static str, trigger: &'static str| {
        let version = version.clone();
        move |key: &str| {
            vec![
                ("form_key".to_owned(), key.to_owned()),
                ("version_id".to_owned(), version.clone()),
                ("association".to_owned(), "company".to_owned()),
                ("param:reviewer".to_owned(), reviewer.to_owned()),
                ("param:tone".to_owned(), "brief".to_owned()),
                ("param:limit".to_owned(), limit.to_owned()),
                ("message_trigger".to_owned(), trigger.to_owned()),
            ]
        }
    };
    let submit = async |fields: Vec<(String, String)>| {
        let pairs: Vec<(&str, &str)> = fields
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        f.save_binding(f.owner, workflow, &pairs).await
    };
    // A field that does not parse as its type: nothing is sent to the command.
    let html = submit(base("7.5", "rev-1", "")("k1")).await;
    assert!(
        html.contains("Parameter limit must be a whole number."),
        "{html}"
    );
    assert!(html.contains(r#"value="rev-1""#) && html.contains(r#"value="7.5""#));
    assert!(html.contains(r#"<option value="brief" selected>"#));
    // The command's own refusals: a missing required parameter, a trigger on the company.
    let html = submit(base("3", "", "")("k2")).await;
    assert!(html.contains("Not saved:"), "{html}");
    assert!(html.contains(r#"value="3""#));
    let html = submit(base("3", "rev-1", "direct")("k3")).await;
    assert!(html.contains("Not saved:"), "{html}");
    assert!(html.contains(r#"<option value="direct" selected>"#));
    assert!(f.usage(workflow).await.is_empty());
}

#[tokio::test]
async fn a_version_change_renders_that_versions_fields_and_keeps_matching_values() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    f.published(workflow, "Support", &with_params(workflow, json!({})))
        .await;
    let newer = f
        .published(
            workflow,
            "Support",
            &with_params(workflow, json!({"loud": {"type": "boolean"}})),
        )
        .await;
    let query = format!(
        "company_id={}&version_id={newer}&association=company&param%3Areviewer=kept&param%3Atone=warm",
        f.company
    );
    let html = binding_form(
        f.ui(f.owner),
        Path(workflow),
        Query(BindingFormQuery {
            company_id: f.company,
            binding_id: None,
        }),
        format!("/ui/workflows/{workflow}/bindings/form?{query}")
            .parse()
            .unwrap(),
    )
    .await
    .unwrap()
    .0;
    assert!(html.starts_with(r#"<section id="binding-form""#), "{html}");
    assert!(html.contains(&format!(r#"<option value="{newer}" selected>"#)));
    assert!(html.contains(r#"name="param:loud""#) && html.contains(r#"value="kept""#));
    assert!(html.contains(r#"<option value="warm" selected>"#));
}

#[tokio::test]
async fn configure_saves_at_the_revision_seen_and_a_stale_one_keeps_the_choices() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Support", &with_params(workflow, json!({})))
        .await
        .to_string();
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    let key = field_value(&pane, "form_key");
    f.save_binding(
        f.owner,
        workflow,
        &[
            ("form_key", &key),
            ("version_id", &version),
            ("association", "company"),
            ("param:reviewer", "rev-1"),
        ],
    )
    .await;
    let binding = f.usage(workflow).await[0].binding.binding.as_uuid();
    let opened = binding_form(
        f.ui(f.owner),
        Path(workflow),
        Query(BindingFormQuery {
            company_id: f.company,
            binding_id: Some(binding),
        }),
        "/".parse().unwrap(),
    )
    .await
    .unwrap()
    .0;
    assert!(opened.contains("Configure binding"), "{opened}");
    assert!(opened.contains("Fixed once created"));
    assert_eq!(field_value(&opened, "expected_state_revision"), "1");
    assert!(opened.contains(r#"value="rev-1""#));
    let id = binding.to_string();
    let f = &f;
    let edit = |reviewer: &'static str, revision: &'static str| {
        let (id, version) = (id.clone(), version.clone());
        async move {
            f.save_binding(
                f.owner,
                workflow,
                &[
                    ("binding_id", &id),
                    ("expected_state_revision", revision),
                    ("version_id", &version),
                    ("param:reviewer", reviewer),
                ],
            )
            .await
        }
    };
    let saved = edit("rev-2", "1").await;
    assert!(saved.contains("Saved binding"), "{saved}");
    assert_eq!(
        f.usage(workflow).await[0].binding.params["reviewer"],
        "rev-2"
    );
    let stale = edit("rev-3", "1").await;
    assert!(stale.contains("Someone changed this binding"), "{stale}");
    assert!(stale.contains(r#"value="rev-3""#));
    assert_eq!(
        f.usage(workflow).await[0].binding.params["reviewer"],
        "rev-2"
    );
}

#[tokio::test]
async fn binding_configuration_does_not_grant_conversation_view_in_the_tab_form_or_card() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Support", &with_params(workflow, json!({})))
        .await
        .to_string();
    let board = f.channel("Board", "board", true).await;
    let open = f.channel("Open desk", "open-desk", false).await;
    let bind = async |user: Uuid, channel: Uuid, trigger: &str| {
        let pane = f.pane(user, workflow, "bindings").await.unwrap();
        let key = field_value(&pane, "form_key");
        f.save_binding(
            user,
            workflow,
            &[
                ("form_key", &key),
                ("version_id", &version),
                ("association", &format!("channel:{channel}")),
                ("param:reviewer", "rev-1"),
                ("message_trigger", trigger),
            ],
        )
        .await
    };
    let saved = bind(f.owner, board, "").await;
    assert!(
        saved.contains("Saved binding") && saved.contains("Desk Board"),
        "{saved}"
    );
    // The admin manages the workflow but is not on the board's allowlist.
    let admin = f.pane(f.admin, workflow, "bindings").await.unwrap();
    assert!(!admin.contains("Board"), "{admin}");
    assert!(admin.contains("1 more of the listed binding is on desks you cannot see"));
    assert!(admin.contains(&format!(
        r#"<option value="channel:{open}">Desk Open desk</option>"#
    )));
    // Plan 11 04D: saving a desk binding whose run-as (defaulting to the admin) cannot see the
    // desk is refused with `binding.run_as_cannot_see_desk`, and still grants no conversation view.
    let configured = bind(f.admin, board, "").await;
    assert!(
        configured.contains("binding.run_as_cannot_see_desk"),
        "{configured}"
    );
    let card = async |user: Uuid, channel: Uuid| {
        channel_bindings(f.ui(user), Path(channel), f.query())
            .await
            .map(|html| html.0)
    };
    assert!(matches!(
        card(f.admin, board).await,
        Err(AppError::NotFound(_))
    ));
    let quiet = card(f.admin, open).await.unwrap();
    assert!(
        quiet.contains("No responding workflow is selected"),
        "{quiet}"
    );
    assert!(quiet.contains("No workflow is bound to this desk."));
    // An active binding with a message trigger answers the channel.
    let saved = bind(f.owner, open, "direct").await;
    assert!(saved.contains("Saved binding"), "{saved}");
    let on_open = f
        .usage(workflow)
        .await
        .into_iter()
        .find(|binding| binding.channel_name.as_deref() == Some("Open desk"))
        .unwrap();
    let active = f
        .activity(
            f.owner,
            workflow,
            on_open.binding.binding.as_uuid(),
            on_open.binding.state_revision,
            true,
        )
        .await
        .unwrap();
    assert!(active.contains("Activated binding"), "{active}");
    let answering = card(f.admin, open).await.unwrap();
    assert!(
        answering.contains("No responding workflow is selected"),
        "{answering}"
    );
    assert!(answering.contains("message trigger direct") && answering.contains("Support"));
}

#[tokio::test]
async fn other_tenants_and_plain_members_reach_no_binding() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Support", &with_params(workflow, json!({})))
        .await
        .to_string();
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    let key = field_value(&pane, "form_key");
    f.save_binding(
        f.owner,
        workflow,
        &[
            ("form_key", &key),
            ("version_id", &version),
            ("association", "company"),
            ("param:reviewer", "rev-1"),
        ],
    )
    .await;
    let binding = f.usage(workflow).await[0].binding.binding.as_uuid();
    let not_found =
        |error: &WorkflowError| matches!(error, WorkflowError::App(AppError::NotFound(_)));
    // A member manages nothing; a stranger names its own company with this workflow's ids.
    for (user, company) in [(f.member, f.company), (f.stranger, f.other)] {
        let query = || {
            Query(CompanyQuery {
                company_id: company,
            })
        };
        let saved = save_binding(
            f.ui(user),
            Path(workflow),
            query(),
            form(&[
                ("binding_id", &binding.to_string()),
                ("expected_state_revision", "1"),
                ("version_id", &version),
            ]),
        )
        .await;
        assert!(not_found(&saved.unwrap_err()));
        let activated = activate_binding(
            f.ui(user),
            Path((workflow, binding)),
            query(),
            axum::Form(ActivityForm {
                expected_state_revision: 1,
            }),
        )
        .await;
        assert!(not_found(&activated.unwrap_err()));
        let opened = binding_form(
            f.ui(user),
            Path(workflow),
            Query(BindingFormQuery {
                company_id: company,
                binding_id: Some(binding),
            }),
            "/".parse().unwrap(),
        )
        .await;
        assert!(matches!(opened, Err(AppError::NotFound(_))));
    }
    assert!(!f.usage(workflow).await[0].binding.active);
}

#[tokio::test]
async fn hostile_names_are_escaped_in_the_tab_the_form_and_the_card() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let hostile = format!("<{}>alert(1)</script>", "script");
    let escaped = "&lt;script&gt;alert(1)&lt;/script&gt;";
    let workflow = Uuid::new_v4();
    let mut source = example("data.map", workflow);
    source["parameter_schema"] = json!({
        "type": "object",
        "properties": {"note": {"type": "string", "description": hostile}}
    });
    let version = f
        .published(
            workflow,
            &hostile,
            &serde_json::to_string_pretty(&source).unwrap(),
        )
        .await
        .to_string();
    let channel = f.channel(&hostile, "hostile", false).await;
    sqlx::query("UPDATE users SET username = $2 WHERE id = $1")
        .bind(f.admin)
        .bind(&hostile)
        .execute(f.persistence.pool())
        .await
        .unwrap();
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    let key = field_value(&pane, "form_key");
    let saved = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("form_key", &key),
                ("version_id", &version),
                ("association", &format!("channel:{channel}")),
                ("param:note", &hostile),
            ],
        )
        .await;
    let card = channel_bindings(f.ui(f.owner), Path(channel), f.query())
        .await
        .unwrap()
        .0;
    for html in [&pane, &saved, &card] {
        assert!(!html.contains(&hostile), "{html}");
        assert!(html.contains(escaped), "{html}");
    }
}

#[test]
fn an_archived_workflows_binding_can_still_be_paused_but_not_activated_or_configured() {
    use crate::application::workflow::reads::BindingSummary;
    use crate::domain::workflow::{VersionId, WorkflowBindingId};
    let (company, workflow) = (Uuid::new_v4(), Uuid::new_v4());
    let binding = |active: bool| BindingUse {
        binding: BindingSummary {
            escalation: None,
            binding: WorkflowBindingId::new(Uuid::new_v4()),
            state_revision: 4,
            configuration_revision: 1,
            active,
            association: crate::application::workflow::RelatedAssociation::Company,
            workflow: WorkflowId::new(workflow),
            version: VersionId::new(Uuid::new_v4()),
            params: json!({}),
            run_as: Uuid::new_v4(),
            message_trigger: None,
        },
        workflow_title: "Support".into(),
        channel_name: None,
        resources: BTreeMap::new(),
        schedules: Vec::new(),
        schedules_truncated: false,
    };
    let render = |bindings: &[BindingUse]| {
        pages::workflow_bindings_body(&pages::BindingsView {
            company_id: company,
            workflow,
            archived: true,
            versions: &[],
            bindings,
            google_starts: &std::collections::BTreeMap::new(),
            truncated: false,
            hidden: 0,
            people: &[],
            banner: None,
            form_html: "",
        })
    };
    let active = render(&[binding(true)]);
    assert!(
        active.contains("/deactivate?") && active.contains(r#""expected_state_revision": "4""#)
    );
    assert!(
        !active.contains("/activate?") && !active.contains("Configure"),
        "{active}"
    );
    let paused = render(&[binding(false)]);
    assert!(!paused.contains("<button"), "{paused}");
}

#[tokio::test]
async fn workflow_authoring_optional_http_form_saves_only_the_required_connection() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let mut source = example("http.request", workflow);
    source["resources"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slot":"crm","kind":"http","optional":true}));
    let version = f
        .published(workflow, "Optional HTTP", &source.to_string())
        .await
        .to_string();
    let root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.company)
            .fetch_one(f.persistence.pool())
            .await
            .unwrap();
    let billing = f.persistence.test_unit(f.company, "billing").await;
    let required = Uuid::new_v4();
    let outside = Uuid::new_v4();
    for (id, unit) in [(required, root), (outside, billing)] {
        sqlx::query(
            "INSERT INTO workflow_http_connections
             (company_id,id,slug,origin,enabled,bearer,unit_id) VALUES ($1,$2,$3,$4,true,false,$5)",
        )
        .bind(f.company)
        .bind(id)
        .bind(format!("h{}", id.simple()))
        .bind("https://crm.example.test")
        .bind(unit)
        .execute(f.persistence.pool())
        .await
        .unwrap();
    }
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    assert!(pane.contains("Slot service (http, required)"));
    assert!(pane.contains("Slot crm (http, optional)"));
    let key = field_value(&pane, "form_key");
    let required_id = required.to_string();
    let outside_id = outside.to_string();
    for (service, field, selected, refusal) in [
        ("", "resource:crm", "", "must select resource slot service"),
        (
            required_id.as_str(),
            "resource:extra",
            required_id.as_str(),
            "does not declare resource slot extra",
        ),
        (
            required_id.as_str(),
            "resource:crm",
            outside_id.as_str(),
            "outside the reach",
        ),
    ] {
        let response = f
            .save_binding(
                f.owner,
                workflow,
                &[
                    ("form_key", &key),
                    ("version_id", &version),
                    ("association", "company"),
                    ("resource:service", service),
                    (field, selected),
                ],
            )
            .await;
        assert!(response.contains(refusal), "{response}");
        assert!(f.usage(workflow).await.is_empty());
    }
    let response = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("form_key", &key),
                ("version_id", &version),
                ("association", "company"),
                ("resource:service", &required_id),
                ("resource:crm", ""),
            ],
        )
        .await;
    assert!(response.contains("Saved binding"), "{response}");
    let binding = f.usage(workflow).await.remove(0);
    assert_eq!(
        binding.resources,
        std::collections::BTreeMap::from([(String::from("service"), required)])
    );
    let activated = f
        .activity(
            f.owner,
            workflow,
            binding.binding.binding.as_uuid(),
            binding.binding.state_revision,
            true,
        )
        .await
        .unwrap();
    assert!(activated.contains("Activated binding"), "{activated}");
    assert!(f.usage(workflow).await[0].binding.active);
}

/// The binding command answers `Conflict` for a resource slot that is not ready too; that is
/// said as the refusal it is, with every choice kept, not as a duplicate or a concurrent edit
/// (F019).
#[tokio::test]
async fn a_resource_that_is_not_ready_is_refused_as_such_on_create_configure_and_activate() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(
            workflow,
            "Http",
            &serde_json::to_string_pretty(&example("http.request", workflow)).unwrap(),
        )
        .await
        .to_string();
    // Two bearer connections; only one has its secret.
    let (unready, ready) = (Uuid::new_v4(), Uuid::new_v4());
    for id in [unready, ready] {
        sqlx::query(
            "INSERT INTO workflow_http_connections (company_id, id, slug, origin, enabled, bearer, unit_id) \
             VALUES ($1, $2, $3, $4, true, true, (SELECT id FROM departments WHERE company_id=$1 AND is_root))",
        )
        .bind(f.company)
        .bind(id)
        .bind(format!("h{}", id.simple()))
        .bind(format!("https://h{}.example.test", id.simple()))
        .execute(f.persistence.pool())
        .await
        .unwrap();
    }
    let credential = |connection: Uuid| {
        sqlx::query(
            "INSERT INTO workflow_http_credentials (company_id, connection_id, envelope) \
             VALUES ($1, $2, 'enc:v2:fixture')",
        )
        .bind(f.company)
        .bind(connection)
        .execute(f.persistence.pool())
    };
    credential(ready).await.unwrap();
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    let key = field_value(&pane, "form_key");
    let (unready_id, ready_id) = (unready.to_string(), ready.to_string());
    let html = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("form_key", &key),
                ("version_id", &version),
                ("association", "company"),
                ("resource:service", &unready_id),
            ],
        )
        .await;
    assert!(
        html.contains("Not saved:") && html.contains("not ready"),
        "{html}"
    );
    assert!(!html.contains("already created"), "{html}");
    assert!(html.contains(&format!(r#"<option value="{unready}" selected>"#)));
    assert!(f.usage(workflow).await.is_empty());
    // The same form, with the ready connection, saves under the same key.
    let html = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("form_key", &key),
                ("version_id", &version),
                ("association", "company"),
                ("resource:service", &ready_id),
            ],
        )
        .await;
    assert!(html.contains("Saved binding"), "{html}");
    let binding = f.usage(workflow).await[0].binding.binding.as_uuid();
    // Configure to the unready one: refused as such, the choice kept.
    let html = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("binding_id", &binding.to_string()),
                ("expected_state_revision", "1"),
                ("version_id", &version),
                ("resource:service", &unready_id),
            ],
        )
        .await;
    assert!(
        html.contains("Not saved:") && html.contains("not ready"),
        "{html}"
    );
    assert!(!html.contains("Someone changed this binding"), "{html}");
    assert!(html.contains(&format!(r#"<option value="{unready}" selected>"#)));
    // The ready connection loses its secret: activation is refused for that reason.
    sqlx::query(
        "DELETE FROM workflow_http_credentials WHERE company_id = $1 AND connection_id = $2",
    )
    .bind(f.company)
    .bind(ready)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    let html = f
        .activity(f.owner, workflow, binding, 1, true)
        .await
        .unwrap();
    assert!(
        html.contains("Not activated:") && html.contains("not ready"),
        "{html}"
    );
    assert!(!html.contains("changed since the page was shown"), "{html}");
    // A stale row is still said as one.
    credential(ready).await.unwrap();
    assert!(
        f.activity(f.owner, workflow, binding, 1, true)
            .await
            .unwrap()
            .contains("Activated binding")
    );
    let stale = f
        .activity(f.owner, workflow, binding, 1, false)
        .await
        .unwrap();
    assert!(
        stale.contains("changed since the page was shown"),
        "{stale}"
    );
}

/// Stored params the fields cannot carry exactly open as one JSON object, and saving the form
/// unchanged stores the same object (F021).
#[tokio::test]
async fn params_the_fields_cannot_carry_open_as_json_and_save_unchanged() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let mut source = example("data.map", workflow);
    source["parameter_schema"] = json!({
        "type": "object",
        "properties": {"reviewer": {"type": "string"}, "ratio": {"type": "number"}}
    });
    let version = f
        .published(
            workflow,
            "Open",
            &serde_json::to_string_pretty(&source).unwrap(),
        )
        .await;
    let binding = Uuid::new_v4();
    let stored = json!({"reviewer": "", "ratio": 5, "other": {"kept": true}});
    crate::adapters::http::routes::workflows::bindings::configure_binding(
        &f.engine,
        f.company,
        WorkflowActor::authenticated(f.owner).unwrap(),
        binding,
        crate::adapters::http::routes::workflows::bindings::BindingRequest {
            escalation: None,
            expected_state_revision: None,
            association: crate::application::workflow::RelatedAssociation::Company,
            version,
            params: stored.clone(),
            resources: BTreeMap::new(),
            run_as: None,
            message_trigger: None,
        },
    )
    .await
    .unwrap();
    let opened = binding_form(
        f.ui(f.owner),
        Path(workflow),
        Query(BindingFormQuery {
            company_id: f.company,
            binding_id: Some(binding),
        }),
        "/".parse().unwrap(),
    )
    .await
    .unwrap()
    .0;
    assert!(
        opened.contains(r#"name="params_mode" value="json""#),
        "{opened}"
    );
    assert!(!opened.contains(r#"name="param:reviewer""#));
    let typed = {
        let start = opened.find(r#"name="params_json">"#).unwrap() + r#"name="params_json">"#.len();
        let end = start + opened[start..].find("</textarea>").unwrap();
        opened[start..end]
            .trim_start_matches('\n')
            .replace("&quot;", "\"")
    };
    let saved = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("binding_id", &binding.to_string()),
                ("expected_state_revision", "1"),
                ("version_id", &version.to_string()),
                ("params_mode", "json"),
                ("params_json", &typed),
            ],
        )
        .await;
    assert!(saved.contains("Saved binding"), "{saved}");
    assert_eq!(f.usage(workflow).await[0].binding.params, stored);
}

#[path = "channel_response_tests.rs"]
mod channel_response_tests;

#[tokio::test]
async fn workflow_role_binding_activation_refusal_names_the_step_on_the_bindings_pane() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let mut source = example("agent.run", workflow);
    source["steps"]["start"]["with"]
        .as_object_mut()
        .unwrap()
        .remove("agent");
    source["steps"]["start"]["with"]["role"] = json!({"literal":"lead"});
    let version = f
        .published(workflow, "Role workflow", &source.to_string())
        .await
        .to_string();
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    let key = field_value(&pane, "form_key");
    let saved = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("form_key", &key),
                ("version_id", &version),
                ("association", "company"),
            ],
        )
        .await;
    assert!(saved.contains("Saved binding"), "{saved}");
    let usage = f.usage(workflow).await;
    let refused = f
        .activity(
            f.owner,
            workflow,
            usage[0].binding.binding.as_uuid(),
            usage[0].binding.state_revision,
            true,
        )
        .await
        .unwrap();
    assert!(
        refused.contains("Not activated")
            && refused.contains("start")
            && refused.contains("lead")
            && refused.contains("department"),
        "{refused}"
    );
    assert!(!f.usage(workflow).await[0].binding.active);
}

/// Plan06 02A.1: a definition bound on a desk in a lead's unit is the lead's to edit and bind
/// within the unit; binding it to a desk outside that unit is refused like a stranger's request,
/// and a sibling lead reaches none of it.
#[tokio::test]
async fn delegated_admin_authoring_lead_edits_a_definition_bound_in_their_unit_and_cannot_bind_outside()
 {
    use crate::application::ports::channel::ChannelWrite;
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (units, [lead, sibling]) = led_units(&f).await;
    let inside = crate::adapters::persistence::test_support::create_channel(
        &f.persistence,
        f.company,
        ChannelWrite {
            name: "Managed desk".into(),
            slug: "managed-desk".into(),
            enabled: false,
            department_id: Some(units[0]),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap()
    .id;
    let outside = f.channel("Root desk", "root-desk", false).await;
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Support", &with_params(workflow, json!({})))
        .await
        .to_string();
    let bind = async |user: Uuid, channel: Uuid| {
        let pane = f.pane(user, workflow, "bindings").await.unwrap();
        let key = field_value(&pane, "form_key");
        save_binding(
            f.ui(user),
            Path(workflow),
            f.query(),
            form(&[
                ("form_key", &key),
                ("version_id", &version),
                ("association", &format!("channel:{channel}")),
                ("param:reviewer", "rev-1"),
                ("message_trigger", "direct"),
            ]),
        )
        .await
        .map(|html| html.0)
    };
    // The owner binds it on the lead's desk and activates it: the lead now manages it.
    let saved = bind(f.owner, inside).await.unwrap();
    assert!(saved.contains("Saved binding"), "{saved}");
    let bound = f.usage(workflow).await.remove(0);
    let active = f
        .activity(
            f.owner,
            workflow,
            bound.binding.binding.as_uuid(),
            bound.binding.state_revision,
            true,
        )
        .await
        .unwrap();
    assert!(active.contains("Activated binding"), "{active}");

    let editor = f.pane(lead, workflow, "editor").await.unwrap();
    assert!(editor.contains("Support"), "{editor}");
    let pane = f.pane(lead, workflow, "bindings").await.unwrap();
    assert!(
        pane.contains(&format!(r#"value="channel:{inside}""#)),
        "{pane}"
    );
    assert!(
        !pane.contains(&format!(r#"value="channel:{outside}""#)),
        "{pane}"
    );
    let second = bind(lead, inside).await.unwrap();
    assert!(second.contains("Saved binding"), "{second}");
    // U7: a desk outside the lead's units is refused as the command's not-found, which the form
    // words exactly as it words a desk that does not exist.
    let refused = bind(lead, outside).await.unwrap();
    let missing = bind(lead, Uuid::new_v4()).await.unwrap();
    let not_available = "A chosen desk, version, run-as or resource is not available";
    assert!(refused.contains(not_available), "{refused}");
    assert!(missing.contains(not_available), "{missing}");
    assert!(!refused.contains("Saved binding"));
    assert_eq!(f.usage(workflow).await.len(), 2);
    for tab in ["editor", "versions", "bindings"] {
        assert!(matches!(
            f.pane(sibling, workflow, tab).await,
            Err(AppError::NotFound(_))
        ));
    }
    // The library lists what each person manages.
    let listed = async |user: Uuid| {
        f.engine
            .reads()
            .list_definitions(
                CompanyId::new(f.company),
                Some(crate::application::workflow::WorkflowActor::authenticated(user).unwrap()),
                PageRequest::new(None, None).unwrap(),
            )
            .await
            .unwrap()
            .items
            .iter()
            .any(|summary| summary.workflow.as_uuid() == workflow)
    };
    assert!(listed(lead).await && listed(f.owner).await && !listed(sibling).await);
}

/// "Managed" and "Beside", each led by a fresh member: `(units, [lead, sibling])`.
async fn led_units(f: &Fixture) -> (Vec<crate::entities::department::DepartmentId>, [Uuid; 2]) {
    use crate::application::ports::department::DepartmentWrite;
    let departments =
        crate::adapters::persistence::test_support::department_use_cases(&f.persistence);
    let mut units = Vec::new();
    let mut leads = Vec::new();
    for name in ["Managed", "Beside"] {
        let lead = crate::adapters::http::routes::workflows::tests::teammate(
            &f.persistence,
            f.company,
            "member",
        )
        .await;
        let principal: Uuid = sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
        )
        .bind(f.company)
        .bind(lead)
        .fetch_one(f.persistence.pool())
        .await
        .unwrap();
        let unit = departments
            .create_department(
                f.owner,
                f.company,
                DepartmentWrite {
                    name: name.into(),
                    slug: name.to_lowercase(),
                    ..Default::default()
                },
                Some(crate::entities::transport::PrincipalId::new(principal)),
            )
            .await
            .unwrap();
        units.push(unit.id);
        leads.push(lead);
    }
    (units, [leads[0], leads[1]])
}

/// Plan06 decision 2 / B1-F2: the agent pane's "Used by" card is the agent's managers'. A lead
/// reads it for an agent placed in its unit; a root agent and a sibling's view stay not found.
#[tokio::test]
async fn delegated_admin_authoring_agent_usage_card_follows_the_agents_departments() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (units, [lead, sibling]) = led_units(&f).await;
    let placed = f.agent("Placed", "placed").await;
    let root_agent = f.agent("Rooted", "rooted").await;
    let principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2 AND kind='agent'",
    )
    .bind(f.company)
    .bind(placed)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    crate::adapters::persistence::test_support::department_use_cases(&f.persistence)
        .add_member(
            f.owner,
            f.company,
            units[0],
            crate::entities::transport::PrincipalId::new(principal),
        )
        .await
        .unwrap();
    let card = async |user: Uuid, agent: Uuid| {
        agent_usage(f.ui(user), Path(agent), f.query())
            .await
            .map(|html| html.0)
    };
    assert!(card(lead, placed).await.is_ok());
    assert!(card(f.owner, root_agent).await.is_ok());
    for (user, agent) in [(lead, root_agent), (sibling, placed), (f.member, placed)] {
        assert!(
            matches!(card(user, agent).await, Err(AppError::NotFound(_))),
            "{user} {agent}"
        );
    }
}

/// Plan07 D8 (B2-F3): a company-wide binding choosing a connection that belongs to a
/// department is refused on the form with the reach refusal, the choice kept.
#[tokio::test]
async fn unit_resource_selection_binding_form_shows_the_out_of_reach_refusal() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let version = f
        .published(
            workflow,
            "Http",
            &serde_json::to_string_pretty(&example("http.request", workflow)).unwrap(),
        )
        .await
        .to_string();
    let billing = f.persistence.test_unit(f.company, "billing").await;
    let connection = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_http_connections (company_id, id, slug, origin, enabled, bearer, unit_id) \
         VALUES ($1, $2, 'billing-api', 'https://billing.example.test', true, false, $3)",
    )
    .bind(f.company)
    .bind(connection)
    .bind(billing)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    let pane = f.pane(f.owner, workflow, "bindings").await.unwrap();
    let key = field_value(&pane, "form_key");
    let html = f
        .save_binding(
            f.owner,
            workflow,
            &[
                ("form_key", &key),
                ("version_id", &version),
                ("association", "company"),
                ("resource:service", &connection.to_string()),
            ],
        )
        .await;
    assert!(
        html.contains("Not saved:") && html.contains("outside the reach"),
        "{html}"
    );
    assert!(html.contains(&format!(r#"<option value="{connection}" selected>"#)));
    assert!(f.usage(workflow).await.is_empty());
}
