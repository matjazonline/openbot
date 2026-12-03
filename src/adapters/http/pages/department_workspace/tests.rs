use super::*;

fn location(request: WorkspaceRequest) -> Location {
    Location {
        company: Uuid::nil(),
        request,
    }
}

/// The URL names only what differs from the defaults, so the same state always has one URL; a
/// selection, search and branch survive, and the first page drops the cursor.
#[test]
fn department_workspace_location_urls_are_canonical() {
    // The route's defaults: the Work tab and the view's page size.
    let map = location(WorkspaceRequest {
        tab: DepartmentTab::Work,
        page: PageInput::first(MAP_NODE_LIMIT),
        ..WorkspaceRequest::default()
    });
    assert_eq!(
        map.url(),
        "/ui/departments?company_id=00000000-0000-0000-0000-000000000000&view=map&window=today"
    );
    let selected = DepartmentId::new(Uuid::from_u128(7));
    let directory = location(WorkspaceRequest {
        view: DepartmentView::Directory,
        sort: DepartmentSort::Name,
        tab: DepartmentTab::Members,
        window: CompletionWindow::Week,
        q: "R&D ops".into(),
        selected: Some(selected),
        page: PageInput::first(20),
        ..WorkspaceRequest::default()
    });
    assert_eq!(
        directory.url(),
        format!(
            "/ui/departments?company_id={}&view=directory&window=week&sort=name&tab=members&q=R%26D+ops&department_id={selected}&limit=20",
            Uuid::nil()
        )
    );
    assert!(
        !directory.first_page().url().contains("limit="),
        "the first page has the view's default size"
    );
    assert_eq!(
        map.detail(selected, DepartmentTab::Work),
        format!(
            "/ui/departments/{selected}?company_id={}&tab=work&window=today",
            Uuid::nil()
        )
    );
}

/// Each stored choice draws its own picture.
#[test]
fn department_workspace_counts_agree_with_their_nouns() {
    assert_eq!(counted(0, "desk", "desks"), "0 desks");
    assert_eq!(counted(1, "desk", "desks"), "1 desk");
    assert_eq!(counted(1, "person", "people"), "1 person");
    assert_eq!(counted(2, "AI agent", "AI agents"), "2 AI agents");
}

#[test]
fn department_workspace_icons_are_distinct_per_choice() {
    let drawn: std::collections::HashSet<String> =
        DepartmentIcon::ALL.into_iter().map(glyph).collect();
    assert_eq!(drawn.len(), DepartmentIcon::ALL.len());
}

/// A read link works without script and reads into the region with it; its URL is escaped once.
#[test]
fn department_workspace_read_links_escape_their_url() {
    let link = read_link("/ui/departments?a=1&b=\"2\"", "<b>x</b>", "dw-tab", true);
    assert!(link.contains(r#"href="/ui/departments?a=1&amp;b=&quot;2&quot;""#));
    assert!(
        link.contains(r#"hx-get="/ui/departments?a=1&amp;b=&quot;2&quot;&amp;part=workspace""#)
    );
    assert!(link.contains(r#"aria-current="page""#));
}

/// Only a company administrator gets a link to a run's page; anyone else sees the run named, its
/// state and when it started (decision B2-b).
#[test]
fn department_workspace_run_rows_link_only_for_administrators() {
    let run = Uuid::from_u128(5);
    let started = chrono::DateTime::from_timestamp(0, 0).unwrap();
    let admin = inspector::run_row(
        Uuid::nil(),
        run,
        Some("Invoice <run>"),
        "running",
        started,
        true,
    );
    assert!(admin.contains(&format!(
        r#"href="/ui/workflow-runs?company_id={}&amp;run_id={run}""#,
        Uuid::nil()
    )));
    let lead = inspector::run_row(
        Uuid::nil(),
        run,
        Some("Invoice <run>"),
        "running",
        started,
        false,
    );
    assert!(!lead.contains("href="), "{lead}");
    assert!(lead.contains("Invoice &lt;run&gt;") && lead.contains(">running<"));
    let deleted = inspector::run_row(Uuid::nil(), run, None, "queued", started, false);
    assert!(deleted.contains("Deleted workflow"));
}

/// A run's owner is who is on it now: no agent is "Unassigned", several are "Multiple agents",
/// and the lead is never assumed.
#[test]
fn department_workspace_run_owner_names_the_agents_on_it() {
    assert_eq!(detail::owner(&[]), "Unassigned");
    assert_eq!(detail::owner(&["Ava".into()]), "AI · Ava");
    assert_eq!(
        detail::owner(&["Ava".into(), "Bo".into()]),
        "Multiple agents"
    );
}
