//! Company templates in the workspace (plan company-workflow-templates, batch 3): the "New"
//! pane's section by role, the Versions tab's save form, the header in both states, refusals
//! re-rendered in place, and hostile titles escaped.
use super::*;
use crate::application::ports::department::DepartmentWrite;

const HOSTILE: &str = concat!("<script>", "alert(1)</script>");

/// A lead of a unit under the root: manages a unit, administers nothing company-wide.
async fn lead(f: &Fixture) -> Uuid {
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
    crate::adapters::persistence::test_support::department_use_cases(&f.persistence)
        .create_department(
            f.owner,
            f.company,
            DepartmentWrite {
                name: "Research".into(),
                slug: "research".into(),
                ..Default::default()
            },
            Some(crate::entities::transport::PrincipalId::new(principal)),
        )
        .await
        .unwrap();
    lead
}

impl Fixture {
    async fn new_pane(&self, user: Uuid) -> AppResult<String> {
        new_pane(self.ui(user), self.query())
            .await
            .map(|html| html.0)
    }

    async fn template_form(&self, user: Uuid, version: Uuid) -> WorkflowResult<String> {
        company_template_form(
            self.ui(user),
            Query(TemplateFormQuery {
                company_id: self.company,
                version_id: version,
            }),
        )
        .await
        .map(|html| html.0)
    }

    async fn save_template(&self, user: Uuid, fields: &[(&str, &str)]) -> String {
        save_company_template_form(self.ui(user), self.query(), form(fields))
            .await
            .unwrap()
            .0
    }

    async fn update_template(&self, user: Uuid, template: Uuid, fields: &[(&str, &str)]) -> String {
        update_company_template(self.ui(user), Path(template), self.query(), form(fields))
            .await
            .unwrap()
            .0
    }

    async fn delete_template(&self, user: Uuid, template: Uuid, expected: &str) -> String {
        delete_company_template(
            self.ui(user),
            Path(template),
            self.query(),
            form(&[("expected_revision", expected)]),
        )
        .await
        .unwrap()
        .0
    }

    async fn copy_company(&self, user: Uuid, template: Uuid, revision: &str, key: &str) -> String {
        text(
            copy_company_template(
                self.ui(user),
                Path(template),
                self.query(),
                form(&[("revision", revision), ("command_key", key)]),
            )
            .await
            .unwrap(),
        )
        .await
    }

    /// The company's templates: (id, revision, title).
    async fn stored_templates(&self) -> Vec<(Uuid, i64, String)> {
        sqlx::query_as(
            "SELECT id, revision, title FROM workflow_templates WHERE company_id = $1 ORDER BY title",
        )
        .bind(self.company)
        .fetch_all(self.persistence.pool())
        .await
        .unwrap()
    }

    /// A published workflow saved by the owner as a new company template titled `title`: the
    /// template's id and the version.
    async fn saved_template(&self, title: &str) -> (Uuid, Uuid) {
        let workflow = Uuid::new_v4();
        let version = self
            .published(workflow, "Report", &source_of("data.map", workflow))
            .await;
        let saved = self
            .save_template(
                self.owner,
                &[
                    ("version_id", &version.to_string()),
                    ("title", title),
                    ("description", "Shared"),
                    ("target", "new"),
                    ("command_key", &Uuid::new_v4().to_string()),
                ],
            )
            .await;
        assert!(saved.contains("Saved as the company template"), "{saved}");
        let id = self
            .stored_templates()
            .await
            .into_iter()
            .find(|(_, _, stored)| stored == title)
            .unwrap()
            .0;
        (id, version)
    }
}

