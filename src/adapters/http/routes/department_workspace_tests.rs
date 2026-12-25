//! `/ui/departments` (ui-department 02) through the real handler, URL parsing and database:
//! URL state, refusals, the restricted and empty states, the inspector's tabs, escaping, paging
//! and the settings menu's destinations. `department_workspace_`.
use super::super::authorization_test_support::Fixture;
use super::*;
use crate::{
    application::ports::department::DepartmentWrite,
    entities::department::{ArchivedUnits, Department},
};
use axum::http::StatusCode;

fn browser(f: &Fixture, user: &User) -> Browser {
    Browser {
        account: user.clone(),
        workspace: Arc::new(DepartmentWorkspace::new(
            f.departments(),
            Arc::new(
                crate::adapters::persistence::department::PostgresDepartments::new(
                    f.persistence.as_ref().clone(),
                    crate::adapters::persistence::test_support::provisioning_templates(),
                ),
            ),
            f.attention.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
            f.companies.clone(),
            f.persistence.clone(),
        )),
        companies: f.companies.clone(),
        learning: Some(Arc::new(
            crate::application::learning::LearningUseCases::new(f.persistence.clone()),
        )),
        config: f.config.clone(),
    }
}

struct Page {
    status: StatusCode,
    cache: Option<String>,
    body: String,
}

/// One GET of `/ui/departments?{query}` as `user`, parsed by the real `Query` extractor.
async fn get(f: &Fixture, user: &User, query: &str) -> Page {
    read(f, user, &format!("/ui/departments?{query}")).await
}

async fn read(f: &Fixture, user: &User, url: &str) -> Page {
    let (status, cache, body) = serve(browser(f, user), url).await;
    Page {
        status,
        cache,
        body,
    }
}

async fn root(f: &Fixture) -> Department {
    f.departments()
        .visible_departments(f.owner.id, f.company.id, ArchivedUnits::Exclude)
        .await
        .unwrap()
        .into_iter()
        .find(|department| department.is_root)
        .unwrap()
}

async fn create(f: &Fixture, name: &str, slug: &str, parent: DepartmentId) -> Department {
    f.departments()
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: name.into(),
                slug: slug.into(),
                parent_id: Some(parent),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
}

