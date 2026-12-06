use super::*;
use crate::entities::{
    creation::CreationProvenance,
    department::{Department, DepartmentIcon, DepartmentKind, UnitArchive},
    value_objects::DepartmentSlug,
};
use chrono::TimeZone;

fn dept(
    n: u128,
    name: &str,
    parent: Option<DepartmentId>,
    is_root: bool,
    created_sec: i64,
    archived: bool,
) -> Department {
    let ts = Utc.timestamp_opt(1_700_000_000 + created_sec, 0).unwrap();
    Department {
        id: DepartmentId::new(Uuid::from_u128(n)),
        company_id: Uuid::from_u128(1),
        name: name.into(),
        slug: DepartmentSlug::from(format!("dept-{n}").as_str()),
        description: None,
        charter: None,
        parent_id: parent,
        is_root,
        escalation: None,
        archived: archived.then(|| UnitArchive {
            at: ts,
            by: CreationProvenance::system(),
        }),
        kind: DepartmentKind::Standing,
        target_date: None,
        icon: if is_root {
            DepartmentIcon::Building
        } else {
            DepartmentIcon::Team
        },
        created_by: CreationProvenance::system(),
        created_at: ts,
    }
}

fn positions(layout: &BuildingLayout) -> Vec<(DepartmentId, usize, HallwaySide, usize)> {
    layout
        .floors
        .iter()
        .flat_map(|f| {
            f.offices
                .iter()
                .map(move |o| (o.department_id, f.index, o.side, o.slot))
        })
        .collect()
}

#[test]
fn building_layout_rename_moves_nothing() {
    let root = dept(1, "Acme", None, true, 0, false);
    let ops = dept(2, "Ops", Some(root.id), false, 10, false);
    let sales = dept(3, "Sales", Some(root.id), false, 20, false);
    let sub = dept(4, "Support", Some(ops.id), false, 30, false);

    let before = building_layout(&[root.clone(), ops.clone(), sales.clone(), sub.clone()]);
    let mut renamed = sales.clone();
    renamed.name = "AAA First Alphabetically".into();
    let after = building_layout(&[root, ops, renamed, sub]);

    assert_eq!(positions(&before), positions(&after));
}

#[test]
fn building_layout_last_sibling_preserves_prefix_and_middle_sibling_shifts_later_offices_up() {
    let root = dept(1, "Acme", None, true, 0, false);
    let ops = dept(2, "Ops", Some(root.id), false, 10, false);
    let support = dept(3, "Support", Some(ops.id), false, 20, false);
    let sales = dept(4, "Sales", Some(root.id), false, 30, false);
    let finance = dept(5, "Finance", Some(root.id), false, 40, false);

    let base = building_layout(&[
        root.clone(),
        ops.clone(),
        support.clone(),
        sales.clone(),
        finance.clone(),
    ]);
    assert_eq!(
        positions(&base),
        vec![
            (root.id, 0, HallwaySide::Lobby, 0),
            (ops.id, 1, HallwaySide::North, 0),
            (support.id, 1, HallwaySide::North, 1),
            (sales.id, 1, HallwaySide::North, 2),
            (finance.id, 1, HallwaySide::North, 3),
        ]
    );

    // Adding a new last sibling under root moves nothing before it.
    let legal = dept(6, "Legal", Some(root.id), false, 50, false);
    let with_last = building_layout(&[
        root.clone(),
        ops.clone(),
        support.clone(),
        sales.clone(),
        finance.clone(),
        legal.clone(),
    ]);
    assert_eq!(&positions(&with_last)[..5], &positions(&base)[..]);
    assert_eq!(
        positions(&with_last)[5],
        (legal.id, 1, HallwaySide::South, 0)
    );

    // Adding a new sub-department under Ops (middle of DFS) keeps Ops & Support in place and shifts
    // Sales and Finance forward by one slot.
    let billing = dept(7, "Billing", Some(ops.id), false, 60, false);
    let with_middle = building_layout(&[
        root,
        ops,
        support,
        billing.clone(),
        sales.clone(),
        finance.clone(),
    ]);
    assert_eq!(&positions(&with_middle)[..3], &positions(&base)[..3]);
    assert_eq!(
        positions(&with_middle)[3],
        (billing.id, 1, HallwaySide::North, 2)
    );
    assert_eq!(
        positions(&with_middle)[4],
        (sales.id, 1, HallwaySide::North, 3)
    );
    assert_eq!(
        positions(&with_middle)[5],
        (finance.id, 1, HallwaySide::South, 0)
    );
}

#[test]
fn building_layout_archiving_moves_nothing() {
    let root = dept(1, "Acme", None, true, 0, false);
    let ops = dept(2, "Ops", Some(root.id), false, 10, false);
    let sales = dept(3, "Sales", Some(root.id), false, 20, false);
    let before = building_layout(&[root.clone(), ops.clone(), sales.clone()]);

    let archived_ops = dept(2, "Ops", Some(root.id), false, 10, true);
    let after = building_layout(&[root, archived_ops, sales]);

    assert_eq!(positions(&before), positions(&after));
}

