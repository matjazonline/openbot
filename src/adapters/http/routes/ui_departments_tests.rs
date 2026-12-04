//! The Departments tab's routes (01-departments 04A), mirroring `channel_authorization_tests.rs`:
//! a member or stranger gets `404` on every department write and a member sees only their own
//! departments; an owner's writes render, and a refusal comes back on the form that made it.
//! `department_ui_`.
use super::super::authorization_test_support::{Fixture, denied};
use super::*;
use axum::http::StatusCode;
#[path = "ui_department_knowledge_tests.rs"]
mod knowledge;

pub(super) fn workspace(f: &Fixture, user: &crate::entities::user::User) -> Workspace {
    Workspace {
        company_use_cases: f.companies.clone(),
        department_use_cases: f.departments(),
        knowledge: Arc::new(crate::application::knowledge::KnowledgeLibrary::new(
            f.persistence.clone(),
            Arc::new(
                crate::application::knowledge::test_support::DeterministicTextEmbedder::default(),
            ),
        )),
        config: f.config.clone(),
        blueprints: blueprints(f),
        user_id: user.id,
    }
}

pub(super) fn blueprints(f: &Fixture) -> Arc<crate::application::blueprint::BlueprintUseCases> {
    Arc::new(crate::application::blueprint::BlueprintUseCases::new(
        f.persistence.clone(),
        f.persistence.clone(),
        Arc::new(
            crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply::new(
                (*f.persistence).clone(),
                crate::adapters::persistence::test_support::provisioning_templates(),
            ),
        ),
        crate::use_cases::agent::SpamScanning::Available,
        crate::adapters::persistence::test_support::provisioning_templates().blueprint(),
    ))
}

pub(super) async fn body(response: Response) -> (StatusCode, Option<String>, String) {
    let status = response.status();
    let pushed = response
        .headers()
        .get("HX-Push-Url")
        .map(|value| value.to_str().unwrap().to_owned());
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, pushed, String::from_utf8(bytes.to_vec()).unwrap())
}

pub(super) async fn person(f: &Fixture, user: &crate::entities::user::User) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(f.company.id)
    .bind(user.id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap()
}

fn form(name: &str, slug: &str) -> DepartmentFormData {
    DepartmentFormData {
        name: name.into(),
        slug: Some(slug.into()),
        ..DepartmentFormData::default()
    }
}