/// The default URL is the map with the root selected; a full page carries the shell and the rail
/// entry, a `part=workspace` read only the region, and neither may be cached.
#[tokio::test]
async fn department_workspace_map_is_the_default_view_with_the_root_selected() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let root = root(&f).await;
    let ops = create(&f, "Ops", "ops", root.id).await;
    let support = create(&f, "Support", "support", ops.id).await;

    let page = get(&f, &f.owner, &format!("company_id={}", f.company.id)).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert_eq!(page.cache.as_deref(), Some("private, no-store"));
    assert!(page.body.contains("<html"), "a full page has the shell");
    assert!(
        page.body.contains(&format!(
            r#"href="/ui/departments?company_id={}""#,
            f.company.id
        )),
        "rail entry"
    );
    assert!(page.body.contains(r#"id="department-workspace""#));
    assert!(page.body.contains("dw-map"), "the map is the default view");
    assert!(page.body.contains(&format!(
        r#"<article class="dw-company-node selected" data-dw-node="{}">"#,
        root.id
    )));
    assert!(
        page.body.contains(&format!(
            r#"data-dw-node="{}" data-dw-parent="{}""#,
            ops.id, root.id
        )),
        "parentage is the real edge"
    );
    assert!(page.body.contains(&format!(
        r#"data-dw-node="{}" data-dw-parent="{}""#,
        support.id, ops.id
    )));
    assert!(page.body.contains("Work on department desks"));
    assert!(
        page.body.contains("Company settings"),
        "the owner's root menu"
    );
    assert!(!page.body.contains("No child departments yet."));
    let cut = get(
        &f,
        &f.owner,
        &format!("company_id={}&limit=1", f.company.id),
    )
    .await;
    assert_eq!(cut.status, StatusCode::OK, "{}", cut.body);
    assert!(cut.body.contains("1 of 3 departments shown."));
    assert!(
        !cut.body.contains("No child departments yet."),
        "children on a later page are not an empty tree"
    );

    let part = get(
        &f,
        &f.owner,
        &format!(
            "company_id={}&view=directory&department_id={}&part=workspace",
            f.company.id, ops.id
        ),
    )
    .await;
    assert_eq!(part.status, StatusCode::OK, "{}", part.body);
    assert_eq!(part.cache.as_deref(), Some("private, no-store"));
    assert!(!part.body.contains("<html"), "a fragment has no shell");
    assert!(part.body.starts_with(r#"<main id="department-workspace""#));
    assert!(part.body.contains("dw-directory"));
    assert!(
        part.body.contains(&format!(
            r#"<tr data-dw-key="directory-{}" class="dw-depth-1 selected">"#,
            ops.id
        )),
        "the selection survives the view switch"
    );
    assert!(part.body.contains(&format!(
        "data-dw-current=\"/ui/departments?company_id={}&amp;view=directory&amp;window=today&amp;department_id={}\"",
        f.company.id, ops.id
    )));
}

/// Unknown parameters and values, another company's department and a company the reader is not
/// on the team of are refused before anything is rendered.
#[tokio::test]
async fn department_workspace_refuses_bad_urls_and_foreign_selections() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let foreign_root = f
        .departments()
        .visible_departments(f.stranger.id, f.foreign.id, ArchivedUnits::Exclude)
        .await
        .unwrap()
        .into_iter()
        .find(|department| department.is_root)
        .unwrap();
    let long = "x".repeat(201);
    for (query, status) in [
        (
            format!("company_id={company}&color=red"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&view=grid"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&tab=overview"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&window=year"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&sort=size"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&part=inspector"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&limit=0"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&limit=101"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&cursor=garbage"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&view=directory&q={long}"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("company_id={company}&department_id={}", foreign_root.id),
            StatusCode::NOT_FOUND,
        ),
        (
            format!("company_id={}", f.foreign.id),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let page = get(&f, &f.owner, &query).await;
        assert_eq!(page.status, status, "{query}: {}", page.body);
    }
    let stranger = get(&f, &f.stranger, &format!("company_id={company}")).await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
}

/// A plain member inspects no desk: no numbers anywhere, no settings menus, no attention sort, and
/// no "New department" under an empty root. The owner of the same company gets all of them.
#[tokio::test]
async fn department_workspace_member_sees_the_restricted_and_empty_states() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let member = get(&f, &f.member, &format!("company_id={company}")).await;
    assert_eq!(member.status, StatusCode::OK, "{}", member.body);
    assert!(member.body.contains("dw-restricted"));
    assert!(
        !member.body.contains("dw-summary"),
        "no numbers for a member"
    );
    assert!(!member.body.contains("popovertarget"), "no settings menu");
    assert!(member.body.contains("No child departments yet."));
    assert!(!member.body.contains("New department"));
    let directory = get(
        &f,
        &f.member,
        &format!("company_id={company}&view=directory"),
    )
    .await;
    assert!(!directory.body.contains(r#"value="attention""#));
    let sorted = get(
        &f,
        &f.member,
        &format!("company_id={company}&view=directory&sort=attention"),
    )
    .await;
    assert_eq!(sorted.status, StatusCode::BAD_REQUEST);

    let owner = get(&f, &f.owner, &format!("company_id={company}")).await;
    assert!(owner.body.contains("dw-summary"));
    assert!(owner.body.contains("No child departments yet."));
    assert!(owner.body.contains("New department"));
    let directory = get(
        &f,
        &f.owner,
        &format!("company_id={company}&view=directory"),
    )
    .await;
    assert!(directory.body.contains(r#"value="attention""#));
}

/// Names, charters and searches are escaped in text and in attributes.
#[tokio::test]
async fn department_workspace_escapes_names_charters_and_search() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let root = root(&f).await;
    // Built from parts: the source scan in `pages::tests` reads literal markup here as an emission.
    let (script, handler) = ("script", "onerror");
    let hostile = f
        .departments()
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: format!(r#"<{script}>alert("x")</{script}> 🚀 R&D"#),
                slug: "hostile".into(),
                charter: Some(format!(r#"<img src=x {handler}="boom">"#)),
                parent_id: Some(root.id),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let page = get(
        &f,
        &f.owner,
        &format!(
            "company_id={}&view=directory&q=%22%3E%3Cb%3E&department_id={}",
            f.company.id, hostile.id
        ),
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(!page.body.contains(&format!("<{script}>alert")));
    assert!(!page.body.contains("<img src=x"));
    assert!(!page.body.contains(r#""><b>"#));
    assert!(
        page.body
            .contains("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; 🚀 R&amp;D")
    );
    assert!(
        page.body
            .contains("&lt;img src=x onerror=&quot;boom&quot;&gt;")
    );
    assert!(page.body.contains(r#"value="&quot;&gt;&lt;b&gt;""#));
    assert!(
        page.body
            .contains("Selected department is outside this filter."),
        "the search matches nothing, so the selection is outside it"
    );
    assert!(page.body.contains("No departments match this search."));
}

/// The inspector's Members and Desks tabs show the bounded previews with real links, and its
/// Work tab the reader's view of current work; paging says what it cut and continues.
#[tokio::test]
async fn department_workspace_inspector_tabs_and_directory_paging() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let root = root(&f).await;
    for (name, slug) in [
        ("Alpha", "alpha"),
        ("Bravo", "bravo"),
        ("Charlie", "charlie"),
    ] {
        create(&f, name, slug, root.id).await;
    }
    let members = get(
        &f,
        &f.owner,
        &format!("company_id={company}&tab=members&department_id={}", root.id),
    )
    .await;
    assert_eq!(members.status, StatusCode::OK, "{}", members.body);
    assert!(members.body.contains("dw-member-list"));
    assert!(members.body.contains("Person"));
    assert!(members.body.contains(&format!(
        "/ui/departments/{}?company_id={company}&amp;tab=members&amp;window=today",
        root.id
    )));
    let desks = get(
        &f,
        &f.owner,
        &format!("company_id={company}&tab=desks&department_id={}", root.id),
    )
    .await;
    assert!(desks.body.contains("dw-desk-list"));
    assert!(desks.body.contains(&format!(
        "/ui?company_id={company}&amp;channel_id={}",
        f.channel
    )));
    let work = get(&f, &f.owner, &format!("company_id={company}")).await;
    assert!(work.body.contains("No current work."));
    let member_work = get(&f, &f.member, &format!("company_id={company}")).await;
    assert!(member_work.body.contains("dw-restricted"));

    let first = get(
        &f,
        &f.owner,
        &format!("company_id={company}&view=directory&sort=name&limit=2"),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert!(first.body.contains("2 of 4 departments shown."));
    let start = first.body.find("cursor=").expect("a next page");
    let cursor: String = first.body[start + 7..]
        .chars()
        .take_while(|c| *c != '&' && *c != '"')
        .collect();
    let second = get(
        &f,
        &f.owner,
        &format!("company_id={company}&view=directory&sort=name&limit=2&cursor={cursor}"),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    assert!(second.body.contains(">Charlie<"));
    assert!(!second.body.contains(">Alpha<"));
    let other_sort = get(
        &f,
        &f.owner,
        &format!("company_id={company}&view=directory&limit=2&cursor={cursor}"),
    )
    .await;
    assert_eq!(
        other_sort.status,
        StatusCode::BAD_REQUEST,
        "a cursor belongs to its sort"
    );
}

/// The owner's settings menu offers every entry, each on its anchor of the Departments tab
/// (`department_workspace_settings_anchors_exist_on_the_departments_tab` proves the anchors).
#[tokio::test]
async fn department_workspace_settings_menu_links_the_departments_tab_anchors() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let root = root(&f).await;
    let ops = create(&f, "Ops", "ops", root.id).await;
    let page = get(
        &f,
        &f.owner,
        &format!(
            "company_id={company}&view=directory&department_id={}",
            ops.id
        ),
    )
    .await;
    let base = format!(
        "/ui/companies?company_id={company}&amp;tab=departments&amp;department_id={}",
        ops.id
    );
    for anchor in [
        "department-edit",
        "department-members-card",
        "department-lead",
        "department-desks-card",
        "department-budgets",
    ] {
        assert!(
            page.body.contains(&format!("{base}#{anchor}")),
            "the owner's menu links {anchor}"
        );
    }
}

/// The labels of one department's settings menu in the directory, or `None` with no button.
fn menu(body: &str, department: DepartmentId) -> Option<Vec<String>> {
    let open = format!(r#"<nav class="dw-menu" id="dw-menu-directory-{department}""#);
    let start = body.find(&open)?;
    let nav = &body[start..start + body[start..].find("</nav>").unwrap()];
    Some(
        nav.split("</a>")
            .filter_map(|link| link.rsplit_once('>').map(|(_, label)| label.to_owned()))
            .filter(|label| !label.is_empty())
            .collect(),
    )
}

/// The summary says "you can inspect" exactly when the reader inspects fewer desks than the
/// visible departments own (`UI-DEP-WS2-B2-F2`), and each reader's settings menus hold what the
/// Administration table gives them: a child lead, a root lead, a root admin and the owner
/// (`UI-DEP-WS2-B2-F4`).
#[tokio::test]
async fn department_workspace_captions_and_menus_follow_each_reader() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let delegation = f.delegation().await;
    let root = root(&f).await;
    let managed = delegation.unit;
    let sub = create(&f, "Sub", "sub", managed).await.id;
    let member_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company)
    .bind(f.member.id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    f.departments()
        .assign_role(
            f.owner.id,
            company,
            root.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: crate::entities::department::DepartmentRole::Lead,
                principal: crate::entities::transport::PrincipalId::new(member_principal),
                decider: false,
            },
        )
        .await
        .unwrap();
    let directory = |user: &User| {
        let query = format!("company_id={company}&view=directory");
        let user = user.clone();
        let f = &f;
        async move { get(f, &user, &query).await.body }
    };
    let labels = |names: &[&str]| Some(names.iter().map(|name| name.to_string()).collect());

    // Members-only desks the admin holds no grant on narrow the admin's numbers, not the owner's.
    let owner = directory(&f.owner).await;
    assert!(owner.contains("Work on department desks"), "{owner}");
    let admin = directory(&delegation.admin).await;
    assert!(admin.contains("Work on desks you can inspect"));
    let lead = directory(&delegation.lead).await;
    assert!(lead.contains("Work on desks you can inspect"));

    assert_eq!(
        menu(&owner, root.id),
        labels(&[
            "Edit department",
            "Manage members",
            "Manage roles",
            "Configure desks",
            "Spend caps",
            "Company settings"
        ])
    );
    assert_eq!(
        menu(&admin, root.id),
        labels(&[
            "Edit department",
            "Manage members",
            "Configure desks",
            "Spend caps"
        ]),
        "a root admin manages the root; its roles and the company's settings are the owner's"
    );
    assert_eq!(
        menu(&admin, managed),
        labels(&[
            "Edit department",
            "Manage members",
            "Manage roles",
            "Configure desks",
            "Spend caps"
        ])
    );
    assert_eq!(
        menu(&lead, root.id),
        None,
        "the child lead manages nothing above"
    );
    assert_eq!(
        menu(&lead, managed),
        labels(&["Manage members", "Configure desks"]),
        "edit, roles and spend caps belong to the parent's manager (Plan 11 04B)"
    );
    assert_eq!(
        menu(&lead, sub),
        labels(&[
            "Edit department",
            "Manage members",
            "Manage roles",
            "Configure desks",
            "Spend caps"
        ])
    );
    let root_lead = directory(&f.member).await;
    assert_eq!(
        menu(&root_lead, root.id),
        labels(&["Edit department", "Configure desks"]),
        "root members are the company's team, root roles the owner's, and root spend caps company administration (Plan 11 04B)"
    );

    // With every desk public the admin inspects all of them; the lead still does not.
    sqlx::query("UPDATE channels SET access_mode = 'public' WHERE company_id = $1")
        .bind(company)
        .execute(f.persistence.pool())
        .await
        .unwrap();
    let admin = directory(&delegation.admin).await;
    assert!(admin.contains("Work on department desks"), "{admin}");
    let lead = directory(&delegation.lead).await;
    assert!(lead.contains("Work on desks you can inspect"));
}

/// One GET of `/ui/departments/{department}?{query}` as `user`.
async fn get_detail(f: &Fixture, user: &User, department: DepartmentId, query: &str) -> Page {
    read(f, user, &format!("/ui/departments/{department}?{query}")).await
}

/// Every tab loads directly from its URL; the breadcrumb goes back to the view and filters the
/// page came from; unknown tabs and filters, a mismatched `department_id`, another company's
/// department and a missing or foreign company are refused.
#[tokio::test]
async fn department_workspace_detail_tabs_load_directly_and_refuse_bad_urls() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let root = root(&f).await;
    let ops = create(&f, "Ops", "ops", root.id).await;
    let support = create(&f, "Support", "support", ops.id).await;
    for (tab, marker) in [
        ("overview", "dw-overview"),
        ("work", "dw-work-filters"),
        ("members", "Members · 0 AI agents · 0 people"),
        ("desks", "dw-desk-list"),
        ("activity", "Workflow activity"),
    ] {
        let page = get_detail(
            &f,
            &f.owner,
            support.id,
            &format!("company_id={company}&tab={tab}"),
        )
        .await;
        assert_eq!(page.status, StatusCode::OK, "{tab}: {}", page.body);
        assert_eq!(page.cache.as_deref(), Some("private, no-store"));
        assert!(page.body.contains("<html"), "{tab}");
        assert!(page.body.contains(r#"<h1 id="dw-detail-title""#), "{tab}");
        assert!(page.body.contains(marker), "{tab}: {marker}");
        assert!(
            page.body.contains(r#"aria-current="page">"#),
            "{tab}: the current tab is marked"
        );
        assert!(
            page.body.contains("Support work"),
            "{tab}: the summary is the department's"
        );
    }
    let part = get_detail(
        &f,
        &f.owner,
        support.id,
        &format!("company_id={company}&tab=work&filter=failed&view=directory&q=Sup&part=workspace"),
    )
    .await;
    assert_eq!(part.status, StatusCode::OK, "{}", part.body);
    assert!(part.body.starts_with(r#"<main id="department-workspace""#));
    assert!(part.body.contains(&format!(
        "href=\"/ui/departments?company_id={company}&amp;view=directory&amp;window=today&amp;q=Sup&amp;department_id={}\"",
        support.id
    )), "Back keeps the directory and its search: {}", part.body);
    assert!(part.body.contains("No runs in this view."));

    let foreign_root = f
        .departments()
        .visible_departments(f.stranger.id, f.foreign.id, ArchivedUnits::Exclude)
        .await
        .unwrap()
        .into_iter()
        .find(|department| department.is_root)
        .unwrap();
    for (department, query, status) in [
        (
            support.id,
            format!("company_id={company}&tab=history"),
            StatusCode::BAD_REQUEST,
        ),
        (
            support.id,
            format!("company_id={company}&tab=work&filter=paused"),
            StatusCode::BAD_REQUEST,
        ),
        (
            support.id,
            format!("company_id={company}&tab=members&filter=failed"),
            StatusCode::BAD_REQUEST,
        ),
        (
            support.id,
            format!("company_id={company}&department_id={}", ops.id),
            StatusCode::NOT_FOUND,
        ),
        (
            support.id,
            format!("company_id={company}&color=red"),
            StatusCode::BAD_REQUEST,
        ),
        (support.id, String::new(), StatusCode::BAD_REQUEST),
        (
            support.id,
            format!("company_id={}", f.foreign.id),
            StatusCode::NOT_FOUND,
        ),
        (
            foreign_root.id,
            format!("company_id={company}"),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let page = get_detail(&f, &f.owner, department, &query).await;
        assert_eq!(page.status, status, "{query}: {}", page.body);
    }
    let stranger = get_detail(
        &f,
        &f.stranger,
        support.id,
        &format!("company_id={company}"),
    )
    .await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);
    let workspace = get(&f, &f.owner, &format!("company_id={company}&filter=failed")).await;
    assert_eq!(
        workspace.status,
        StatusCode::BAD_REQUEST,
        "filters belong to the detail page"
    );
}

/// A plain member sees the department's people and desks but no work, activity, spend or
/// administration; the owner sees all of them. A hidden parent is never named, and the root says
/// it has none.
#[tokio::test]
async fn department_workspace_detail_member_restrictions_parents_spend_and_history() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let delegation = f.delegation().await;
    let root = root(&f).await;
    let hidden = create(&f, "Hidden", "hidden", root.id).await;
    let inner = create(&f, "Inner", "inner", hidden.id).await;
    let sibling: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company)
    .bind(delegation.sibling.id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    f.departments()
        .assign_role(
            f.owner.id,
            company,
            inner.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: crate::entities::department::DepartmentRole::Lead,
                principal: crate::entities::transport::PrincipalId::new(sibling),
                decider: false,
            },
        )
        .await
        .unwrap();

    let member = get_detail(&f, &f.member, root.id, &format!("company_id={company}")).await;
    assert_eq!(member.status, StatusCode::OK, "{}", member.body);
    assert!(member.body.contains("dw-restricted"));
    assert!(!member.body.contains("Needs attention"));
    assert!(
        !member.body.contains("Counted for this department"),
        "no spend for a member"
    );
    assert!(member.body.contains("None: this is the root department"));
    let activity = get_detail(
        &f,
        &f.member,
        root.id,
        &format!("company_id={company}&tab=activity"),
    )
    .await;
    assert!(activity.body.contains("dw-restricted"));
    assert!(!activity.body.contains("Recent administration"));
    let work = get_detail(
        &f,
        &f.member,
        root.id,
        &format!("company_id={company}&tab=work"),
    )
    .await;
    assert!(work.body.contains("dw-restricted"));
    assert!(
        !work.body.contains("dw-work-filters"),
        "no way into run views"
    );

    let owner = get_detail(&f, &f.owner, root.id, &format!("company_id={company}")).await;
    assert!(owner.body.contains("Needs attention"));
    assert!(
        owner
            .body
            .contains("Counted for this department and everything below it (UTC day / month).")
    );
    assert!(owner.body.contains("#department-budgets"));
    let history = get_detail(
        &f,
        &f.owner,
        root.id,
        &format!("company_id={company}&tab=activity"),
    )
    .await;
    assert!(history.body.contains("Recent administration"));
    assert!(
        history
            .body
            .contains("No workflow activity retained on these desks.")
    );

    // The lead of Inner manages it but cannot see Hidden above it.
    let lead = get_detail(
        &f,
        &delegation.sibling,
        inner.id,
        &format!("company_id={company}"),
    )
    .await;
    assert_eq!(lead.status, StatusCode::OK, "{}", lead.body);
    assert!(lead.body.contains("Parent unavailable"));
    assert!(
        !lead.body.contains(">Hidden<"),
        "the hidden parent is never named"
    );
    let hidden_page = get_detail(
        &f,
        &delegation.sibling,
        hidden.id,
        &format!("company_id={company}"),
    )
    .await;
    assert_eq!(hidden_page.status, StatusCode::NOT_FOUND);
}

/// UI-DEP-WS2-B3-F2: a department's four indicators open its Work tab on the list each counts, in
/// the same completion window, from the inspector and from the detail page; the company summary,
/// which no one list holds, links nowhere. Changing the period keeps the chosen Work filter.
#[tokio::test]
async fn department_workspace_indicators_open_the_list_they_count() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let root = root(&f).await;
    let ops = create(&f, "Ops", "ops", root.id).await;
    let destination = |filter: &str| {
        format!(
            "/ui/departments/{}?company_id={company}&tab=work&window=week&filter={filter}",
            ops.id
        )
    };
    let inspector = get(
        &f,
        &f.owner,
        &format!("company_id={company}&window=week&department_id={}", ops.id),
    )
    .await;
    let detail = get_detail(
        &f,
        &f.owner,
        ops.id,
        &format!("company_id={company}&tab=overview&window=week"),
    )
    .await;
    for (page, company_metrics) in [(&inspector, 4), (&detail, 0)] {
        assert_eq!(page.status, StatusCode::OK, "{}", page.body);
        let hrefs = attribute(&page.body, "href");
        for filter in ["running", "waiting", "attention", "succeeded"] {
            assert!(hrefs.contains(&destination(filter)), "{filter}: {hrefs:?}");
        }
        assert_eq!(page.body.matches(r#"<a class="dw-metric "#).count(), 4);
        assert_eq!(
            page.body.matches(r#"<div class="dw-metric "#).count(),
            company_metrics,
            "the company summary is not a link"
        );
        assert!(page.body.contains("Done in 7 days"));
    }
    let work = get_detail(
        &f,
        &f.owner,
        ops.id,
        &format!("company_id={company}&tab=work&filter=failed&window=week"),
    )
    .await;
    assert_eq!(work.status, StatusCode::OK, "{}", work.body);
    assert!(work.body.contains("Succeeded in 7 days"));
    let window_form = &work.body[work.body.find(r#"class="dw-window-form""#).unwrap()..];
    let window_form = &window_form[..window_form.find("</form>").unwrap()];
    assert!(
        window_form.contains(r#"<input type="hidden" name="filter" value="failed">"#),
        "the completion period keeps the filter: {window_form}"
    );
}

/// The Desks tab lists every owned desk with its address and own-desk marker; only readable desks
/// open, and the department's manager gets Configure even where they cannot read the desk.
#[tokio::test]
async fn department_workspace_detail_desks_open_only_where_readable_and_configure_for_managers() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let company = f.company.id;
    let delegation = f.delegation().await;
    let page = get_detail(
        &f,
        &delegation.admin,
        delegation.unit,
        &format!("company_id={company}&tab=desks"),
    )
    .await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("Department desk"));
    assert!(page.body.contains("Managed desk"));
    let identity = &page.body[..page.body.find(r#"<div class="dw-controls">"#).unwrap()];
    assert!(
        identity.ends_with("<span>0 AI agents · 0 people · 2 desks</span></div></div></div>"),
        "{}",
        &identity[identity.len() - 120..]
    );
    // The admin holds no grant on the members-only desk: no open link, but Configure.
    assert!(!page.body.contains(&format!(
        "/ui?company_id={company}&amp;channel_id={}",
        delegation.desk
    )));
    assert!(page.body.contains(&format!(
        "/ui/channels?company_id={company}&amp;channel_id={}",
        delegation.desk
    )));
    let member = get_detail(
        &f,
        &f.member,
        root(&f).await.id,
        &format!("company_id={company}&tab=desks"),
    )
    .await;
    assert!(
        !member.body.contains("Configure<span"),
        "a member configures nothing"
    );
}

/// Exports real server-rendered pages for `scripts/tests/departments-browser.mjs`: every page the
/// suite reads, through this handler and database, into `$DEPARTMENT_BROWSER_FIXTURES`, with a
/// `manifest.json` from URL to file and `ids.json` naming the fixture's departments. Run by
/// `check_browser_fixtures` in `scripts/check-support.sh` and by CI, before
/// `scripts/tests/departments-browser.mjs`.
#[tokio::test]
#[ignore = "exports browser fixtures; run by check_browser_fixtures before departments-browser.mjs"]
async fn department_workspace_export_browser_fixtures() {
    let folder = std::path::PathBuf::from(
        std::env::var("DEPARTMENT_BROWSER_FIXTURES")
            .expect("DEPARTMENT_BROWSER_FIXTURES names the export folder"),
    );
    let f = Fixture::new()
        .await
        .expect("TEST_DATABASE_URL names the database the fixtures are read from");
    std::fs::create_dir_all(&folder).unwrap();
    let name = |company: Uuid, name: &'static str| {
        let pool = f.persistence.pool().clone();
        async move {
            sqlx::query("UPDATE companies SET name = $2 WHERE id = $1")
                .bind(company)
                .bind(name)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    name(f.company.id, "Acme").await;
    let other =
        super::super::authorization_test_support::create_company(&f.persistence, &f.owner).await;
    name(other.id, "Globex").await;
    let root = root(&f).await;
    let ops = create(&f, "Operations", "operations", root.id).await;
    let support = create(&f, "Support", "support", ops.id).await;
    let billing = create(&f, "Billing team", "billing", support.id).await;
    let sales = create(&f, "Sales", "sales", root.id).await;
    let company = f.company.id;
    let mut seeds = vec![
        format!("company_id={company}"),
        format!(
            "company_id={company}&window=week&department_id={}",
            support.id
        ),
        format!(
            "company_id={company}&view=directory&limit=2&department_id={}",
            support.id
        ),
        format!(
            "company_id={company}&view=directory&sort=name&department_id={}",
            support.id
        ),
        format!("company_id={}", other.id),
    ];
    // The browser can submit any prefix of Sup when the debounce expires between keys.
    for query in ["S", "Su", "Sup", "zzz"] {
        seeds.push(format!(
            "company_id={company}&view=directory&q={query}&department_id={}",
            support.id
        ));
    }
    for department in [&root, &ops, &support, &billing, &sales] {
        for view in ["map", "directory", "building"] {
            seeds.push(format!(
                "company_id={company}&view={view}&department_id={}",
                department.id
            ));
        }
    }
    seeds.push(format!("company_id={company}&view=building&floor=0"));
    seeds.push(format!("company_id={company}&view=building&floor=1"));

    // Tower company for multi-floor Building view tests: 9 offices (2 office floors), 1 agent on
    // 2 desks (1 agent, 2 seats), and a restricted viewer with an unreadable desk.
    let tower =
        super::super::authorization_test_support::create_company(&f.persistence, &f.owner).await;
    name(tower.id, "Tower Corp").await;
    let tower_root = f
        .departments()
        .visible_departments(f.owner.id, tower.id, ArchivedUnits::Exclude)
        .await
        .unwrap()
        .into_iter()
        .find(|d| d.is_root)
        .unwrap();
    let mut tower_offices = Vec::new();
    for i in 1..=9 {
        let unit = f
            .departments()
            .create_department(
                f.owner.id,
                tower.id,
                DepartmentWrite {
                    name: format!("Suite {i}"),
                    slug: format!("suite-{i}"),
                    parent_id: Some(tower_root.id),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        tower_offices.push(unit);
    }
    let suite1 = &tower_offices[0];
    let suite2 = &tower_offices[1];
    let suite9 = &tower_offices[8];
    let suite1_child = f
        .departments()
        .create_department(
            f.owner.id,
            tower.id,
            DepartmentWrite {
                name: "Suite 1 Deep".into(),
                slug: "suite-1-deep".into(),
                parent_id: Some(suite1.id),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let suite1_grandchild = f
        .departments()
        .create_department(
            f.owner.id,
            tower.id,
            DepartmentWrite {
                name: "Suite 1 Restricted".into(),
                slug: "suite-1-restricted".into(),
                parent_id: Some(suite1_child.id),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();

    // Seed one agent bound to both Suite 1's desk and Suite 2's desk (1 agent, 2 seats).
    let shared_agent = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agents (id, company_id, name, slug, created_by) \
         VALUES ($1, $2, 'Courier Bot', 'courier-bot', $3)",
    )
    .bind(shared_agent)
    .bind(tower.id)
    .bind(serde_json::json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .execute(f.persistence.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO principals (id, company_id, kind, agent_id, display_label) \
         VALUES ($1, $2, 'agent', $3, 'Courier Bot')",
    )
    .bind(Uuid::new_v4())
    .bind(tower.id)
    .bind(shared_agent)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    let tower_wf = Uuid::new_v4();
    let tower_ver = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_definitions \
             (company_id, id, managing_department_id, revision, title, description, source) \
         VALUES ($1, $2, $3, 1, 'Desk Flow', '', '{\"version\":\"1\",\"steps\":{}}')",
    )
    .bind(tower.id)
    .bind(tower_wf)
    .bind(tower_root.id.as_uuid())
    .execute(f.persistence.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_versions \
             (company_id, workflow_id, id, draft_revision, command_key, actor_id, title, \
              description, source, bundle, content_hash, agent_ids, max_context_bytes, google_tools) \
         VALUES ($1, $2, $3, 1, 'tower-v1', $4, 'Desk Flow', '', '{}', '\\x00'::bytea, $5, $6, 65536, '[]'::jsonb)",
    )
    .bind(tower.id)
    .bind(tower_wf)
    .bind(tower_ver)
    .bind(f.owner.id)
    .bind("0".repeat(64))
    .bind(&[shared_agent][..])
    .execute(f.persistence.pool())
    .await
    .unwrap();
    let desk_of = |dept: DepartmentId| {
        let depts = f.departments();
        let owner_id = f.owner.id;
        let cid = tower.id;
        async move {
            depts
                .department_view(owner_id, cid, dept)
                .await
                .unwrap()
                .desks
                .into_iter()
                .find(|d| d.own)
                .unwrap()
                .id
        }
    };
    let suite1_desk = desk_of(suite1.id).await;
    let suite2_desk = desk_of(suite2.id).await;
    let restricted_desk = desk_of(suite1_grandchild.id).await;
    for desk_id in [suite1_desk, suite2_desk] {
        let bid = Uuid::new_v4();
        let mut tx = f.persistence.pool().begin().await.unwrap();
        sqlx::query(
            "INSERT INTO workflow_bindings \
                 (company_id, id, state_revision, configuration_revision, active, channel_id, activated_at) \
             VALUES ($1, $2, 1, 1, true, $3, now())",
        )
        .bind(tower.id)
        .bind(bid)
        .bind(desk_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO workflow_binding_revisions \
                 (company_id, binding_id, revision, version_id, params, resources, actor_id, run_as_user_id) \
             VALUES ($1, $2, 1, $3, '{}'::jsonb, '{}'::jsonb, $4, $4)",
        )
        .bind(tower.id)
        .bind(bid)
        .bind(tower_ver)
        .bind(f.owner.id)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    // Add `f.member` to `tower` as lead of Suite 1 (manages Suite 1, Deep, Restricted; reads Suite 1 & Deep desks, NOT Restricted desk!).
    let (tower_lead_user, tower_lead_principal) =
        crate::adapters::persistence::test_support::company_person(
            &f.persistence,
            tower.id,
            crate::entities::company_member::CompanyAccessRole::Member,
        )
        .await;
    f.departments()
        .assign_role(
            f.owner.id,
            tower.id,
            suite1.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: crate::entities::department::DepartmentRole::Lead,
                principal: tower_lead_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    let tower_lead_account =
        crate::use_cases::user::UserPersistence::get_by_id(f.persistence.as_ref(), tower_lead_user)
            .await
            .unwrap()
            .unwrap();

    for floor in [0, 1, 2] {
        seeds.push(format!(
            "company_id={}&view=building&floor={floor}",
            tower.id
        ));
    }
    seeds.push(format!("company_id={}&view=building", tower.id));
    seeds.push(format!(
        "company_id={}&view=building&department_id={}",
        tower.id, suite1.id
    ));
    seeds.push(format!(
        "company_id={}&view=building&department_id={}",
        tower.id, suite2.id
    ));
    seeds.push(format!(
        "company_id={}&view=building&department_id={}",
        tower.id, suite9.id
    ));
    seeds.push(format!("company_id={}&view=map", tower.id));
    let mut seeds: Vec<String> = seeds
        .into_iter()
        .map(|query| format!("/ui/departments?{query}"))
        .collect();
    // Support's page from the map and from the directory, every tab and two Work filters.
    for back in ["", "&view=directory"] {
        for tab in ["overview", "work", "members", "desks", "activity"] {
            seeds.push(format!(
                "/ui/departments/{}?company_id={company}&tab={tab}&window=today{back}",
                support.id
            ));
        }
        for filter in ["attention", "failed"] {
            seeds.push(format!(
                "/ui/departments/{}?company_id={company}&tab=work&window=today&filter={filter}{back}",
                support.id
            ));
        }
    }
    // One hop of every read link from each seed: selections, tabs, views and pages.
    let mut queue: std::collections::VecDeque<(String, usize)> =
        seeds.into_iter().map(|seed| (seed, 0)).collect();
    let mut seen = std::collections::HashSet::new();
    let mut manifest = Vec::new();
    while let Some((url, depth)) = queue.pop_front() {
        if !seen.insert(url.clone()) || seen.len() > 600 {
            continue;
        }
        let (path, query) = url.split_once('?').unwrap();
        let page = match path.strip_prefix("/ui/departments/") {
            Some(id) => {
                let id = DepartmentId::new(id.parse().unwrap());
                get_detail(&f, &f.owner, id, query).await
            }
            None => get(&f, &f.owner, query).await,
        };
        assert_eq!(page.status, StatusCode::OK, "{url}: {}", page.body);
        let file = format!("page-{}.html", manifest.len());
        std::fs::write(folder.join(&file), &page.body).unwrap();
        manifest.push(serde_json::json!({"url": url, "file": file}));
        let current = attribute(&page.body, "data-dw-current").into_iter().next();
        if let Some(current) = current {
            manifest.push(serde_json::json!({"url": current, "file": file}));
        }
        if depth == 0 {
            for link in attribute(&page.body, "data-dw-url") {
                if link.starts_with("/ui/departments") {
                    queue.push_back((link, depth + 1));
                }
            }
        }
    }
    let member = get(&f, &f.member, &format!("company_id={company}")).await;
    std::fs::write(folder.join("member.html"), member.body).unwrap();
    let member_building = get(
        &f,
        &f.member,
        &format!("company_id={company}&view=building&floor=1"),
    )
    .await;
    assert_eq!(member_building.status, StatusCode::OK);
    std::fs::write(folder.join("member-building.html"), member_building.body).unwrap();
    let tower_restricted = get(
        &f,
        &tower_lead_account,
        &format!("company_id={}&view=building&floor=1", tower.id),
    )
    .await;
    assert_eq!(tower_restricted.status, StatusCode::OK);
    std::fs::write(folder.join("tower-restricted.html"), &tower_restricted.body).unwrap();
    // `plan/building-3d/05` K-2: the structure key the server computes for documents the browser
    // holds, one with every kind of presence (an inspected desk, an unreadable desk, floors with
    // and without counts) and the owner's, so `building-view.js` `structureKey` can be held to the
    // same bytes. Written by hand: a `serde_json::Value` would sort the projection's keys.
    let owner_building = get(
        &f,
        &f.owner,
        &format!("company_id={}&view=building&floor=1", tower.id),
    )
    .await;
    assert_eq!(owner_building.status, StatusCode::OK);
    let embedded = |body: &str| {
        let start = body
            .find(r#"id="dw-building-data">"#)
            .map(|at| at + r#"id="dw-building-data">"#.len())
            .expect("the Building page embeds its document");
        let end = start + body[start..].find("</script>").unwrap();
        serde_json::from_str(&body[start..end]).unwrap()
    };
    // The two pages carry no work; the K-1 document carries every work value (an active seat,
    // origin desks, non-zero counts), so each passes through both reductions.
    let cases: Vec<String> = [
        ("restricted lead", embedded(&tower_restricted.body)),
        ("owner", embedded(&owner_building.body)),
        (
            "every work value",
            crate::application::department_workspace::building_tests::keyed_projection(),
        ),
    ]
    .into_iter()
    .map(|(name, projection)| {
        let key = serde_json::to_string(&crate::application::department_workspace::structure_key(
            &projection,
        ))
        .unwrap();
        format!(
            r#"{{"name":{},"projection":{},"key":{}}}"#,
            serde_json::to_string(name).unwrap(),
            serde_json::to_string(&projection).unwrap(),
            serde_json::to_string(&key).unwrap(),
        )
    })
    .collect();
    std::fs::write(
        folder.join("building-structure-key.json"),
        format!("[{}]", cases.join(",")),
    )
    .unwrap();
    std::fs::write(
        folder.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(
        folder.join("ids.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "company": company,
            "other": other.id,
            "root": root.id,
            "operations": ops.id,
            "support": support.id,
            "billing": billing.id,
            "sales": sales.id,
            "tower": tower.id,
            "tower_suite1": suite1.id,
            "tower_suite1_deep": suite1_child.id,
            "tower_suite1_restricted": suite1_grandchild.id,
            "tower_suite2": suite2.id,
            "tower_suite9": suite9.id,
            "tower_suite1_desk": suite1_desk,
            "tower_suite2_desk": suite2_desk,
            "tower_restricted_desk": restricted_desk,
            "tower_shared_agent": shared_agent,
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(folder.join("app.js"), pages::application_javascript()).unwrap();
    std::fs::write(folder.join("theme-init.js"), pages::theme_init_javascript()).unwrap();
}

/// Every value of `name="…"` in `html`, unescaped.
fn attribute(html: &str, name: &str) -> Vec<String> {
    let marker = format!(r#"{name}=""#);
    html.match_indices(&marker)
        .map(|(at, _)| {
            let start = at + marker.len();
            let end = start + html[start..].find('"').unwrap();
            html[start..end]
                .replace("&quot;", "\"")
                .replace("&amp;", "&")
        })
        .collect()
}

#[tokio::test]
async fn department_workspace_building_route_floor_state_selection_and_json_contract() {
    let f = Fixture::new().await.unwrap();
    let company = f.company.id;
    let departments = f.departments();
    let root = departments
        .visible_departments(f.owner.id, company, ArchivedUnits::Exclude)
        .await
        .unwrap()
        .into_iter()
        .find(|d| d.is_root)
        .unwrap();

    // Create 9 child departments so the 9th opens floor 2.
    let mut created = Vec::new();
    for i in 1..=9 {
        let unit = departments
            .create_department(
                f.owner.id,
                company,
                DepartmentWrite {
                    name: format!("Office {i}"),
                    slug: format!("office-{i}"),
                    parent_id: Some(root.id),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        created.push(unit);
    }
    let ninth = &created[8];

    // Default building load opens floor 1 with non-executable JSON data block.
    let page1 = get(&f, &f.owner, &format!("company_id={company}&view=building")).await;
    assert_eq!(page1.status, StatusCode::OK);
    assert_eq!(page1.cache.as_deref(), Some("private, no-store"));
    assert!(page1.body.contains(r#"data-dw-floor="1""#));
    let json_start = page1
        .body
        .find(r#"<script type="application/json" id="dw-building-data">"#)
        .expect("non-executable JSON data block");
    let after_tag = &page1.body
        [json_start + r#"<script type="application/json" id="dw-building-data">"#.len()..];
    let json_end = after_tag.find("</script>").unwrap();
    let raw_json = &after_tag[..json_end];
    let doc: BuildingProjection = serde_json::from_str(raw_json).expect("valid building JSON");
    assert_eq!(doc.building.floor_count, 3);
    assert_eq!(doc.floor.index, 1);
    assert_eq!(doc.floor.units.len(), 8);
    assert!(
        !raw_json.contains('<') && !raw_json.contains('#'),
        "no HTML or CSS colours in JSON"
    );

    // Explicit floor=0 opens lobby; floor=2 opens the second office floor.
    let lobby = get(
        &f,
        &f.owner,
        &format!("company_id={company}&view=building&floor=0"),
    )
    .await;
    assert_eq!(lobby.status, StatusCode::OK);
    assert!(lobby.body.contains(r#"data-dw-floor="0""#));

    // Selecting a department on floor 2 while URL says floor=1 opens floor 2.
    let jump = get(
        &f,
        &f.owner,
        &format!(
            "company_id={company}&view=building&floor=1&department_id={}",
            ninth.id
        ),
    )
    .await;
    assert_eq!(jump.status, StatusCode::OK);
    assert!(jump.body.contains(r#"data-dw-floor="2""#));
    assert!(
        attribute(&jump.body, "data-dw-current")
            .iter()
            .any(|u| u.contains("floor=2")),
        "canonical current URL reflects resolved floor=2"
    );

    // `floor` parameter on Map view is refused.
    let bad = get(
        &f,
        &f.owner,
        &format!("company_id={company}&view=map&floor=1"),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    // Foreign company_id and foreign department_id on Building view are refused with 404.
    let foreign_company = get(
        &f,
        &f.owner,
        &format!("company_id={}&view=building", Uuid::new_v4()),
    )
    .await;
    assert_eq!(foreign_company.status, StatusCode::NOT_FOUND);
    let foreign_dept = get(
        &f,
        &f.owner,
        &format!(
            "company_id={company}&view=building&department_id={}",
            Uuid::new_v4()
        ),
    )
    .await;
    assert_eq!(foreign_dept.status, StatusCode::NOT_FOUND);

    // Archived department selected in Building view: renders 200 without bogus filter notice,
    // without broken `/ui/departments/{archived}` detail links, without exposing user emails,
    // and with Map/Directory tab links that drop the archived selection so switching never 404s.
    let archived = &created[0];
    departments
        .archive_department(
            f.owner.id,
            company,
            archived.id,
            crate::application::ports::department::OpenWork::Refuse,
        )
        .await
        .unwrap();
    let archived_page = get(
        &f,
        &f.owner,
        &format!(
            "company_id={company}&view=building&department_id={}",
            archived.id
        ),
    )
    .await;
    assert_eq!(archived_page.status, StatusCode::OK);
    assert!(!archived_page.body.contains("outside this filter"));
    assert!(
        !archived_page
            .body
            .contains(&format!("/ui/departments/{}", archived.id)),
        "archived inspector must not emit 404 detail links"
    );
    assert!(
        !archived_page.body.contains(f.owner.email.as_str())
            || !archived_page.body[archived_page.body.find(r#"id="dw-building-data""#).unwrap()..]
                .contains(f.owner.email.as_str()),
        "building JSON data block must not expose user emails"
    );
    let map_tab = attribute(&archived_page.body, "data-dw-url")
        .into_iter()
        .find(|u| u.contains("view=map"))
        .expect("Map tab URL");
    assert!(
        !map_tab.contains(&archived.id.to_string()),
        "Map tab drops archived selection: {map_tab}"
    );
    let map_switch = read(&f, &f.owner, &map_tab).await;
    assert_eq!(map_switch.status, StatusCode::OK);
}
