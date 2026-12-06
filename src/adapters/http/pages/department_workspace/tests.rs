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

#[test]
fn department_workspace_building_url_and_json_block_contract() {
    let selected = DepartmentId::new(Uuid::from_u128(9));
    let building = location(WorkspaceRequest {
        view: DepartmentView::Building,
        tab: DepartmentTab::Work,
        floor: Some(2),
        selected: Some(selected),
        page: PageInput::first(MAP_NODE_LIMIT),
        ..WorkspaceRequest::default()
    });
    assert_eq!(
        building.url(),
        format!(
            "/ui/departments?company_id={}&view=building&window=today&department_id={selected}&floor=2",
            Uuid::nil()
        )
    );
    assert_eq!(
        building.detail(selected, DepartmentTab::Desks),
        format!(
            "/ui/departments/{selected}?company_id={}&tab=desks&window=today&view=building&floor=2",
            Uuid::nil()
        )
    );

    let projection = BuildingProjection {
        building: BuildingSummary {
            floor_count: 2,
            offices: 2,
            agents: 1,
            seats: 2,
            people: 1,
            open_work: Some(0),
            working_agents: Some(0),
            floors: vec![
                FloorSummary {
                    index: 0,
                    kind: FloorKind::Lobby,
                    name: "Acme".into(),
                    offices: 1,
                    agents: 0,
                    seats: 0,
                    people: 0,
                    open_work: None,
                    working_agents: None,
                },
                FloorSummary {
                    index: 1,
                    kind: FloorKind::Offices,
                    name: "</script><img src=x>".into(),
                    offices: 1,
                    agents: 1,
                    seats: 2,
                    people: 1,
                    open_work: Some(0),
                    working_agents: Some(0),
                },
            ],
        },
        floor: FloorProjection {
            index: 1,
            kind: FloorKind::Offices,
            name: "</script><img src=x>".into(),
            offices: 1,
            agents: 1,
            seats: 2,
            people: 1,
            open_work: Some(0),
            working_agents: Some(0),
            units: Vec::new(),
        },
    };
    let encoded = building::encode_building_json(&projection);
    assert!(
        !encoded.contains("</script>") && !encoded.contains('<') && !encoded.contains('>'),
        "inline JSON must escape HTML angle brackets: {encoded}"
    );
    let decoded: BuildingProjection = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, projection);
}

#[test]
fn department_workspace_building_list_fallback_renders_readable_unreadable_and_extra_desks() {
    let company = Uuid::from_u128(10);
    let dept_id = DepartmentId::new(Uuid::from_u128(11));
    let readable_desk = Uuid::from_u128(12);
    let unreadable_desk = Uuid::from_u128(13);
    let agent_id = Uuid::from_u128(14);
    let projection = BuildingProjection {
        building: BuildingSummary {
            floor_count: 2,
            offices: 2,
            agents: 1,
            seats: 2,
            people: 1,
            open_work: Some(2),
            working_agents: Some(1),
            floors: vec![
                FloorSummary {
                    index: 0,
                    kind: FloorKind::Lobby,
                    name: "Acme".into(),
                    offices: 1,
                    agents: 0,
                    seats: 0,
                    people: 0,
                    open_work: None,
                    working_agents: None,
                },
                FloorSummary {
                    index: 1,
                    kind: FloorKind::Offices,
                    name: "Ops".into(),
                    offices: 1,
                    agents: 1,
                    seats: 2,
                    people: 1,
                    open_work: Some(2),
                    working_agents: Some(1),
                },
            ],
        },
        floor: FloorProjection {
            index: 1,
            kind: FloorKind::Offices,
            name: "Ops".into(),
            offices: 1,
            agents: 1,
            seats: 2,
            people: 1,
            open_work: Some(2),
            working_agents: Some(1),
            units: vec![OfficeProjection {
                id: dept_id,
                name: "Operations".into(),
                kind: crate::entities::department::DepartmentKind::Standing,
                target_date: None,
                icon: DepartmentIcon::Team,
                archived: false,
                inspects: true,
                top_level_id: dept_id,
                side: HallwaySide::North,
                slot: 0,
                decoration: OfficeDecoration {
                    plant: PlantVariant::Ficus,
                    artwork: ArtworkVariant::Landscape,
                },
                lead: None,
                props: OfficeProps {
                    knowledge: true,
                    connections: false,
                    skills: true,
                },
                people: Vec::new(),
                desks: vec![
                    OfficeDesk {
                        id: readable_desk,
                        name: "Intake".into(),
                        slug: "intake".into(),
                        readable: true,
                        slot: 0,
                        seats: vec![DeskSeat {
                            agent_id,
                            principal_id: crate::entities::transport::PrincipalId::new(
                                Uuid::from_u128(15),
                            ),
                            name: "Triage Bot".into(),
                            detail: "triage-bot".into(),
                            avatar: None,
                            slot: 0,
                            active: Some(true),
                        }],
                        extra_seats: 2,
                        work: Some(DeskWork {
                            working: 1,
                            open_total: 1,
                            ..DeskWork::default()
                        }),
                    },
                    OfficeDesk {
                        id: unreadable_desk,
                        name: "Restricted Desk".into(),
                        slug: "restricted".into(),
                        readable: false,
                        slot: 1,
                        seats: Vec::new(),
                        extra_seats: 0,
                        work: None,
                    },
                ],
                extra_desks: 3,
            }],
        },
    };
    let loc = Location {
        company,
        request: WorkspaceRequest {
            view: DepartmentView::Building,
            floor: Some(1),
            selected: Some(dept_id),
            page: PageInput::first(MAP_NODE_LIMIT),
            ..WorkspaceRequest::default()
        },
    };
    let html = building::floor_list_for_tests(&loc, &projection);
    assert!(html.contains(&format!(
        r#"href="/ui?company_id={company}&amp;channel_id={readable_desk}""#
    )));
    assert!(
        !html.contains(&format!("channel_id={unreadable_desk}")),
        "unreadable desk must have no link: {html}"
    );
    assert!(html.contains(&format!(r#"data-dw-unreadable-desk="{unreadable_desk}""#)));
    assert!(html.contains("+3 more desks →"));
    assert!(html.contains("tab=desks"));
    assert!(html.contains("+2 more seats"));
    assert!(html.contains(&format!(r#"data-dw-building-seat="{agent_id}""#)));
    // The building shows open work only (`plan/building-3d/05C.4`): no failed badge, no field.
    assert!(html.contains("1 active"), "open work badge: {html}");
    assert!(!html.contains("failed"), "no failed badge: {html}");
    let work = serde_json::to_value(DeskWork::default()).unwrap();
    assert!(
        work.get("failed").is_none(),
        "DeskWork has no failed count: {work}"
    );
}