pub(super) async fn create(f: &Fixture, name: &str, slug: &str) -> DepartmentId {
    f.departments()
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: name.into(),
                slug: slug.into(),
                ..DepartmentWrite::default()
            },
            None,
        )
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn department_ui_writes_answer_404_to_members_strangers_and_foreign_companies() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let department = create(&f, "Hidden", "hidden").await.as_uuid();
    let principal = person(&f, &f.owner).await;
    let cases = [
        (&f.owner, f.foreign.id, f.foreign.name.as_str()),
        (&f.member, f.company.id, f.company.name.as_str()),
        (&f.stranger, f.company.id, f.company.name.as_str()),
    ];
    for (user, company, hidden) in cases {
        let ws = || workspace(&f, user);
        let principal_form = || {
            Form(PrincipalFormData {
                principal_id: Some(principal.to_string()),
            })
        };
        denied(
            create_department(ws(), Path(company), Form(form("New", "new"))).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            new_department(ws(), Path(company)).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            update_department(
                ws(),
                Path((company, department)),
                Form(form("Renamed", "renamed")),
            )
            .await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            delete_department(ws(), Path((company, department))).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            add_member(ws(), Path((company, department)), principal_form()).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            remove_member(ws(), Path((company, department, principal))).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            assign_lead(ws(), Path((company, department)), principal_form()).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            clear_lead(ws(), Path((company, department, principal))).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
    }
    // Nothing changed: the department is still there under its name, with no members or lead.
    let detail = f
        .departments()
        .visible_department(f.owner.id, f.company.id, DepartmentId::new(department))
        .await
        .unwrap();
    assert_eq!(detail.department.name, "Hidden");
    assert!(detail.members.is_empty() && detail.roles.is_empty());
    assert_eq!(
        f.departments()
            .list_departments(
                f.owner.id,
                f.company.id,
                crate::entities::department::ArchivedUnits::Include
            )
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn department_ui_member_sees_only_their_departments() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let mine = create(&f, "Mine", "mine").await;
    let theirs = create(&f, "Theirs", "theirs").await;
    let member = person(&f, &f.member).await;
    f.departments()
        .add_member(f.owner.id, f.company.id, mine, PrincipalId::new(member))
        .await
        .unwrap();

    let section = close_department(workspace(&f, &f.member), Path(f.company.id))
        .await
        .unwrap()
        .0;
    assert!(section.contains(">Mine<"), "{section}");
    assert!(!section.contains(">Theirs<"));
    assert!(!section.contains("New department"));

    let shown = show_department(
        workspace(&f, &f.member),
        Path((f.company.id, mine.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(shown.contains("mine@"));
    assert!(!shown.contains("hx-put="), "a member gets no forms");
    denied(
        show_department(
            workspace(&f, &f.member),
            Path((f.company.id, theirs.as_uuid())),
        )
        .await,
        StatusCode::NOT_FOUND,
        &f.company.name,
    )
    .await;
    // A stranger reads nothing at all.
    denied(
        close_department(workspace(&f, &f.stranger), Path(f.company.id)).await,
        StatusCode::NOT_FOUND,
        &f.company.name,
    )
    .await;
}

#[tokio::test]
async fn department_ui_owner_writes_render_and_refusals_land_on_their_form() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let ws = || workspace(&f, &f.owner);
    let company = f.company.id;

    // Create, with a blank slug following the name.
    let created = create_department(
        ws(),
        Path(company),
        Form(DepartmentFormData {
            name: "Sales Team".into(),
            charter: Some("Win customers.".into()),
            ..DepartmentFormData::default()
        }),
    )
    .await
    .unwrap();
    let (status, pushed, html) = body(created).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Department created."));
    assert!(html.contains("sales-team@"), "{html}");
    assert!(html.contains("Win customers."));
    let sales = f
        .departments()
        .list_departments(
            f.owner.id,
            company,
            crate::entities::department::ArchivedUnits::Include,
        )
        .await
        .unwrap()
        .into_iter()
        .find(|department| department.slug.as_str() == "sales-team")
        .unwrap();
    assert_eq!(
        pushed.as_deref(),
        Some(
            format!(
                "/ui/companies?company_id={company}&tab=departments&department_id={}",
                sales.id
            )
            .as_str()
        )
    );
    // The department's own desk is listed as one it owns.
    assert!(html.contains(r#"id="department-desks""#));

    // A taken slug is refused on the create form, which keeps what was typed.
    let (status, pushed, html) = body(
        create_department(ws(), Path(company), Form(form("Sales again", "sales-team")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pushed, None);
    let create_form = &html[html.find(r#"id="department-create""#).unwrap()..];
    let create_form = &create_form[..create_form.find("</form>").unwrap()];
    assert!(
        create_form.contains("Failed to create department"),
        "{html}"
    );
    assert!(create_form.contains(r#"value="Sales again""#));

    // A child, then a cycle: making Sales a child of its own child is refused on the edit form.
    let child = create(&f, "Inside", "inside").await;
    f.departments()
        .update_department(
            f.owner.id,
            company,
            child,
            crate::application::ports::department::DepartmentEdit {
                parent_id: Some(Some(sales.id)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let (_, _, html) = body(
        update_department(
            ws(),
            Path((company, sales.id.as_uuid())),
            Form(DepartmentFormData {
                parent_id: Some(child.to_string()),
                ..form("Sales Team", "sales-team")
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    let edit_form = &html[html.find(r#"id="department-edit""#).unwrap()..];
    let edit_form = &edit_form[..edit_form.find("</form>").unwrap()];
    assert!(edit_form.contains("Failed to save department"), "{html}");
    let stored = f
        .departments()
        .visible_department(f.owner.id, company, sales.id)
        .await
        .unwrap();
    let root = f
        .departments()
        .list_departments(
            f.owner.id,
            company,
            crate::entities::department::ArchivedUnits::Include,
        )
        .await
        .unwrap()
        .into_iter()
        .find(|department| department.is_root)
        .unwrap();
    assert_eq!(stored.department.parent_id, Some(root.id));

    // A slug edit does not move the department's desk: the header keeps the desk's address (F1).
    let (_, _, html) = body(
        update_department(
            ws(),
            Path((company, sales.id.as_uuid())),
            Form(form("Sales Team", "revenue")),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(html.contains("Department saved."), "{html}");
    let header = &html[html.find(r#"id="department-address""#).unwrap()..];
    let header = &header[..header.find("</p>").unwrap()];
    assert!(header.contains("sales-team@"), "{header}");
    assert!(!header.contains("revenue@"), "{header}");

    // A department that still owns its desk is not deleted; the refusal is on the delete card.
    let (_, _, html) = body(
        delete_department(ws(), Path((company, sales.id.as_uuid())))
            .await
            .unwrap(),
    )
    .await;
    let delete_card = &html[html.find(r#"id="department-delete""#).unwrap()..];
    assert!(
        delete_card[..delete_card.find("Delete department</button>").unwrap()]
            .contains("Failed to delete department"),
        "{html}"
    );

    // Members and the lead.
    let member = person(&f, &f.member).await;
    let (_, _, html) = body(
        add_member(
            ws(),
            Path((company, sales.id.as_uuid())),
            Form(PrincipalFormData {
                principal_id: Some(member.to_string()),
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(html.contains("Member added."));
    assert!(html.contains(&format!("/members/{member}")));
    let (_, _, html) = body(
        assign_lead(
            ws(),
            Path((company, sales.id.as_uuid())),
            Form(PrincipalFormData {
                principal_id: Some(member.to_string()),
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(html.contains("Lead assigned."));
    assert!(html.contains(&format!("/lead/{member}")));
    let (_, _, html) = body(
        clear_lead(ws(), Path((company, sales.id.as_uuid(), member)))
            .await
            .unwrap(),
    )
    .await;
    assert!(html.contains("Lead cleared."));
    assert!(html.contains("No lead."));
    let (_, _, html) = body(
        remove_member(ws(), Path((company, sales.id.as_uuid(), member)))
            .await
            .unwrap(),
    )
    .await;
    assert!(html.contains("Member removed."));
    assert!(html.contains("No members yet."));

    // An empty choice is refused on the members form, not as an error page.
    let (status, _, html) = body(
        add_member(
            ws(),
            Path((company, sales.id.as_uuid())),
            Form(PrincipalFormData { principal_id: None }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Choose a person or agent."));

    // A department with no desk and no children is deleted, and the tab shows nothing selected.
    let leaf = child;
    let leaf_desk: Uuid =
        sqlx::query_scalar("SELECT id FROM channels WHERE company_id = $1 AND department_id = $2")
            .bind(company)
            .bind(leaf.as_uuid())
            .fetch_one(f.persistence.pool())
            .await
            .unwrap();
    sqlx::query("UPDATE channels SET department_id=(SELECT id FROM departments WHERE company_id=channels.company_id AND is_root) WHERE id=$1")
        .bind(leaf_desk)
        .execute(f.persistence.pool())
        .await
        .unwrap();
    let (_, pushed, html) = body(
        delete_department(ws(), Path((company, leaf.as_uuid())))
            .await
            .unwrap(),
    )
    .await;
    assert!(html.contains("Department deleted."), "{html}");
    assert!(!html.contains(">Inside<"));
    assert_eq!(
        pushed.as_deref(),
        Some(format!("/ui/companies?company_id={company}&tab=departments").as_str())
    );
}

/// `src/adapters/http/AGENTS.md`: another company's valid ids under the caller's own company path
/// are not found, or refused on the form, and never change the other company (F3).
#[tokio::test]
async fn department_ui_foreign_ids_under_the_owners_path_change_nothing() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let ws = || workspace(&f, &f.owner);
    let company = f.company.id;
    let mine = create(&f, "Mine", "mine").await;
    // The foreign company is the stranger's: its department, with its owner as member and lead.
    let foreign = f.departments();
    let theirs = foreign
        .create_department(
            f.stranger.id,
            f.foreign.id,
            DepartmentWrite {
                name: "Theirs".into(),
                slug: "theirs".into(),
                ..DepartmentWrite::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let their_person: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(f.foreign.id)
    .bind(f.stranger.id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    foreign
        .add_member(
            f.stranger.id,
            f.foreign.id,
            theirs,
            PrincipalId::new(their_person),
        )
        .await
        .unwrap();
    foreign
        .assign_role(
            f.stranger.id,
            f.foreign.id,
            theirs,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: PrincipalId::new(their_person),
                decider: false,
            },
        )
        .await
        .unwrap();
    let their_id = theirs.as_uuid();
    let principal_form = |id: Uuid| {
        Form(PrincipalFormData {
            principal_id: Some(id.to_string()),
        })
    };

    // Their department under my company's path: not found, whatever the request.
    let hidden = f.foreign.name.as_str();
    denied(
        show_department(ws(), Path((company, their_id))).await,
        StatusCode::NOT_FOUND,
        hidden,
    )
    .await;
    denied(
        update_department(
            ws(),
            Path((company, their_id)),
            Form(form("Taken", "taken")),
        )
        .await,
        StatusCode::NOT_FOUND,
        hidden,
    )
    .await;
    denied(
        delete_department(ws(), Path((company, their_id))).await,
        StatusCode::NOT_FOUND,
        hidden,
    )
    .await;
    denied(
        add_member(
            ws(),
            Path((company, their_id)),
            principal_form(their_person),
        )
        .await,
        StatusCode::NOT_FOUND,
        hidden,
    )
    .await;
    denied(
        remove_member(ws(), Path((company, their_id, their_person))).await,
        StatusCode::NOT_FOUND,
        hidden,
    )
    .await;
    denied(
        assign_lead(
            ws(),
            Path((company, their_id)),
            principal_form(their_person),
        )
        .await,
        StatusCode::NOT_FOUND,
        hidden,
    )
    .await;
    denied(
        clear_lead(ws(), Path((company, their_id, their_person))).await,
        StatusCode::NOT_FOUND,
        hidden,
    )
    .await;
    // Their department as my new department's parent is refused on the create form.
    let (status, _, html) = body(
        create_department(
            ws(),
            Path(company),
            Form(DepartmentFormData {
                parent_id: Some(their_id.to_string()),
                ..form("Child", "child")
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Failed to create department"), "{html}");
    assert!(!html.contains(hidden));

    // Their person in my department's forms and paths: refused on the form, nothing added.
    let mine_id = mine.as_uuid();
    for (label, response) in [
        (
            "add member",
            add_member(ws(), Path((company, mine_id)), principal_form(their_person))
                .await
                .unwrap(),
        ),
        (
            "assign lead",
            assign_lead(ws(), Path((company, mine_id)), principal_form(their_person))
                .await
                .unwrap(),
        ),
        (
            "remove member",
            remove_member(ws(), Path((company, mine_id, their_person)))
                .await
                .unwrap(),
        ),
        (
            "clear lead",
            clear_lead(ws(), Path((company, mine_id, their_person)))
                .await
                .unwrap(),
        ),
    ] {
        let (status, _, html) = body(response).await;
        assert_eq!(status, StatusCode::OK, "{label}");
        assert!(html.contains("Failed to"), "{label}: {html}");
        assert!(!html.contains(hidden), "{label}");
    }
    let detail = f
        .departments()
        .visible_department(f.owner.id, company, mine)
        .await
        .unwrap();
    assert!(detail.members.is_empty() && detail.roles.is_empty());
    assert!(
        !f.departments()
            .list_departments(
                f.owner.id,
                company,
                crate::entities::department::ArchivedUnits::Include
            )
            .await
            .unwrap()
            .iter()
            .any(|department| department.slug.as_str() == "child")
    );

    // Their department is untouched: name, member and lead as they were.
    let untouched = foreign
        .visible_department(f.stranger.id, f.foreign.id, theirs)
        .await
        .unwrap();
    assert_eq!(untouched.department.name, "Theirs");
    assert_eq!(untouched.members.len(), 1);
    assert_eq!(untouched.roles.len(), 1);
    assert_eq!(untouched.members[0].principal_id.as_uuid(), their_person);
}

/// Plan06 02A: a unit lead reaches the Departments routes and writes inside its unit; a sibling
/// lead's write there changes nothing, and a plain member is still told nothing.
#[tokio::test]
async fn delegated_admin_routes_department_writes_follow_the_lead_unit() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let d = f.delegation().await;
    let unit = d.unit.as_uuid();
    let child = |name: &str| DepartmentFormData {
        parent_id: Some(unit.to_string()),
        ..form(name, &name.to_lowercase())
    };
    let new_pane = new_department(workspace(&f, &d.lead), Path(f.company.id))
        .await
        .expect("a lead opens the create form")
        .0;
    assert!(
        new_pane.contains(&format!(r#"<option value="{unit}""#)),
        "{new_pane}"
    );
    assert!(!new_pane.contains(r#"<option value="">Company root</option>"#));
    let (status, _, html) = body(
        create_department(
            workspace(&f, &d.lead),
            Path(f.company.id),
            Form(child("Team")),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("Department created."), "{html}");
    let (_, _, refused) = body(
        create_department(
            workspace(&f, &d.sibling),
            Path(f.company.id),
            Form(child("Other")),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(!refused.contains("Department created."), "{refused}");
    let names: Vec<String> = f
        .departments()
        .list_departments(
            f.owner.id,
            f.company.id,
            crate::entities::department::ArchivedUnits::Include,
        )
        .await
        .unwrap()
        .into_iter()
        .map(|department| department.name)
        .collect();
    assert!(names.contains(&"Team".to_owned()) && !names.contains(&"Other".to_owned()));
    let principal = person(&f, &f.member).await;
    let (status, _, html) = body(
        add_member(
            workspace(&f, &d.lead),
            Path((f.company.id, unit)),
            Form(PrincipalFormData {
                principal_id: Some(principal.to_string()),
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{html}");
    denied(
        new_department(workspace(&f, &f.member), Path(f.company.id)).await,
        StatusCode::NOT_FOUND,
        &f.company.name,
    )
    .await;
}

fn models_form(provider: &str, models: &str, key: &str) -> DepartmentModelsForm {
    DepartmentModelsForm {
        default_model_provider: Some(0),
        connection_fields: [
            ("connection_0_provider", provider),
            ("connection_0_models", models),
            ("connection_0_api_key", key),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect(),
    }
}

/// Plan07 02A (B1-F1): a department's managers get its "Model connections" card and save it; a
/// refusal comes back inline on the card's section; a plain member gets no card and a not-found
/// for the write.
#[tokio::test]
async fn unit_model_default_department_card_saves_for_managers_only() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    crate::use_cases::company::CompanyPersistence::replace_model_connections_for_user(
        f.persistence.as_ref(),
        f.owner.id,
        f.company.id,
        vec![crate::use_cases::company::CompanyModelConnectionWrite {
            provider: "openai".into(),
            api_key: Some("root-key".into()),
            models: vec!["gpt-4o-mini".into()],
            is_default: true,
        }],
    )
    .await
    .unwrap();
    let sales = create(&f, "Sales", "sales").await;
    let member = person(&f, &f.member).await;
    f.departments()
        .add_member(f.owner.id, f.company.id, sales, PrincipalId::new(member))
        .await
        .unwrap();
    let shown = show_department(
        workspace(&f, &f.owner),
        Path((f.company.id, sales.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(shown.contains("id=\"department-models\""), "{shown}");
    let saved = save_models(
        workspace(&f, &f.owner),
        Path((f.company.id, sales.as_uuid())),
        Form(models_form("anthropic", "claude-sales", "sales-key")),
    )
    .await
    .unwrap();
    let (status, _, html) = body(saved).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Saved model connections."), "{html}");
    assert!(html.contains("claude-sales"), "{html}");
    // The root's provider is not Sales's: the refusal lands on the section, nothing changes.
    let refused = save_models(
        workspace(&f, &f.owner),
        Path((f.company.id, sales.as_uuid())),
        Form(models_form("openai", "gpt-x", "other-key")),
    )
    .await
    .unwrap();
    let (status, _, html) = body(refused).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        html.contains("Model connections not saved:") && html.contains("openai"),
        "{html}"
    );
    // A plain member sees the department without the card and cannot save it.
    let shown = show_department(
        workspace(&f, &f.member),
        Path((f.company.id, sales.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(!shown.contains("department-models"), "{shown}");
    let denied = save_models(
        workspace(&f, &f.member),
        Path((f.company.id, sales.as_uuid())),
        Form(models_form("groq", "llama", "member-key")),
    )
    .await;
    assert!(
        matches!(&denied, Err(AppError::NotFound(_))),
        "{:?}",
        denied.as_ref().map(|_| ())
    );
}

/// Plan07 02B.1/02C (B3): a department's managers get its "Spend caps" card, save USD caps and
/// clear them; a bad amount is refused inline; a plain member gets no card and a not-found.
#[tokio::test]
async fn unit_budget_usage_page_department_caps_card_for_managers_only() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let sales = create(&f, "Sales", "sales").await;
    let member = person(&f, &f.member).await;
    f.departments()
        .add_member(f.owner.id, f.company.id, sales, PrincipalId::new(member))
        .await
        .unwrap();
    let shown = show_department(
        workspace(&f, &f.owner),
        Path((f.company.id, sales.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(shown.contains("id=\"department-budgets\""), "{shown}");
    let caps = |day: &str, month: &str| DepartmentBudgetsForm {
        day_cap: day.into(),
        month_cap: month.into(),
        total_cap: None,
    };
    let (status, _, html) = body(
        save_budgets(
            workspace(&f, &f.owner),
            Path((f.company.id, sales.as_uuid())),
            Form(caps("12.5", "")),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Saved spend caps."), "{html}");
    assert!(html.contains("12.500000"), "{html}");
    let stored: Vec<(String, i64)> = sqlx::query_as(
        "SELECT period, cap_micros FROM unit_budgets WHERE company_id=$1 AND unit_id=$2",
    )
    .bind(f.company.id)
    .bind(sales.as_uuid())
    .fetch_all(f.persistence.pool())
    .await
    .unwrap();
    assert_eq!(stored, vec![("day".to_owned(), 12_500_000)]);
    let (_, _, html) = body(
        save_budgets(
            workspace(&f, &f.owner),
            Path((f.company.id, sales.as_uuid())),
            Form(caps("0", "")),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(html.contains("Spend caps not saved:"), "{html}");
    // A valid daily cap beside an invalid monthly one changes nothing (B3-F1).
    for month in ["abc", "0"] {
        let (_, _, html) = body(
            save_budgets(
                workspace(&f, &f.owner),
                Path((f.company.id, sales.as_uuid())),
                Form(caps("99", month)),
            )
            .await
            .unwrap(),
        )
        .await;
        assert!(html.contains("Spend caps not saved:"), "{html}");
        let kept: Vec<(String, i64)> = sqlx::query_as(
            "SELECT period, cap_micros FROM unit_budgets WHERE company_id=$1 AND unit_id=$2",
        )
        .bind(f.company.id)
        .bind(sales.as_uuid())
        .fetch_all(f.persistence.pool())
        .await
        .unwrap();
        assert_eq!(kept, vec![("day".to_owned(), 12_500_000)], "{month}");
    }
    save_budgets(
        workspace(&f, &f.owner),
        Path((f.company.id, sales.as_uuid())),
        Form(caps("", "")),
    )
    .await
    .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM unit_budgets WHERE company_id=$1")
        .bind(f.company.id)
        .fetch_one(f.persistence.pool())
        .await
        .unwrap();
    assert_eq!(left, 0, "blank clears");
    let shown = show_department(
        workspace(&f, &f.member),
        Path((f.company.id, sales.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(!shown.contains("department-budgets"));
    let denied = save_budgets(
        workspace(&f, &f.member),
        Path((f.company.id, sales.as_uuid())),
        Form(caps("1", "")),
    )
    .await;
    assert!(
        matches!(&denied, Err(AppError::NotFound(_))),
        "{:?}",
        denied.as_ref().map(|_| ())
    );
}

/// Plan 11 04B: a unit's own head sees a read-only Spend caps card (no edit form) and is refused
/// `save_budgets`, while its parent's head gets the form; for the root unit, a root lead gets a
/// read-only card and is refused while owner and root admin get the edit form.
#[tokio::test]
async fn unit_budget_authority_ui_hides_edit_form_and_menu_link_for_own_head_and_root_lead() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let root = DepartmentId::new(f.persistence.test_root_unit(f.company.id).await);
    let sales = create(&f, "Sales", "sales").await;
    let field = f
        .departments()
        .create_department(
            f.owner.id,
            f.company.id,
            crate::application::ports::department::DepartmentWrite {
                name: "Field".into(),
                slug: "field".into(),
                parent_id: Some(sales),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;

    let sales_lead_principal = person(&f, &f.member).await;
    f.departments()
        .assign_role(
            f.owner.id,
            f.company.id,
            sales,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: PrincipalId::new(sales_lead_principal),
                decider: false,
            },
        )
        .await
        .unwrap();

    // Sales lead on Sales (own unit): card shown read-only (no `<form`), POST refused.
    let own_html = show_department(
        workspace(&f, &f.member),
        Path((f.company.id, sales.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    let budgets_section = own_html
        .split("id=\"department-budgets\"")
        .nth(1)
        .expect("own head still reads the Spend caps card");
    let section_end = budgets_section
        .find("</section>")
        .unwrap_or(budgets_section.len());
    assert!(
        !budgets_section[..section_end].contains("<form"),
        "own head must not see a Spend caps edit form: {}",
        &budgets_section[..section_end]
    );
    let caps = || DepartmentBudgetsForm {
        day_cap: "10".into(),
        month_cap: "".into(),
        total_cap: None,
    };
    let own_save = save_budgets(
        workspace(&f, &f.member),
        Path((f.company.id, sales.as_uuid())),
        Form(caps()),
    )
    .await;
    assert!(matches!(&own_save, Err(AppError::NotFound(_))));

    // Sales lead on Field (child unit): parent manager gets the edit form and can save.
    let child_html = show_department(
        workspace(&f, &f.member),
        Path((f.company.id, field.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    let child_section = child_html
        .split("id=\"department-budgets\"")
        .nth(1)
        .expect("parent head sees child Spend caps card");
    let child_end = child_section
        .find("</section>")
        .unwrap_or(child_section.len());
    assert!(
        child_section[..child_end].contains("<form"),
        "parent head must see child Spend caps edit form"
    );
    let (status, _, saved_html) = body(
        save_budgets(
            workspace(&f, &f.member),
            Path((f.company.id, field.as_uuid())),
            Form(caps()),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(saved_html.contains("Saved spend caps."), "{saved_html}");

    // Root lead (non-admin) on Root: read-only card (no `<form`), POST refused; root admin gets form.
    let delegation = f.delegation().await;
    let root_lead_user = &delegation.lead;
    let root_lead_principal = person(&f, root_lead_user).await;
    f.departments()
        .assign_role(
            f.owner.id,
            f.company.id,
            root,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: PrincipalId::new(root_lead_principal),
                decider: false,
            },
        )
        .await
        .unwrap();
    let root_lead_html = show_department(
        workspace(&f, root_lead_user),
        Path((f.company.id, root.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    let root_section = root_lead_html
        .split("id=\"department-budgets\"")
        .nth(1)
        .expect("root lead still reads root Spend caps card");
    let root_end = root_section
        .find("</section>")
        .unwrap_or(root_section.len());
    assert!(
        !root_section[..root_end].contains("<form"),
        "root lead must not see root Spend caps edit form"
    );
    let root_lead_save = save_budgets(
        workspace(&f, root_lead_user),
        Path((f.company.id, root.as_uuid())),
        Form(caps()),
    )
    .await;
    assert!(matches!(&root_lead_save, Err(AppError::NotFound(_))));
    let root_admin_html = show_department(
        workspace(&f, &delegation.admin),
        Path((f.company.id, root.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    let admin_section = root_admin_html
        .split("id=\"department-budgets\"")
        .nth(1)
        .expect("root admin sees root Spend caps card");
    let admin_end = admin_section
        .find("</section>")
        .unwrap_or(admin_section.len());
    assert!(
        admin_section[..admin_end].contains("<form"),
        "root admin must see root Spend caps edit form"
    );
}

/// The department form's icon field: a known choice is written, a blank one leaves the default
/// or the stored choice, and anything else is refused before a write; a refused form keeps the
/// choice it was submitted with.
#[test]
fn department_workspace_icon_form_field_parses_known_choices_only() {
    let form = |icon: Option<&str>| DepartmentFormData {
        name: "Support".into(),
        icon: icon.map(str::to_owned),
        ..Default::default()
    };
    assert_eq!(
        form(Some("headset")).write().unwrap().icon,
        Some(DepartmentIcon::Headset)
    );
    assert_eq!(
        form(Some("gear")).edit().unwrap().icon,
        Some(DepartmentIcon::Gear)
    );
    assert_eq!(form(Some("")).write().unwrap().icon, None);
    assert_eq!(form(None).edit().unwrap().icon, None);
    for bad in ["svg", "<svg onload=x>", "Headset"] {
        assert!(matches!(
            form(Some(bad)).write(),
            Err(crate::app_error::AppError::BadRequest(_))
        ));
        assert!(form(Some(bad)).edit().is_err());
    }
    assert_eq!(form(Some("coins")).draft().icon, DepartmentIcon::Coins);
}
#[tokio::test]
async fn department_sponsor_ui_mutations_hide_unauthorized_and_foreign_units() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let mine = create(&f, "Sponsor routes", "sponsor-routes").await;
    let principal = person(&f, &f.owner).await;
    for user in [&f.member, &f.stranger] {
        denied(
            assign_sponsor(
                workspace(&f, user),
                Path((f.company.id, mine.as_uuid())),
                Form(SponsorForm {
                    principal_id: principal,
                    decider: Some(true),
                    successor: None,
                }),
            )
            .await,
            StatusCode::NOT_FOUND,
            &f.company.name,
        )
        .await;
        denied(
            set_escalation(
                workspace(&f, user),
                Path((f.company.id, mine.as_uuid())),
                Form(EscalationForm {
                    notify: "sponsor".into(),
                    hops: 2,
                }),
            )
            .await,
            StatusCode::NOT_FOUND,
            &f.company.name,
        )
        .await;
        denied(
            remove_sponsor(
                workspace(&f, user),
                Path((f.company.id, mine.as_uuid())),
                Form(SponsorForm {
                    principal_id: principal,
                    decider: None,
                    successor: None,
                }),
            )
            .await,
            StatusCode::NOT_FOUND,
            &f.company.name,
        )
        .await;
    }
    let foreign = f
        .departments()
        .create_department(
            f.stranger.id,
            f.foreign.id,
            DepartmentWrite {
                name: "Foreign sponsor unit".into(),
                slug: "foreign-sponsor-unit".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    denied(
        assign_sponsor(
            workspace(&f, &f.owner),
            Path((f.company.id, foreign.id.as_uuid())),
            Form(SponsorForm {
                principal_id: principal,
                decider: Some(true),
                successor: None,
            }),
        )
        .await,
        StatusCode::NOT_FOUND,
        &f.foreign.name,
    )
    .await;
    denied(
        set_escalation(
            workspace(&f, &f.owner),
            Path((f.company.id, foreign.id.as_uuid())),
            Form(EscalationForm {
                notify: "sponsor".into(),
                hops: 2,
            }),
        )
        .await,
        StatusCode::NOT_FOUND,
        &f.foreign.name,
    )
    .await;
    denied(
        remove_sponsor(
            workspace(&f, &f.owner),
            Path((f.company.id, foreign.id.as_uuid())),
            Form(SponsorForm {
                principal_id: principal,
                decider: None,
                successor: None,
            }),
        )
        .await,
        StatusCode::NOT_FOUND,
        &f.foreign.name,
    )
    .await;
}

/// Plan08 02E.1: the card's archive and restore round trip, the refusal landing on the card, and
/// the stranger's `404`.
#[tokio::test]
async fn unit_archive_ui_routes_archive_restore_and_refuse_on_the_card() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let unit = create(&f, "Paused", "paused").await;
    let ws = || workspace(&f, &f.owner);
    let path = || Path((company, unit.as_uuid()));
    let plain = || Form(ArchiveFormData::default());

    let (status, pushed, html) =
        body(archive_department(ws(), path(), plain()).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Department archived."), "{html}");
    assert!(html.contains(r#"id="department-archived-badge""#));
    assert!(html.contains(r#"id="department-restore""#));
    assert!(html.contains(r#"<details id="department-archived" class="mt-2" open>"#));
    assert_eq!(
        pushed.as_deref(),
        Some(
            format!("/ui/companies?company_id={company}&tab=departments&department_id={unit}")
                .as_str()
        )
    );
    // A second archive is refused on the card; nothing else on the page changes.
    let (status, _, html) = body(archive_department(ws(), path(), plain()).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    let card = &html[html.find(r#"id="department-lifecycle""#).unwrap()..];
    assert!(card.contains("Failed to archive department"), "{card}");

    let (status, _, html) = body(restore_department(ws(), path()).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Department restored."));
    assert!(html.contains(r#"id="department-archive""#));
    assert!(!html.contains("department-archived-badge"));

    for (user, hidden) in [
        (&f.member, f.company.name.as_str()),
        (&f.stranger, f.company.name.as_str()),
    ] {
        denied(
            archive_department(workspace(&f, user), path(), plain()).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
        denied(
            restore_department(workspace(&f, user), path()).await,
            StatusCode::NOT_FOUND,
            hidden,
        )
        .await;
    }
}

/// Plan08 03A: the form creates a goal with its target date and deciding sponsor, and an edit to
/// standing drops the date the form still shows.
#[tokio::test]
async fn goal_unit_form_creates_a_goal_and_edits_it_back_to_standing() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let ws = || workspace(&f, &f.owner);
    let company = f.company.id;
    let sponsor = person(&f, &f.owner).await;
    let created = create_department(
        ws(),
        Path(company),
        Form(DepartmentFormData {
            kind: Some("goal".into()),
            target_date: Some("2027-03-31".into()),
            sponsor: Some(sponsor.to_string()),
            ..form("Launch X", "launch-x")
        }),
    )
    .await
    .unwrap();
    let (status, _, html) = body(created).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    let goal = f
        .departments()
        .list_departments(
            f.owner.id,
            company,
            crate::entities::department::ArchivedUnits::Include,
        )
        .await
        .unwrap()
        .into_iter()
        .find(|department| department.slug.as_str() == "launch-x")
        .unwrap();
    assert_eq!(goal.kind, crate::entities::department::DepartmentKind::Goal);
    assert_eq!(goal.target_date.unwrap().to_string(), "2027-03-31");
    let roles: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT principal_id, decider FROM department_roles WHERE department_id = $1 AND role = 'sponsor'",
    )
    .bind(goal.id.as_uuid())
    .fetch_all(f.persistence.pool())
    .await
    .unwrap();
    assert_eq!(roles, vec![(sponsor, true)]);
    update_department(
        ws(),
        Path((company, goal.id.as_uuid())),
        Form(DepartmentFormData {
            kind: Some("standing".into()),
            target_date: Some("2027-03-31".into()),
            ..form("Launch X", "launch-x")
        }),
    )
    .await
    .unwrap();
    let stored = f
        .departments()
        .visible_department(f.owner.id, company, goal.id)
        .await
        .unwrap()
        .department;
    assert_eq!(
        (stored.kind, stored.target_date),
        (crate::entities::department::DepartmentKind::Standing, None)
    );
}

/// Plan08 03B.5 (08G-P03-B1-F1): a goal's run elsewhere that cancel-and-archive cannot reach is
/// described as such, not as too many runs here or below, and offers no cancel button.
#[test]
fn goal_unit_archive_refusal_names_runs_in_other_departments() {
    let (form, message) = open_work_refusal(1, 1, false);
    assert!(matches!(form, DepartmentForm::Archive));
    assert_eq!(
        message,
        "1 run or agent discussion is still open for this department or a goal in it, 1 in other departments that its own work did not start. Only those departments can end it; archive once they finish."
    );
    assert!(!message.contains("here or below"));
    let (form, message) = open_work_refusal(3, 2, false);
    assert!(matches!(form, DepartmentForm::Archive));
    assert!(message.starts_with(
        "3 runs or agent discussions are still open for this department or a goal in it, 2 in other departments"
    ));
    assert!(message.contains("can end them"));
    let (form, message) = open_work_refusal(2, 0, true);
    assert!(matches!(form, DepartmentForm::ArchiveOpenWork));
    assert_eq!(
        message,
        "2 runs or agent discussions are still open here or below. Cancel them to archive."
    );
    let (form, message) = open_work_refusal(65, 0, false);
    assert!(matches!(form, DepartmentForm::Archive));
    assert!(message.contains("more than can be cancelled at once"));
}

/// 03D.2: a goal's page carries its status card (the rollup by department, a link to its runs)
/// and its budgets card offers the goal's total cap; a standing department has neither, and its
/// form refuses a total cap.
#[tokio::test]
async fn goal_rollup_goal_card_renders() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let owner = person(&f, &f.owner).await;
    let goal = f
        .departments()
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: "Launch <X>".into(),
                slug: "launch".into(),
                goal: Some(crate::application::ports::department::GoalWrite {
                    target_date: None,
                    sponsors: vec![PrincipalId::new(owner)],
                }),
                ..DepartmentWrite::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let sales = create(&f, "Sales", "sales").await;
    let shown = show_department(
        workspace(&f, &f.owner),
        Path((f.company.id, goal.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(shown.contains("id=\"goal-status\""), "{shown}");
    assert!(shown.contains("Launch &lt;X&gt;"), "escaped");
    assert!(!shown.contains("Launch <X>"));
    assert!(
        shown.contains(&format!(
            "/ui/workflow-runs?company_id={}&amp;goal_id={}",
            f.company.id, goal
        )),
        "{shown}"
    );
    assert!(shown.contains("name=\"total_cap\""), "{shown}");
    let (status, _, html) = body(
        save_budgets(
            workspace(&f, &f.owner),
            Path((f.company.id, goal.as_uuid())),
            Form(DepartmentBudgetsForm {
                day_cap: String::new(),
                month_cap: String::new(),
                total_cap: Some("40".into()),
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Saved spend caps."), "{html}");
    let stored: Vec<(String, i64)> = sqlx::query_as(
        "SELECT period, cap_micros FROM unit_budgets WHERE company_id=$1 AND unit_id=$2",
    )
    .bind(f.company.id)
    .bind(goal.as_uuid())
    .fetch_all(f.persistence.pool())
    .await
    .unwrap();
    assert_eq!(stored, vec![("total".to_owned(), 40_000_000)]);
    let standing = show_department(
        workspace(&f, &f.owner),
        Path((f.company.id, sales.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(!standing.contains("id=\"goal-status\""));
    assert!(!standing.contains("name=\"total_cap\""));
    let (_, _, refused) = body(
        save_budgets(
            workspace(&f, &f.owner),
            Path((f.company.id, sales.as_uuid())),
            Form(DepartmentBudgetsForm {
                day_cap: String::new(),
                month_cap: String::new(),
                total_cap: Some("40".into()),
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(refused.contains("Spend caps not saved:"), "{refused}");
    assert!(refused.contains("budget.total_goal_only"), "{refused}");
}

/// Plan 11 D1.8: the unit's manager adds, changes and removes a request rule from the unit page;
/// a refusal (the unit itself) comes back on the pane; a plain member gets no card and a
/// not-found for both writes.
#[tokio::test]
async fn request_rule_unit_page_routes_set_change_and_remove() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let sales = create(&f, "Sales", "sales").await;
    let finance = create(&f, "Finance", "finance").await;
    let member = person(&f, &f.member).await;
    f.departments()
        .add_member(f.owner.id, f.company.id, finance, PrincipalId::new(member))
        .await
        .unwrap();
    let shown = show_department(
        workspace(&f, &f.owner),
        Path((f.company.id, finance.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(shown.contains("id=\"department-requests\""), "{shown}");
    let rule = |asking: DepartmentId, level: Option<i16>| RequestRuleForm {
        asking: asking.as_uuid(),
        max_level: level,
    };
    let stored = || async {
        sqlx::query_scalar::<_, i16>(
            "SELECT max_level::smallint FROM unit_request_rules WHERE company_id=$1 \
               AND asked_unit_id=$2 AND asking_unit_id=$3",
        )
        .bind(f.company.id)
        .bind(finance.as_uuid())
        .bind(sales.as_uuid())
        .fetch_optional(f.persistence.pool())
        .await
        .unwrap()
    };
    let (status, _, html) = body(
        save_request_rule(
            workspace(&f, &f.owner),
            Path((f.company.id, finance.as_uuid())),
            Form(rule(sales, Some(3))),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Saved request rule."), "{html}");
    assert_eq!(stored().await, Some(3));
    save_request_rule(
        workspace(&f, &f.owner),
        Path((f.company.id, finance.as_uuid())),
        Form(rule(sales, Some(5))),
    )
    .await
    .unwrap();
    assert_eq!(stored().await, Some(5), "saving again changes the level");
    for refused in [
        rule(finance, Some(1)),
        rule(sales, None),
        rule(sales, Some(10)),
    ] {
        let (_, _, html) = body(
            save_request_rule(
                workspace(&f, &f.owner),
                Path((f.company.id, finance.as_uuid())),
                Form(refused),
            )
            .await
            .unwrap(),
        )
        .await;
        assert!(html.contains("Request rule not saved:"), "{html}");
    }
    assert_eq!(stored().await, Some(5));
    for user in [&f.member, &f.stranger] {
        assert!(matches!(
            save_request_rule(
                workspace(&f, user),
                Path((f.company.id, finance.as_uuid())),
                Form(rule(sales, Some(0))),
            )
            .await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            remove_request_rule(
                workspace(&f, user),
                Path((f.company.id, finance.as_uuid())),
                Form(rule(sales, None)),
            )
            .await,
            Err(AppError::NotFound(_))
        ));
    }
    let member_view = show_department(
        workspace(&f, &f.member),
        Path((f.company.id, finance.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    assert!(!member_view.contains("department-requests"));
    let (_, _, html) = body(
        remove_request_rule(
            workspace(&f, &f.owner),
            Path((f.company.id, finance.as_uuid())),
            Form(rule(sales, None)),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(html.contains("Removed request rule."), "{html}");
    assert_eq!(stored().await, None);
}

/// Every section the Departments workspace's settings menus link to is rendered with its anchor.
/// The desks card has its own (`department-desks` names only a non-empty desk list).
#[tokio::test]
async fn department_workspace_settings_anchors_exist_on_the_departments_tab() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let sales = create(&f, "Sales", "sales").await;
    let shown = show_department(
        workspace(&f, &f.owner),
        Path((f.company.id, sales.as_uuid())),
    )
    .await
    .unwrap()
    .0;
    for anchor in [
        "department-edit",
        "department-members-card",
        "department-lead",
        "department-desks-card",
        "department-budgets",
    ] {
        assert!(
            shown.contains(&format!("id=\"{anchor}\"")),
            "#{anchor} in {shown}"
        );
    }
}