#[test]
fn building_layout_ninth_office_starts_second_floor_with_top_level_names() {
    let root = dept(1, "Acme", None, true, 0, false);
    let mut depts = vec![root.clone()];
    for i in 1..=9u128 {
        depts.push(dept(
            10 + i,
            &format!("Dept {i}"),
            Some(root.id),
            false,
            (i as i64) * 10,
            false,
        ));
    }
    let layout = building_layout(&depts);
    assert_eq!(layout.floors.len(), 3, "lobby + 2 office floors");
    assert_eq!(layout.floors[0].kind, FloorKind::Lobby);
    assert_eq!(layout.floors[0].offices.len(), 1);
    assert_eq!(layout.floors[1].kind, FloorKind::Offices);
    assert_eq!(layout.floors[1].offices.len(), OFFICES_PER_FLOOR);
    assert_eq!(layout.floors[2].kind, FloorKind::Offices);
    assert_eq!(layout.floors[2].offices.len(), 1);
    assert_eq!(layout.floors[2].offices[0].side, HallwaySide::North);
    assert_eq!(layout.floors[2].offices[0].slot, 0);
    assert_eq!(layout.floors[2].name, "Dept 9");
    assert_eq!(layout.floor_of(depts[9].id), Some(2));
}

#[test]
fn building_layout_hidden_department_leaves_no_gap() {
    let root = dept(1, "Acme", None, true, 0, false);
    let a = dept(2, "A", Some(root.id), false, 10, false);
    let hidden = dept(3, "Secret", Some(root.id), false, 20, false);
    let b = dept(4, "B", Some(root.id), false, 30, false);

    let full = building_layout(&[root.clone(), a.clone(), hidden, b.clone()]);
    let restricted = building_layout(&[root.clone(), a.clone(), b.clone()]);

    assert_eq!(positions(&full)[3], (b.id, 1, HallwaySide::North, 2));
    assert_eq!(
        positions(&restricted),
        vec![
            (root.id, 0, HallwaySide::Lobby, 0),
            (a.id, 1, HallwaySide::North, 0),
            (b.id, 1, HallwaySide::North, 1),
        ]
    );
}

#[test]
fn building_layout_decoration_is_deterministic_for_ids() {
    let id = DepartmentId::new(Uuid::from_u128(42));
    assert_eq!(office_decoration(id, 0), office_decoration(id, 0));
    assert_eq!(office_decoration(id, 3), office_decoration(id, 3));
    let distinct: HashSet<(u8, u8)> = (1..=32u128)
        .map(|n| {
            let d = office_decoration(DepartmentId::new(Uuid::from_u128(n)), 0);
            (d.plant as u8, d.artwork as u8)
        })
        .collect();
    assert!(distinct.len() > 4, "decorations vary across department ids");
}

#[test]
fn building_layout_resolve_floor_follows_selection_and_clamps() {
    let root = dept(1, "Acme", None, true, 0, false);
    let mut depts = vec![root.clone()];
    for i in 1..=9u128 {
        depts.push(dept(
            10 + i,
            &format!("Dept {i}"),
            Some(root.id),
            false,
            (i as i64) * 10,
            false,
        ));
    }
    let layout = building_layout(&depts);
    // Default opens first office floor when offices exist.
    assert_eq!(layout.resolve_floor(None, None), 1);
    // Explicit floor opens that floor, clamped to max.
    assert_eq!(layout.resolve_floor(Some(0), None), 0);
    assert_eq!(layout.resolve_floor(Some(99), None), 2);
    // Selecting a department on floor 2 overrides floor 1.
    assert_eq!(layout.resolve_floor(Some(1), Some(depts[9].id)), 2);
    // Root-only building opens lobby (floor 0).
    let lobby_only = building_layout(&[root]);
    assert_eq!(lobby_only.resolve_floor(None, None), 0);
}

