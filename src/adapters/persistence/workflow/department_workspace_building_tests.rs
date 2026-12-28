//! Database-backed tests for the Building view projection (`plan/building-3d/01B`).
use super::*;
use crate::adapters::persistence::test_support::create_channel;
use crate::application::ports::{channel::ChannelWrite, department::OpenWork};
use serde_json::json;

async fn insert_agent(pool: &sqlx::PgPool, company: Uuid, slug: &str) -> (Uuid, PrincipalId) {
    let agent = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agents (id, company_id, name, slug, created_by) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(agent)
    .bind(company)
    .bind(format!("Agent {slug}"))
    .bind(slug)
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .execute(pool)
    .await
    .expect("agent row");
    let principal = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO principals (id, company_id, kind, agent_id, display_label) \
         VALUES ($1, $2, 'agent', $3, $4)",
    )
    .bind(principal)
    .bind(company)
    .bind(agent)
    .bind(format!("Agent {slug}"))
    .execute(pool)
    .await
    .expect("agent principal");
    (agent, PrincipalId::new(principal))
}

async fn clone_version_with_agents(org: &Org, key: &str, agents: &[Uuid]) -> VersionId {
    let version = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_versions \
             (company_id, workflow_id, id, draft_revision, command_key, actor_id, title, \
              description, source, template_origin, bundle, content_hash, agent_ids, \
              max_context_bytes, google_tools) \
         SELECT company_id, workflow_id, $1, draft_revision, $2, actor_id, title, \
                description, source, template_origin, bundle, content_hash, $3, max_context_bytes, google_tools \
         FROM workflow_versions WHERE company_id = $4 AND id = $5",
    )
    .bind(version)
    .bind(key)
    .bind(agents)
    .bind(org.company)
    .bind(org.f.binding.version.as_uuid())
    .execute(org.p().pool())
    .await
    .expect("cloned workflow version");
    VersionId::new(version)
}

async fn binding_for_version(org: &Org, version: VersionId, channel_id: Uuid) -> WorkflowBindingId {
    let binding = Uuid::new_v4();
    let mut tx = org.p().pool().begin().await.unwrap();
    sqlx::query(
        "INSERT INTO workflow_bindings \
             (company_id, id, state_revision, configuration_revision, active, channel_id, activated_at) \
         VALUES ($1, $2, 1, 1, true, $3, now())",
    )
    .bind(org.company)
    .bind(binding)
    .bind(channel_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_binding_revisions \
             (company_id, binding_id, revision, version_id, params, resources, actor_id, run_as_user_id) \
         VALUES ($1, $2, 1, $3, '{}'::jsonb, '{}'::jsonb, $4, $4)",
    )
    .bind(org.company)
    .bind(binding)
    .bind(version.as_uuid())
    .bind(org.owner)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    WorkflowBindingId::new(binding)
}