#[tokio::test]
async fn company_templates_ui_section_and_controls_follow_the_role() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let empty = f.new_pane(f.owner).await.unwrap();
    assert!(empty.contains("Start from a company template"), "{empty}");
    assert!(empty.contains(
        "No company templates yet. Owners and admins can save a published version from its Versions tab."
    ));

    // The Versions tab offers the save form to owners and admins, prefilled from the version.
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, "Weekly report", &source_of("data.map", workflow))
        .await;
    for user in [f.owner, f.admin] {
        let versions = f.pane(user, workflow, "versions").await.unwrap();
        assert!(versions.contains("Save as company template"), "{versions}");
        assert!(versions.contains(r#"id="company-template-form""#));
    }
    let offered = f.template_form(f.owner, version).await.unwrap();
    assert!(
        offered.contains(r#"name="title" value="Weekly report""#),
        "{offered}"
    );
    assert!(offered.contains(r#"value="new" autocomplete="off" checked"#));
    assert!(offered.contains(pages::COMPANY_TEMPLATE_NOTE));
    let key = field_value(&offered, "command_key");
    let fields = [
        ("version_id", version.to_string()),
        ("title", "Weekly report".to_owned()),
        ("description", "Every Monday".to_owned()),
        ("target", "new".to_owned()),
        ("command_key", key),
    ];
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let saved = f.save_template(f.owner, &fields).await;
    assert!(
        saved.contains("Saved as the company template Weekly report"),
        "{saved}"
    );
    // The new template is offered to replace on the next save.
    assert!(
        saved.contains("Replace Weekly report (revision 1)"),
        "{saved}"
    );
    // A retry of the key saves nothing more.
    f.save_template(f.owner, &fields).await;
    let stored = f.stored_templates().await;
    assert_eq!(stored.len(), 1);
    let template = stored[0].0;

    // Owners and admins see the management forms; a unit lead sees the template and Copy only.
    for user in [f.owner, f.admin] {
        let pane = f.new_pane(user).await.unwrap();
        assert!(pane.contains("Weekly report") && pane.contains("Every Monday"));
        assert!(pane.contains(&format!(
            "/ui/workflows/company-templates/{template}/update"
        )));
        assert!(pane.contains(&format!(
            "/ui/workflows/company-templates/{template}/delete"
        )));
        assert!(
            pane.contains("Revision 1 · saved from Weekly report version"),
            "{pane}"
        );
    }
    let lead = lead(&f).await;
    let pane = f.new_pane(lead).await.unwrap();
    assert!(pane.contains("Weekly report"), "{pane}");
    assert!(pane.contains(&format!("/ui/workflows/company-templates/{template}/copy")));
    assert!(
        !pane.contains("/update?") && !pane.contains("/delete?"),
        "{pane}"
    );
    assert!(!pane.contains("Edit details"));

    // The server refuses a lead's forged posts, re-rendering the region with the refusal.
    let refused = f
        .update_template(
            lead,
            template,
            &[
                ("expected_revision", "1"),
                ("title", "Lead's"),
                ("description", ""),
            ],
        )
        .await;
    assert!(
        refused.contains("The template was not changed"),
        "{refused}"
    );
    let refused = f.delete_template(lead, template, "1").await;
    assert!(
        refused.contains("The template was not deleted"),
        "{refused}"
    );
    let refused = f
        .save_template(
            lead,
            &[
                ("version_id", &version.to_string()),
                ("title", "Lead's"),
                ("description", ""),
                ("target", "new"),
                ("command_key", "lead-save"),
            ],
        )
        .await;
    assert!(refused.contains("Nothing was saved"), "{refused}");
    assert!(matches!(
        f.template_form(lead, version).await,
        Err(WorkflowError::App(AppError::NotFound(_)))
    ));
    assert_eq!(
        f.stored_templates().await,
        vec![(template, 1, "Weekly report".to_owned())]
    );
    // A lead copies it into a draft of their unit.
    let copied = f.copy_company(lead, template, "1", "lead-copy").await;
    assert!(copied.contains("Company template copied"), "{copied}");
    // On a version of the lead's own workflow, only owners and admins are offered the save.
    let page = f
        .engine
        .reads()
        .list_definitions(
            CompanyId::new(f.company),
            None,
            PageRequest::new(None, None).unwrap(),
        )
        .await
        .unwrap();
    let copy = page
        .items
        .iter()
        .find(|item| item.company_template.is_some())
        .unwrap()
        .workflow;
    let source = f
        .engine
        .reads()
        .definition(CompanyId::new(f.company), copy)
        .await
        .unwrap()
        .unwrap()
        .source;
    f.published(copy.as_uuid(), "Weekly report", &source).await;
    let versions = f.pane(lead, copy.as_uuid(), "versions").await.unwrap();
    assert!(versions.contains("Published versions"), "{versions}");
    assert!(!versions.contains("Save as company template"), "{versions}");
    assert!(!versions.contains(r#"id="company-template-form""#));
    let versions = f.pane(f.owner, copy.as_uuid(), "versions").await.unwrap();
    assert!(versions.contains("Save as company template"), "{versions}");
    // A plain member does not reach the pane.
    assert!(matches!(
        f.new_pane(f.member).await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn company_templates_ui_header_names_the_template_or_its_deletion() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (template, _) = f.saved_template("Intake").await;
    let copied = f.copy_company(f.owner, template, "1", "copy").await;
    assert!(copied.contains("Company template copied"), "{copied}");
    assert!(
        copied.contains("copied from company template Intake"),
        "{copied}"
    );
    let page = f
        .engine
        .reads()
        .list_definitions(
            CompanyId::new(f.company),
            None,
            PageRequest::new(None, None).unwrap(),
        )
        .await
        .unwrap();
    let copy = page
        .items
        .iter()
        .find(|item| item.company_template.is_some())
        .unwrap()
        .workflow
        .as_uuid();
    // A retry of the key opens the same draft.
    let again = f.copy_company(f.owner, template, "1", "copy").await;
    assert!(again.contains(&copy.to_string()), "{again}");

    // The header follows the template's current title, then its deletion.
    let renamed = f
        .update_template(
            f.owner,
            template,
            &[
                ("expected_revision", "1"),
                ("title", "Intake v2"),
                ("description", ""),
            ],
        )
        .await;
    assert!(
        renamed.contains("Saved the details of Intake v2 (revision 2)."),
        "{renamed}"
    );
    let editor = f.pane(f.owner, copy, "editor").await.unwrap();
    assert!(
        editor.contains("copied from company template Intake v2"),
        "{editor}"
    );
    let deleted = f.delete_template(f.owner, template, "2").await;
    assert!(deleted.contains("Deleted the template."), "{deleted}");
    let editor = f.pane(f.owner, copy, "editor").await.unwrap();
    assert!(
        editor.contains("copied from a deleted company template"),
        "{editor}"
    );
    assert!(
        !editor.contains("copied from template"),
        "no shipped origin"
    );
}

#[tokio::test]
async fn company_templates_ui_refusals_rerender_in_place() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (template, version) = f.saved_template("Triage").await;
    let replace = |expected: &str| {
        vec![
            ("version_id", version.to_string()),
            ("title", "Triage".to_owned()),
            ("description", "Replaced".to_owned()),
            ("target", format!("{template}@{expected}")),
            ("command_key", Uuid::new_v4().to_string()),
        ]
    };
    let fields = replace("1");
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let replaced = f.save_template(f.owner, &fields).await;
    assert!(
        replaced.contains("Replaced Triage with this version: now revision 2."),
        "{replaced}"
    );
    // The same form again names a revision that moved: nothing is saved, the choice stays.
    let stale = f.save_template(f.owner, &fields).await;
    assert!(
        stale.contains("Nothing was saved: The template changed; reload it."),
        "{stale}"
    );
    assert!(
        stale.contains(&format!(
            r#"value="{template}@2" autocomplete="off" checked"#
        )),
        "{stale}"
    );
    let stale = f
        .update_template(
            f.owner,
            template,
            &[
                ("expected_revision", "1"),
                ("title", "Old"),
                ("description", ""),
            ],
        )
        .await;
    assert!(stale.contains("The template was not changed"), "{stale}");
    let stale = f.copy_company(f.owner, template, "1", "stale-copy").await;
    assert!(stale.contains("The template was not copied"), "{stale}");
    let stale = f.delete_template(f.owner, template, "1").await;
    assert!(stale.contains("The template was not deleted"), "{stale}");
    let missing = f
        .copy_company(f.owner, Uuid::new_v4(), "1", "missing")
        .await;
    assert!(missing.contains("The template was not copied"), "{missing}");
    let blank = f
        .update_template(
            f.owner,
            template,
            &[
                ("expected_revision", "2"),
                ("title", "   "),
                ("description", ""),
            ],
        )
        .await;
    assert!(blank.contains("The template was not changed"), "{blank}");
    assert_eq!(
        f.stored_templates().await,
        vec![(template, 2, "Triage".to_owned())]
    );
}

#[tokio::test]
async fn company_templates_ui_escape_hostile_titles() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    // The workflow's title (the row's "saved from"), the template's title and its description
    // (the row and the edit form's textarea) are all hostile.
    let workflow = Uuid::new_v4();
    let version = f
        .published(workflow, HOSTILE, &source_of("data.map", workflow))
        .await;
    let saved = f
        .save_template(
            f.owner,
            &[
                ("version_id", &version.to_string()),
                ("title", HOSTILE),
                ("description", HOSTILE),
                ("target", "new"),
                ("command_key", "hostile-save"),
            ],
        )
        .await;
    assert!(!saved.contains(HOSTILE), "{saved}");
    let template = f.stored_templates().await[0].0;
    let escaped = concat!("&lt;script&gt;", "alert(1)&lt;/script&gt;");
    let pane = f.new_pane(f.owner).await.unwrap();
    assert!(!pane.contains(HOSTILE), "{pane}");
    assert!(
        pane.contains(&format!(r#"<h4 class="font-semibold">{escaped}</h4>"#)),
        "{pane}"
    );
    assert!(
        pane.contains(&format!(r#"<p class="text-sm opacity-70">{escaped}</p>"#)),
        "the row's description: {pane}"
    );
    assert!(
        pane.contains(&format!("saved from {escaped} version")),
        "{pane}"
    );
    assert!(
        pane.contains(&format!(r#"maxlength="4096">{escaped}</textarea>"#)),
        "the edit form's description: {pane}"
    );
    let copied = f.copy_company(f.owner, template, "1", "hostile").await;
    assert!(!copied.contains(HOSTILE), "{copied}");
    assert!(copied.contains(&format!("copied from company template {escaped}")));
    let page = f
        .engine
        .reads()
        .list_definitions(
            CompanyId::new(f.company),
            None,
            PageRequest::new(None, None).unwrap(),
        )
        .await
        .unwrap();
    let source = page
        .items
        .iter()
        .find(|item| item.company_template.is_none())
        .unwrap();
    let versions = f
        .pane(f.owner, source.workflow.as_uuid(), "versions")
        .await
        .unwrap();
    let version = f
        .engine
        .reads()
        .definition(CompanyId::new(f.company), source.workflow)
        .await
        .unwrap()
        .unwrap()
        .versions[0]
        .version
        .as_uuid();
    assert!(versions.contains("Save as company template"));
    let offered = f.template_form(f.owner, version).await.unwrap();
    assert!(
        offered.contains(&format!("Replace {escaped} (revision 1)")),
        "{offered}"
    );
    assert!(!offered.contains(HOSTILE));
}

/// The plan's copy check: a fresh copy of a template whose source names an MCP tool asks in the
/// editor for the connection that tool goes through, which is what the save form's note says.
#[tokio::test]
async fn company_templates_ui_copy_of_an_mcp_workflow_chooses_its_connection_in_the_editor() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let connection = reviewed_connection(&f).await;
    let workflow = Uuid::new_v4();
    let source = source_of("mcp.call", workflow);
    f.draft(workflow, "Lookup", &source).await;
    let field = connection.to_string();
    let validated = f
        .save(
            workflow,
            &[
                ("expected_revision", "1"),
                ("title", "Lookup"),
                ("source", &source),
                ("intent", "validate"),
                ("mcp:service:lookup", &field),
            ],
        )
        .await
        .unwrap();
    let preview = &validated[validated.find(r#"id="workflow-preview""#).unwrap()..];
    let published = text(
        publish(
            f.ui(f.owner),
            Path(workflow),
            f.query(),
            form(&[
                ("expected_revision", "2"),
                ("command_key", &field_value(preview, "command_key")),
                (
                    "previewed_dependencies",
                    &field_value(preview, "previewed_dependencies"),
                ),
                ("mcp:service:lookup", &field),
            ]),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(published.contains("Published version"), "{published}");
    let version = f
        .engine
        .reads()
        .definition(CompanyId::new(f.company), WorkflowId::new(workflow))
        .await
        .unwrap()
        .unwrap()
        .versions[0]
        .version
        .as_uuid();
    let offered = f.template_form(f.owner, version).await.unwrap();
    assert!(offered.contains(pages::COMPANY_TEMPLATE_NOTE), "{offered}");
    let saved = f
        .save_template(
            f.owner,
            &[
                ("version_id", &version.to_string()),
                ("title", "Lookup"),
                ("description", ""),
                ("target", "new"),
                ("command_key", "mcp-template"),
            ],
        )
        .await;
    assert!(
        saved.contains("Saved as the company template Lookup"),
        "{saved}"
    );
    let template = f.stored_templates().await[0].0;
    let copied = f.copy_company(f.owner, template, "1", "mcp-copy").await;
    assert!(copied.contains("Company template copied"), "{copied}");
    // The copy's editor asks which connection its tool goes through before it is published.
    assert!(
        copied.contains("Connections for the draft's tools"),
        "{copied}"
    );
    assert!(
        copied.contains(&format!(r#"<option value="{connection}""#)),
        "{copied}"
    );
}

/// HTTP AGENTS.md: each new workspace route, used by the owner of another company with this
/// company's template and version ids under their own company, finds nothing and changes nothing
/// on either side. That owner passes template management, so only the foreign id decides.
#[tokio::test]
async fn company_templates_ui_foreign_ids_reach_nothing() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (template, version) = f.saved_template("Ours").await;
    // A version of the other company's own, so a replace names only a foreign template.
    let theirs = Uuid::new_v4();
    let stranger = WorkflowActor::authenticated(f.stranger).unwrap();
    let draft = save_draft(
        &f.engine,
        f.other,
        stranger,
        theirs,
        None,
        DraftContent {
            title: "Theirs".into(),
            description: String::new(),
            source: source_of("data.map", theirs),
        },
    )
    .await
    .unwrap();
    let (their_version, _) = publish_draft(
        &f.engine,
        f.other,
        stranger,
        theirs,
        PublishRequest {
            expected_revision: draft.revision().get(),
            command_key: "theirs",
            http: &[],
            mcp: &[],
            practice_moves: &[],
        },
    )
    .await
    .unwrap();
    let elsewhere = || {
        Query(CompanyQuery {
            company_id: f.other,
        })
    };
    let ui = || f.ui(f.stranger);
    let updated = update_company_template(
        ui(),
        Path(template),
        elsewhere(),
        form(&[
            ("expected_revision", "1"),
            ("title", "Taken"),
            ("description", ""),
        ]),
    )
    .await
    .unwrap()
    .0;
    assert!(
        updated.contains("The template was not changed"),
        "{updated}"
    );
    let deleted = delete_company_template(
        ui(),
        Path(template),
        elsewhere(),
        form(&[("expected_revision", "1")]),
    )
    .await
    .unwrap()
    .0;
    assert!(
        deleted.contains("The template was not deleted"),
        "{deleted}"
    );
    let copied = text(
        copy_company_template(
            ui(),
            Path(template),
            elsewhere(),
            form(&[("revision", "1"), ("command_key", "foreign-copy")]),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(copied.contains("The template was not copied"), "{copied}");
    let save = |version: Uuid, target: String, key: &'static str| {
        let ui = ui();
        async move {
            save_company_template_form(
                ui,
                Query(CompanyQuery {
                    company_id: f.other,
                }),
                form(&[
                    ("version_id", &version.to_string()),
                    ("title", "Taken"),
                    ("description", ""),
                    ("target", &target),
                    ("command_key", key),
                ]),
            )
            .await
            .unwrap()
            .0
        }
    };
    // This company's version, as a new template of theirs.
    let saved = save(version, "new".into(), "foreign-save").await;
    assert!(saved.contains("Nothing was saved"), "{saved}");
    // Their own version, replacing this company's template.
    let replaced = save(
        their_version.as_uuid(),
        format!("{template}@1"),
        "foreign-replace",
    )
    .await;
    assert!(replaced.contains("Nothing was saved"), "{replaced}");
    assert!(matches!(
        company_template_form(
            ui(),
            Query(TemplateFormQuery {
                company_id: f.other,
                version_id: version,
            }),
        )
        .await,
        Err(WorkflowError::App(AppError::NotFound(_)))
    ));
    assert_eq!(
        f.stored_templates().await,
        vec![(template, 1, "Ours".to_owned())]
    );
    let theirs_stored: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_templates WHERE company_id = $1), \
                (SELECT count(*) FROM workflow_definitions WHERE company_id = $1)",
    )
    .bind(f.other)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    assert_eq!(theirs_stored, (0, 1), "nothing made in the other company");
}

#[tokio::test]
async fn sheets_publication_compare_and_company_template_warning_routes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let v1_source = format!(
        r#"format_version: 1
workflow_id: {workflow}
input_schema: {{type: object, additionalProperties: false}}
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: true
resources:
  - slot: sales
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Sales leads": "1ExampleLeads_AaBbCcDdEeFf0123456789"
entry: start
steps:
  start:
    type: data.map
    with:
      value: {{literal: "ok"}}
      output_schema: {{literal: {{type: string}}}}
    routes: {{success: $end}}
limits: {{max_steps: 4, max_context_bytes: 65536}}
"#
    );
    let version = f.published(workflow, "Sheets workflow", &v1_source).await;

    // 1. Production company_template_form route inspects version.source structurally and renders warning!
    let tpl_html = f.template_form(f.owner, version).await.unwrap();
    assert!(
        tpl_html.contains("id=\"company-template-sheets-id-warning\""),
        "company_template_form must warn on literal Google spreadsheet IDs: {tpl_html}"
    );
    assert!(tpl_html.contains("1 literal Google spreadsheet ID"));

    // 2. Save draft with switched spreadsheet ID under the SAME local name "Sales leads",
    //    then call production versions::compare route -> highlights target ID change!
    let v2_source = v1_source.replace(
        "1ExampleLeads_AaBbCcDdEeFf0123456789",
        "1SwitchedLeads_ZzYyXx9876543210",
    );
    let defs = f.engine.definitions(vec![], vec![]);
    defs.save(crate::application::workflow::lifecycle::SaveDraft {
        target: crate::application::workflow::lifecycle::DefinitionTarget {
            company: CompanyId::new(f.company),
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            workflow: WorkflowId::new(workflow),
        },
        expected: Some(crate::domain::workflow::DraftRevision::new(1).unwrap()),
        content: crate::application::workflow::lifecycle::DraftContent {
            title: "Sheets workflow".into(),
            description: String::new(),
            source: v2_source,
        },
    })
    .await
    .unwrap();

    let cmp_html = compare(
        f.ui(f.owner),
        Path(workflow),
        Query(CompareQuery {
            company_id: f.company,
            from: version.to_string(),
            to: "draft".into(),
        }),
    )
    .await
    .unwrap()
    .0;
    assert!(
        cmp_html.contains("id=\"workflow-compare-sheet-targets\""),
        "compare route must highlight switched Google Sheets target ID: {cmp_html}"
    );
    assert!(cmp_html.contains("spreadsheet ID changed under the same local name"));
    assert!(cmp_html.contains("1ExampleLeads_AaBbCcDdEeFf0123456789"));
    assert!(cmp_html.contains("1SwitchedLeads_ZzYyXx9876543210"));
}

#[path = "company_template_e2e_tests.rs"]
mod company_template_e2e_tests;