/// A two-floor projection whose open floor has one office with a lead, a person, props, and one
/// inspected desk with two seats, one active, and work from another desk. The browser fixture
/// export also sends it through the JavaScript key (mapping K-2).
pub(crate) fn keyed_projection() -> BuildingProjection {
    use crate::entities::{participant::PrincipalKind, transport::PrincipalId};
    let office = DepartmentId::new(Uuid::from_u128(10));
    let principal = |n: u128, kind| OfficePrincipal {
        principal_id: PrincipalId::new(Uuid::from_u128(n)),
        kind,
        name: format!("Principal {n}"),
        avatar: None,
        agent_id: None,
    };
    let seat = |n: u128, slot, active| DeskSeat {
        agent_id: Uuid::from_u128(n),
        principal_id: PrincipalId::new(Uuid::from_u128(n + 100)),
        name: format!("Agent {n}"),
        detail: format!("agent-{n}"),
        avatar: None,
        slot,
        active: Some(active),
    };
    let summary = |index, kind, name: &str, work| FloorSummary {
        index,
        kind,
        name: name.into(),
        offices: index as u64,
        agents: 2,
        seats: 2,
        people: 1,
        open_work: Some(work),
        working_agents: Some(work),
    };
    BuildingProjection {
        building: BuildingSummary {
            floor_count: 3,
            offices: 9,
            agents: 3,
            seats: 4,
            people: 2,
            open_work: Some(5),
            working_agents: Some(3),
            floors: vec![
                summary(0, FloorKind::Lobby, "Lobby", 0),
                summary(1, FloorKind::Offices, "Ops", 3),
                summary(2, FloorKind::Offices, "Ops", 2),
            ],
        },
        floor: FloorProjection {
            index: 1,
            kind: FloorKind::Offices,
            name: "Ops".into(),
            offices: 1,
            agents: 2,
            seats: 2,
            people: 1,
            open_work: Some(3),
            working_agents: Some(2),
            units: vec![OfficeProjection {
                id: office,
                name: "Operations".into(),
                kind: DepartmentKind::Standing,
                target_date: None,
                icon: DepartmentIcon::Team,
                archived: false,
                inspects: true,
                top_level_id: office,
                side: HallwaySide::North,
                slot: 0,
                decoration: OfficeDecoration {
                    plant: PlantVariant::Ficus,
                    artwork: ArtworkVariant::Landscape,
                },
                lead: Some(principal(20, PrincipalKind::Person)),
                props: OfficeProps {
                    knowledge: true,
                    connections: false,
                    skills: true,
                },
                people: vec![principal(21, PrincipalKind::Person)],
                desks: vec![OfficeDesk {
                    id: Uuid::from_u128(30),
                    name: "Intake".into(),
                    slug: "intake".into(),
                    readable: true,
                    slot: 0,
                    seats: vec![seat(40, 0, true), seat(41, 1, false)],
                    extra_seats: 0,
                    work: Some(DeskWork {
                        working: 2,
                        queued: 1,
                        open_total: 3,
                        origin_desks: vec![Uuid::from_u128(31)],
                        ..DeskWork::default()
                    }),
                }],
                extra_desks: 0,
            }],
        },
    }
}

/// `plan/building-3d/05` D1.2 (mapping K-1): the structure key ignores every work field and keeps
/// every structural one, including whether work is shown at all.
#[test]
fn structure_key_ignores_work_and_keeps_structure() {
    let base = keyed_projection();
    let key = structure_key(&base);

    let mut worked = base.clone();
    worked.building.open_work = Some(50);
    worked.building.working_agents = Some(30);
    for floor in &mut worked.building.floors {
        floor.open_work = Some(9);
        floor.working_agents = Some(9);
    }
    worked.floor.open_work = Some(7);
    worked.floor.working_agents = Some(1);
    let desk = &mut worked.floor.units[0].desks[0];
    desk.work = Some(DeskWork {
        queued: 4,
        working: 5,
        awaiting_review: 6,
        needs_attention: 7,
        waiting: 8,
        open_total: 30,
        origin_desks: Vec::new(),
    });
    desk.seats[0].active = Some(false);
    desk.seats[1].active = Some(true);
    assert_eq!(structure_key(&worked), key, "work alone keeps the key");

    type Change = fn(&mut BuildingProjection);
    let changes: Vec<(&str, Change)> = vec![
        ("person", |p| p.floor.units[0].people.clear()),
        ("lead", |p| p.floor.units[0].lead = None),
        ("prop", |p| p.floor.units[0].props.connections = true),
        ("desk", |p| {
            p.floor.units[0].desks[0].name = "Renamed".into()
        }),
        ("desk readable", |p| {
            p.floor.units[0].desks[0].readable = false
        }),
        ("seat", |p| {
            p.floor.units[0].desks[0].seats.pop();
        }),
        ("floor index", |p| p.floor.index = 2),
        ("floor name", |p| p.floor.name = "Support".into()),
        ("archived", |p| p.floor.units[0].archived = true),
        ("structural count", |p| p.building.floors[2].people = 9),
        ("work shown", |p| {
            p.floor.units[0].desks[0].work = None;
            for seat in &mut p.floor.units[0].desks[0].seats {
                seat.active = None;
            }
        }),
        ("floor work shown", |p| {
            p.building.floors[2].open_work = None
        }),
    ];
    for (what, change) in changes {
        let mut changed = base.clone();
        change(&mut changed);
        assert_ne!(structure_key(&changed), key, "{what} changes the key");
    }
}