async fn seed_open_run(
    org: &Org,
    binding: WorkflowBindingId,
    version: VersionId,
    channel_id: Uuid,
    state: &str,
    waiting_reason: Option<&str>,
    parent_run_id: Option<Uuid>,
) -> Uuid {
    let run_id = Uuid::new_v4();
    let parent_execution_id = parent_run_id.map(|_| Uuid::new_v4());
    let mut tx = org.p().pool().begin().await.unwrap();
    sqlx::query(
        "INSERT INTO workflow_bundles (company_id, digest, bundle) \
         SELECT $1, sha256(v.bundle), v.bundle \
         FROM workflow_versions AS v \
         WHERE v.company_id = $1 AND v.id = $2 \
         ON CONFLICT DO NOTHING",
    )
    .bind(org.company)
    .bind(version.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    if let (Some(parent_id), Some(exec_id)) = (parent_run_id, parent_execution_id) {
        sqlx::query(
            "INSERT INTO workflow_executions (company_id, run_id, id, step_id, activation) \
             VALUES ($1, $2, $3, 'call', 1)",
        )
        .bind(org.company)
        .bind(parent_id)
        .bind(exec_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    } else {
        sqlx::query(
            "INSERT INTO workflow_root_budgets \
                 (company_id, root_run_id, activations, model_calls, repetitions) \
             VALUES ($1, $2, 100, 100, 100)",
        )
        .bind(org.company)
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO workflow_runs \
             (company_id, id, binding_id, binding_revision, workflow_id, version_id, actor_id, \
              trigger_id, correlation_id, bundle_digest, input, params, resources, max_steps, \
              max_context_bytes, deadline, state, waiting_reason, channel_id, parent_run_id, \
              parent_execution_id, knowledge_ceiling, content_exact) \
         SELECT $1, $2, $3, 1, v.workflow_id, v.id, $4, $5, $6, sha256(v.bundle), \
                '{}'::jsonb, '{}'::jsonb, '{}'::jsonb, 100, 65536, now() + interval '1 day', \
                $7, $8, $9, $10, $11, 9, true \
         FROM workflow_versions AS v \
         WHERE v.company_id = $1 AND v.id = $12",
    )
    .bind(org.company)
    .bind(run_id)
    .bind(binding.as_uuid())
    .bind(org.owner)
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .bind(state)
    .bind(waiting_reason)
    .bind(channel_id)
    .bind(parent_run_id)
    .bind(parent_execution_id)
    .bind(version.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    if let (Some(parent_id), Some(exec_id)) = (parent_run_id, parent_execution_id) {
        let source_key = format!(r#"v1:["child","{parent_id}","{exec_id}","call",null,1]"#);
        sqlx::query(
            "INSERT INTO workflow_admissions (company_id, binding_id, source_key, run_id) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(org.company)
        .bind(binding.as_uuid())
        .bind(&source_key)
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO workflow_waits \
                 (company_id, run_id, execution_id, id, reason, deadline, state, \
                  child_run_id, child_ordinal) \
             VALUES ($1, $2, $3, $4, 'child_run', now() + interval '1 day', 'waiting', $5, 1)",
        )
        .bind(org.company)
        .bind(parent_id)
        .bind(exec_id)
        .bind(Uuid::new_v4())
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    run_id
}

#[tokio::test]
async fn building_projection_authority_plain_member_manager_unreadable_desk_and_foreign_company() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let service = workspace(p);

    let (agent_a, _) = insert_agent(p.pool(), org.company, "alpha").await;
    let (agent_b, _) = insert_agent(p.pool(), org.company, "beta").await;
    let (agent_idle, _) = insert_agent(p.pool(), org.company, "idle-bot").await;
    let version_ops = clone_version_with_agents(&org, "b3d-ops-v1", &[agent_a]).await;
    let version_ops_idle = clone_version_with_agents(&org, "b3d-ops-idle", &[agent_idle]).await;
    let version_support = clone_version_with_agents(&org, "b3d-sup-v1", &[agent_b]).await;
    let version_tier2 = clone_version_with_agents(&org, "b3d-t2-v1", &[agent_a, agent_b]).await;

    let ops_desk = org.desk(&org.ops);
    let support_desk = org.desk(&org.support);
    let tier2_desk = org.desk(&org.tier2);

    let ops_binding = binding_for_version(&org, version_ops, ops_desk).await;
    binding_for_version(&org, version_ops_idle, ops_desk).await;
    let support_binding = binding_for_version(&org, version_support, support_desk).await;
    let tier2_binding = binding_for_version(&org, version_tier2, tier2_desk).await;

    // Seed open runs across all three desks in distinct ThreadActivity states, plus a child run
    // from Ops -> Support to verify errand origin detection on inspectable desks.
    let ops_run = seed_open_run(
        &org,
        ops_binding,
        version_ops,
        ops_desk,
        "queued",
        None,
        None,
    )
    .await;
    seed_open_run(
        &org,
        support_binding,
        version_support,
        support_desk,
        "running",
        None,
        Some(ops_run),
    )
    .await;
    seed_open_run(
        &org,
        support_binding,
        version_support,
        support_desk,
        "waiting",
        Some("decision"),
        None,
    )
    .await;
    seed_open_run(
        &org,
        tier2_binding,
        version_tier2,
        tier2_desk,
        "running",
        None,
        None,
    )
    .await;

    // Add plain member to Ops so Ops is visible to them, without managing anything.
    let member_principal = PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(org.company)
            .bind(org.member)
            .fetch_one(p.pool())
            .await
            .unwrap(),
    );
    department_use_cases(p)
        .add_member(org.owner, org.company, org.ops.id, member_principal)
        .await
        .unwrap();

    // 1. Plain member receives structure only and zero work/active flags.
    let member_scope = org.scope(org.member, CompletionWindow::Today).await;
    let member_building = service
        .building(&member_scope, Some(1), None)
        .await
        .unwrap();
    assert_eq!(member_building.building.open_work, None);
    assert_eq!(member_building.building.working_agents, None);
    assert_eq!(member_building.floor.open_work, None);
    let member_ops = member_building
        .floor
        .units
        .iter()
        .find(|u| u.id == org.ops.id)
        .expect("Ops visible to member");
    assert!(!member_ops.inspects);
    assert!(member_ops.desks.iter().all(|d| d.work.is_none()));
    assert!(
        member_ops
            .desks
            .iter()
            .flat_map(|d| d.seats.iter())
            .all(|s| s.active.is_none())
    );

    // 2. ops_lead manages Ops, Support and Tier 2, reads Ops & Support desks, cannot read Tier 2's
    //    desk: Tier 2's desk is present, marked unreadable, and carries no work.
    let ops_scope = org.scope(org.ops_lead, CompletionWindow::Today).await;
    let ops_building = service.building(&ops_scope, Some(1), None).await.unwrap();
    let find_unit = |id: DepartmentId| {
        ops_building
            .floor
            .units
            .iter()
            .find(|u| u.id == id)
            .unwrap()
    };
    let ops_unit = find_unit(org.ops.id);
    assert!(ops_unit.inspects);
    let ops_d = ops_unit.desks.iter().find(|d| d.id == ops_desk).unwrap();
    assert!(ops_d.readable);
    let ops_work = ops_d.work.as_ref().expect("ops_lead inspects Ops desk");
    assert_eq!(ops_work.queued, 1);
    assert_eq!(ops_work.open_total, 1);
    let active_seat = ops_d
        .seats
        .iter()
        .find(|s| s.agent_id == agent_a)
        .expect("active agent seat");
    assert_eq!(active_seat.active, Some(true));
    let idle_seat = ops_d
        .seats
        .iter()
        .find(|s| s.agent_id == agent_idle)
        .expect("inactive agent seat on inspectable desk");
    assert_eq!(
        idle_seat.active,
        Some(false),
        "inactive seat on an inspectable desk reports Some(false), not None"
    );

    let support_unit = find_unit(org.support.id);
    assert!(support_unit.inspects);
    let sup_d = support_unit
        .desks
        .iter()
        .find(|d| d.id == support_desk)
        .unwrap();
    assert!(sup_d.readable);
    let sup_work = sup_d.work.as_ref().unwrap();
    assert_eq!(sup_work.working, 1);
    assert_eq!(sup_work.awaiting_review, 1);
    assert_eq!(sup_work.open_total, 2);
    assert_eq!(sup_work.origin_desks, vec![ops_desk]);
    assert_eq!(sup_d.seats[0].active, Some(true));

    let tier2_unit = find_unit(org.tier2.id);
    assert!(!tier2_unit.inspects);
    let t2_d = tier2_unit
        .desks
        .iter()
        .find(|d| d.id == tier2_desk)
        .unwrap();
    assert!(!t2_d.readable, "Tier 2 desk must be marked unreadable");
    assert!(t2_d.work.is_none(), "unreadable desk must carry no work");
    assert!(t2_d.seats.iter().all(|s| s.active.is_none()));

    // 3. Before joining Ops, support_lead cannot see Ops — Support shifts into slot 0 (no gap).
    let support_scope_hidden = org.scope(org.support_lead, CompletionWindow::Today).await;
    let sup_hidden = service
        .building(&support_scope_hidden, Some(1), None)
        .await
        .unwrap();
    assert!(sup_hidden.floor.units.iter().all(|u| u.id != org.ops.id));
    assert_eq!(sup_hidden.floor.units[0].id, org.support.id);
    assert_eq!(sup_hidden.floor.units[0].slot, 0);

    // Once support_lead is a plain member of Ops (reads Ops's desk without managing Ops):
    // Ops is visible, Ops's desk is readable, and its work stays hidden (None).
    let support_lead_principal = PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(org.company)
            .bind(org.support_lead)
            .fetch_one(p.pool())
            .await
            .unwrap(),
    );
    department_use_cases(p)
        .add_member(org.owner, org.company, org.ops.id, support_lead_principal)
        .await
        .unwrap();
    let support_scope = org.scope(org.support_lead, CompletionWindow::Today).await;
    let sup_building = service
        .building(&support_scope, Some(1), None)
        .await
        .unwrap();
    let sup_view_ops = sup_building
        .floor
        .units
        .iter()
        .find(|u| u.id == org.ops.id)
        .unwrap();
    assert!(!sup_view_ops.inspects);
    let sup_view_ops_desk = sup_view_ops
        .desks
        .iter()
        .find(|d| d.id == ops_desk)
        .unwrap();
    assert!(sup_view_ops_desk.readable);
    assert!(sup_view_ops_desk.work.is_none());

    // 4. Another company's floor is refused with NotFound.
    let outsider_viewer = viewer(p, org.member).await;
    let foreign = service
        .scope(&outsider_viewer, Uuid::new_v4(), CompletionWindow::Today)
        .await;
    assert!(matches!(foreign, Err(AppError::NotFound(_))));
}

#[tokio::test]
async fn building_projection_caps_desks_seats_counts_agents_separately_and_keeps_archived_and_props()
 {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let service = workspace(p);

    // Create 7 extra desks under Ops (total 8 owned desks -> 6 shown, extra_desks == 2).
    let mut extra_desk_ids = Vec::new();
    for i in 1..=7 {
        let ch = create_channel(
            p,
            org.company,
            ChannelWrite {
                name: format!("Ops Extra {i}"),
                slug: format!("ops-extra-{i}"),
                department_id: Some(org.ops.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        extra_desk_ids.push(ch.id);
    }

    // Create 4 agents; bind all 4 to Ops's own desk (cap 3, extra_seats == 1),
    // and also bind agent_1 to Support's desk so 1 agent serves 2 desks (4 distinct agents, 5 seats).
    let mut agents = Vec::new();
    for i in 1..=4 {
        let (agent_id, _) = insert_agent(p.pool(), org.company, &format!("worker-{i}")).await;
        agents.push(agent_id);
    }
    let four_agents_version = clone_version_with_agents(&org, "b3d-four", &agents).await;
    let shared_agent_version = clone_version_with_agents(&org, "b3d-shared", &[agents[0]]).await;

    let ops_desk = org.desk(&org.ops);
    let support_desk = org.desk(&org.support);
    binding_for_version(&org, four_agents_version, ops_desk).await;
    binding_for_version(&org, shared_agent_version, support_desk).await;

    // Seed unit-owned knowledge, connection and skill props on Ops.
    sqlx::query(
        "INSERT INTO knowledge_documents \
             (id, company_id, unit_id, name, access_level, content, content_sha256, uploaded_by) \
         VALUES ($1, $2, $3, 'Runbook.md', 0, 'Runbook body', sha256('Runbook body'::bytea), $4)",
    )
    .bind(Uuid::new_v4())
    .bind(org.company)
    .bind(org.ops.id.as_uuid())
    .bind(org.owner)
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_http_connections (id, company_id, unit_id, slug, origin, bearer) \
         VALUES ($1, $2, $3, 'api-example', 'https://api.example.test', false)",
    )
    .bind(Uuid::new_v4())
    .bind(org.company)
    .bind(org.ops.id.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    crate::adapters::persistence::test_support::insert_raw_company_skill(
        p.pool(),
        Uuid::new_v4(),
        org.company,
        org.ops.id.as_uuid(),
        "triage",
        "Triage",
        "Triage requests",
        "Handle triage",
        json!([]),
        &[],
    )
    .await;

    // Seed 7 person members on Ops (> MEMBER_PREVIEW = 5) to prove the people cap and lead output.
    let mut ops_people = Vec::new();
    for _ in 0..7 {
        let (_, person_principal) = person(p, org.company, CompanyAccessRole::Member).await;
        department_use_cases(p)
            .add_member(org.owner, org.company, org.ops.id, person_principal)
            .await
            .unwrap();
        ops_people.push(person_principal);
    }
    // One of them is also a member of Support, on the same floor: people are counted once.
    let people_before = service
        .building(
            &org.scope(org.owner, CompletionWindow::Today).await,
            Some(1),
            None,
        )
        .await
        .unwrap()
        .building
        .people;
    department_use_cases(p)
        .add_member(org.owner, org.company, org.support.id, ops_people[0])
        .await
        .unwrap();

    // Archive Tier 2: Building keeps its office (archived: true) while Map/Directory omit it.
    department_use_cases(p)
        .archive_department(org.owner, org.company, org.tier2.id, OpenWork::Refuse)
        .await
        .unwrap();

    let scope = org.scope(org.owner, CompletionWindow::Today).await;
    assert!(
        scope.visible().iter().all(|d| d.id != org.tier2.id),
        "Map/Directory scope excludes archived unit"
    );
    let projection = service.building(&scope, Some(1), None).await.unwrap();

    // Distinct agents vs seats counted separately.
    assert_eq!(projection.floor.agents, 4, "4 distinct agents on floor");
    assert_eq!(
        projection.floor.seats, 5,
        "4 seats on Ops desk + 1 seat on Support desk = 5 seats"
    );
    assert_eq!(projection.building.agents, 4);
    assert_eq!(projection.building.seats, 5);
    assert_eq!(
        projection.floor.people, 7,
        "a member of two offices is one person"
    );
    assert_eq!(
        projection.building.people, people_before,
        "a second membership adds no person to the building"
    );
    let floor_summary = &projection.building.floors[projection.floor.index];
    assert_eq!(
        (
            floor_summary.agents,
            floor_summary.seats,
            floor_summary.people
        ),
        (4, 5, 7),
        "the floor's summary row and its projection come from the same counts"
    );

    let ops_unit = projection
        .floor
        .units
        .iter()
        .find(|u| u.id == org.ops.id)
        .unwrap();
    assert_eq!(ops_unit.desks.len(), OFFICE_DESK_LIMIT);
    assert_eq!(ops_unit.extra_desks, 2);
    assert_eq!(
        ops_unit.people.len(),
        MEMBER_PREVIEW,
        "office people list is capped at MEMBER_PREVIEW"
    );
    let ops_lead = ops_unit.lead.as_ref().expect("Ops has a lead");
    assert_eq!(
        ops_lead.kind,
        crate::entities::participant::PrincipalKind::Person
    );
    let serialized = serde_json::to_string(&projection).unwrap();
    assert!(
        !serialized.contains('@'),
        "Building JSON must not expose user email addresses: {serialized}"
    );
    assert!(ops_unit.props.knowledge);
    assert!(ops_unit.props.connections);
    assert!(ops_unit.props.skills);

    let ops_primary = ops_unit.desks.iter().find(|d| d.id == ops_desk).unwrap();
    assert_eq!(ops_primary.seats.len(), DESK_SEAT_LIMIT);
    assert_eq!(ops_primary.extra_seats, 1);

    let tier2_unit = projection
        .floor
        .units
        .iter()
        .find(|u| u.id == org.tier2.id)
        .expect("archived Tier 2 keeps its office in Building view");
    assert!(tier2_unit.archived);
    assert!(!tier2_unit.inspects);
}

/// `plan/building-3d/05C.2`–`05C.3`: the stream's work read reports exactly what the full read
/// reports for the same floor, open runs are counted once whatever their version's agents, a run
/// on a desk past the drawn cap still counts, and an agent without a principal row is neither
/// drawn nor counted.
#[tokio::test]
async fn building_floor_work_matches_the_full_read_and_counts_only_drawable_agents() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let service = workspace(p);

    // Seven more Ops desks: the office draws OFFICE_DESK_LIMIT of its eight.
    let mut extra_desks = Vec::new();
    for i in 1..=7 {
        let channel = create_channel(
            p,
            org.company,
            ChannelWrite {
                name: format!("Ops Extra {i}"),
                slug: format!("ops-extra-{i}"),
                department_id: Some(org.ops.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        extra_desks.push(channel.id);
    }
    let (agent_one, _) = insert_agent(p.pool(), org.company, "pair-one").await;
    let (agent_two, _) = insert_agent(p.pool(), org.company, "pair-two").await;
    // An agent row with no principal: not a seat anyone can be shown.
    let orphan = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agents (id, company_id, name, slug, created_by) \
         VALUES ($1, $2, 'Orphan', 'orphan', $3)",
    )
    .bind(orphan)
    .bind(org.company)
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .execute(p.pool())
    .await
    .unwrap();
    let pair = clone_version_with_agents(&org, "b3d-pair", &[agent_one, agent_two]).await;
    let empty = clone_version_with_agents(&org, "b3d-empty", &[]).await;
    let orphaned = clone_version_with_agents(&org, "b3d-orphan", &[orphan]).await;

    let ops_desk = org.desk(&org.ops);
    let support_desk = org.desk(&org.support);
    let pair_binding = binding_for_version(&org, pair, ops_desk).await;
    binding_for_version(&org, orphaned, support_desk).await;

    let scope = org.scope(org.owner, CompletionWindow::Today).await;
    let before = service.building(&scope, Some(1), None).await.unwrap();
    let drawn: Vec<Uuid> = before
        .floor
        .units
        .iter()
        .flat_map(|unit| unit.desks.iter().map(|desk| desk.id))
        .collect();
    let undrawn = *extra_desks
        .iter()
        .find(|desk| !drawn.contains(desk))
        .expect("one Ops desk is past the drawn cap");
    let empty_binding = binding_for_version(&org, empty, undrawn).await;

    // Two runs of a two-agent version: two open runs and two working agents, not four.
    seed_open_run(&org, pair_binding, pair, ops_desk, "running", None, None).await;
    seed_open_run(&org, pair_binding, pair, ops_desk, "queued", None, None).await;
    // A run of a version with no agents, on the undrawn desk: an open run and no working agent.
    seed_open_run(&org, empty_binding, empty, undrawn, "running", None, None).await;

    let full = service.building(&scope, Some(1), None).await.unwrap();
    let work = service
        .building_floor_work(&scope, full.floor.index, &drawn)
        .await
        .unwrap();

    assert_eq!(full.floor.open_work, Some(3));
    assert_eq!(full.floor.working_agents, Some(2));
    assert_eq!(
        (work.open_work, work.working_agents),
        (full.floor.open_work, full.floor.working_agents),
        "the work read and the full read count the floor alike"
    );
    let summary = &full.building.floors[full.floor.index];
    assert_eq!(
        (summary.open_work, summary.working_agents),
        (Some(3), Some(2))
    );
    assert_eq!(full.building.open_work, Some(3));
    assert_eq!(full.building.working_agents, Some(2));
    assert_eq!(
        work.access,
        floor_access_key(&scope, full.floor.index, &drawn),
        "the work read resolves the same access key as the stream's comparison"
    );
    for unit in &full.floor.units {
        for desk in &unit.desks {
            let mut patched = desk.clone();
            patched.work = None;
            for seat in &mut patched.seats {
                seat.active = None;
            }
            work.apply_to(&mut patched);
            assert_eq!(
                &patched, desk,
                "desk {} patched from the work read",
                desk.id
            );
        }
    }

    // Structure: the pair is drawn and counted; the orphan is neither.
    assert_eq!((full.floor.agents, full.floor.seats), (2, 2));
    assert_eq!((full.building.agents, full.building.seats), (2, 2));
    let support = full
        .floor
        .units
        .iter()
        .find(|unit| unit.id == org.support.id)
        .unwrap();
    let support_seats = &support
        .desks
        .iter()
        .find(|desk| desk.id == support_desk)
        .unwrap()
        .seats;
    assert!(support_seats.is_empty(), "the orphan agent is not drawn");
    assert!(
        full.floor
            .units
            .iter()
            .flat_map(|unit| unit.desks.iter().flat_map(|desk| desk.seats.iter()))
            .all(|seat| seat.agent_id != orphan)
    );
}

/// `plan/building-3d/05C.6`: the floor read's bound is the application's invariant, not input the
/// browser sent, so exceeding it is an internal error and no statement runs.
#[tokio::test]
async fn building_floor_read_past_one_floor_of_offices_is_an_internal_error() {
    use crate::application::ports::building::{BuildingReads, OFFICES_PER_FLOOR};
    let org = Box::pin(Org::new()).await;
    let departments: Vec<DepartmentId> = (0..=OFFICES_PER_FLOOR)
        .map(|_| DepartmentId::new(Uuid::new_v4()))
        .collect();
    let read = org
        .p()
        .building_floor_details(
            CompanyId::new(org.company),
            &departments,
            OFFICE_DESK_LIMIT,
            DESK_SEAT_LIMIT,
            MEMBER_PREVIEW,
        )
        .await;
    assert!(matches!(read, Err(AppError::Internal(_))), "{read:?}");
}

/// `plan/improve-3d` Item 7: first demonstrates that running `BUILDING_OPEN_RUN_COUNTS_SQL` and
/// `BUILDING_ACTIVE_SEATS_SQL` on separate pool queries yields a mixed snapshot when a run
/// completes between them, then proves `building_work_snapshot` (`REPEATABLE READ READ ONLY`)
/// returns one internally consistent committed snapshot under the exact same controlled transition.
#[tokio::test]
async fn building_work_snapshot_is_consistent_when_a_run_completes_between_reads() {
    use crate::adapters::persistence::building::{
        BUILDING_ACTIVE_SEATS_SQL, BUILDING_OPEN_RUN_COUNTS_SQL,
    };
    use crate::application::ports::building::{BuildingReads, DeskPlacement};

    let org = Box::pin(Org::new()).await;
    let desk = org.desk(&org.ops);
    let (agent, _) = insert_agent(org.p().pool(), org.company, "snapshot-ops-bot").await;
    let version = clone_version_with_agents(&org, "imp3d-snapshot-v1", &[agent]).await;
    let binding = binding_for_version(&org, version, desk).await;

    // 1. Failing baseline without a snapshot transaction: completing the run between the count
    //    query and the active-seat query produces a working desk with no active seat.
    let run_unisolated = seed_open_run(&org, binding, version, desk, "running", None, None).await;
    let count_rows: Vec<(Uuid, String, Option<String>, i64)> =
        sqlx::query_as(BUILDING_OPEN_RUN_COUNTS_SQL)
            .bind(org.company)
            .bind(&[desk][..])
            .fetch_all(org.p().pool())
            .await
            .unwrap();
    assert_eq!(count_rows.len(), 1);
    assert_eq!(count_rows[0].3, 1);

    sqlx::query(
        "UPDATE workflow_runs SET state = 'cancelled', finished_at = now() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(org.company)
    .bind(run_unisolated)
    .execute(org.p().pool())
    .await
    .unwrap();

    let active_rows: Vec<(Uuid, Uuid)> = sqlx::query_as(BUILDING_ACTIVE_SEATS_SQL)
        .bind(org.company)
        .bind(&[desk][..])
        .fetch_all(org.p().pool())
        .await
        .unwrap();
    assert!(
        active_rows.is_empty(),
        "unisolated split queries mix open run count (1) with empty active seats"
    );

    // 2. Production `building_work_snapshot` (`REPEATABLE READ READ ONLY`): the exact same
    //    completion committed on another connection between the two statements cannot leak into
    //    the transaction's snapshot — run counts, active seats, and floor totals all agree.
    let run_isolated = seed_open_run(&org, binding, version, desk, "running", None, None).await;
    let pool = org.p().pool().clone();
    let company = org.company;
    let placements = [DeskPlacement {
        desk_id: desk,
        floor: 1,
    }];
    let snap = org
        .p()
        .building_work_snapshot_inner(CompanyId::new(company), &[desk], &placements, || async {
            sqlx::query(
                "UPDATE workflow_runs SET state = 'cancelled', finished_at = now() \
                 WHERE company_id = $1 AND id = $2",
            )
            .bind(company)
            .bind(run_isolated)
            .execute(&pool)
            .await
            .unwrap();
        })
        .await
        .unwrap();

    assert_eq!(snap.floor_work.run_counts.len(), 1);
    assert_eq!(snap.floor_work.run_counts[0].runs, 1);
    assert_eq!(snap.floor_work.active_seats.len(), 1);
    assert_eq!(snap.floor_work.active_seats[0].agent_id, agent);
    assert_eq!(snap.counts.building.open_runs, 1);
    assert_eq!(snap.counts.building.working_agents, 1);
    assert_eq!(snap.counts.floors.len(), 1);
    assert_eq!(snap.counts.floors[0].count.open_runs, 1);
    assert_eq!(snap.counts.floors[0].count.working_agents, 1);

    // 3. The next snapshot after commit sees the completed state cleanly across all fields.
    let after = org
        .p()
        .building_work_snapshot(CompanyId::new(company), &[desk], &placements)
        .await
        .unwrap();
    assert!(after.floor_work.run_counts.is_empty());
    assert!(after.floor_work.active_seats.is_empty());
    assert_eq!(after.counts.building.open_runs, 0);
    assert_eq!(after.counts.building.working_agents, 0);
}
