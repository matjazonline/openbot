use super::super::authorization_test_support::Fixture;
use super::super::ui::stream_tests::{Frame, Frames};
use super::*;
use crate::{
    adapters::{
        monitoring::in_memory_monitor::InMemoryMonitor,
        persistence::{
            PostgresPersistence,
            test_support::{company_person, create_channel, provisioning_templates},
        },
    },
    application::{
        department_workspace::{BuildingProjection, DepartmentWorkspace},
        ports::{
            building::{
                BuildingFloorDetails, BuildingReads, BuildingStructuralCounts,
                BuildingWorkSnapshot, DepartmentPlacement, DeskPlacement,
            },
            channel::ChannelWrite,
            department::{DepartmentRoleAssignment, DepartmentRoleRemoval, DepartmentWrite},
        },
    },
    domain::workflow::CompanyId,
    entities::{
        address::AddressTarget,
        department::{ArchivedUnits, DepartmentId, DepartmentRole},
        transport::PrincipalId,
        value_objects::EmailAddress,
    },
    infra::events::{MailboxEvent, RunScope, broadcast_capacity_for_tests},
    use_cases::{department::DepartmentUseCases, user::UserPersistence},
};
use axum::response::IntoResponse;
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Every `BuildingReads` call the workspace makes, by name, in order (`plan/building-3d/05A.3`).
struct RecordingBuildingReads {
    inner: Arc<PostgresPersistence>,
    calls: Mutex<Vec<&'static str>>,
    snapshot_floors: Mutex<Vec<Vec<usize>>>,
}

impl RecordingBuildingReads {
    fn record(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }

    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn take_snapshot_floors(&self) -> Vec<Vec<usize>> {
        std::mem::take(&mut *self.snapshot_floors.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl BuildingReads for RecordingBuildingReads {
    async fn building_structural_totals(
        &self,
        company: CompanyId,
        placements: &[DepartmentPlacement],
    ) -> AppResult<BuildingStructuralCounts> {
        self.record("building_structural_totals");
        self.inner
            .building_structural_totals(company, placements)
            .await
    }

    async fn building_floor_details(
        &self,
        company: CompanyId,
        departments: &[DepartmentId],
        desk_limit: usize,
        seat_limit: usize,
        people_limit: usize,
    ) -> AppResult<BuildingFloorDetails> {
        self.record("building_floor_details");
        self.inner
            .building_floor_details(company, departments, desk_limit, seat_limit, people_limit)
            .await
    }

    async fn building_work_snapshot(
        &self,
        company: CompanyId,
        open_floor_desks: &[Uuid],
        summary_placements: &[DeskPlacement],
    ) -> AppResult<BuildingWorkSnapshot> {
        self.record("building_work_snapshot");
        let mut floors: Vec<usize> = summary_placements.iter().map(|p| p.floor).collect();
        floors.sort_unstable();
        floors.dedup();
        self.snapshot_floors.lock().unwrap().push(floors);
        self.inner
            .building_work_snapshot(company, open_floor_desks, summary_placements)
            .await
    }
}

/// Short enough that a test sees several rechecks; the debounce and spacing are production's.
const FAST_RECHECK: RefreshTiming = RefreshTiming {
    recheck: Duration::from_millis(400),
    ..BUILDING_REFRESH
};
/// Longer than one pass (debounce + read): a body quiet this long has nothing more to send.
const QUIET: Duration = Duration::from_millis(1500);

struct BuildingStreamFixture {
    base: Fixture,
    workspace: Arc<DepartmentWorkspace>,
    reads: Arc<RecordingBuildingReads>,
    monitor: Arc<InMemoryMonitor>,
    departments: Arc<DepartmentUseCases>,
    owner: Viewer,
    member: Viewer,
    manager: Viewer,
    manager_principal: PrincipalId,
    floor1_dept: DepartmentId,
    floor1_desk: Uuid,
    /// Office 2's desk, also drawn on floor 1.
    floor1_desk_b: Uuid,
    floor2_desk: Uuid,
    /// Each bound desk's workflow binding.
    bindings: Mutex<HashMap<Uuid, Uuid>>,
    workflow_ver: Uuid,
    agent_id: Uuid,
}

impl BuildingStreamFixture {
    async fn new() -> Option<Self> {
        let base = Fixture::new().await?;
        let departments = base.departments();
        let reads = Arc::new(RecordingBuildingReads {
            inner: base.persistence.clone(),
            calls: Mutex::new(Vec::new()),
            snapshot_floors: Mutex::new(Vec::new()),
        });
        let workspace = Arc::new(DepartmentWorkspace::new(
            departments.clone(),
            Arc::new(
                crate::adapters::persistence::department::PostgresDepartments::new(
                    base.persistence.as_ref().clone(),
                    provisioning_templates(),
                ),
            ),
            base.attention.clone(),
            base.persistence.clone(),
            base.persistence.clone(),
            base.companies.clone(),
            reads.clone(),
        ));
        let company_id = base.company.id;
        let owner_id = base.owner.id;

        let root = departments
            .visible_departments(owner_id, company_id, ArchivedUnits::Exclude)
            .await
            .unwrap()
            .into_iter()
            .find(|d| d.is_root)
            .unwrap();

        // Create 9 offices so office 1 is on floor 1 and office 9 is on floor 2.
        let mut offices = Vec::new();
        for idx in 1..=9 {
            let unit = departments
                .create_department(
                    owner_id,
                    company_id,
                    DepartmentWrite {
                        name: format!("Office {idx}"),
                        slug: format!("office-{idx}"),
                        parent_id: Some(root.id),
                        ..Default::default()
                    },
                    None,
                )
                .await
                .unwrap();
            offices.push(unit);
        }
        let floor1_dept = offices[0].id;
        let floor2_dept = offices[8].id;

        let desk_of = |dept: DepartmentId| {
            let depts = departments.clone();
            async move {
                depts
                    .department_view(owner_id, company_id, dept)
                    .await
                    .unwrap()
                    .desks
                    .into_iter()
                    .find(|d| d.own)
                    .unwrap()
                    .id
            }
        };
        let floor1_desk = desk_of(floor1_dept).await;
        let floor1_desk_b = desk_of(offices[1].id).await;
        let floor2_desk = desk_of(floor2_dept).await;

        let agent_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agents (id, company_id, name, slug, created_by) \
             VALUES ($1, $2, 'Live Bot', 'live-bot', $3)",
        )
        .bind(agent_id)
        .bind(company_id)
        .bind(serde_json::json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
        .execute(base.persistence.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO principals (id, company_id, kind, agent_id, display_label) \
             VALUES ($1, $2, 'agent', $3, 'Live Bot')",
        )
        .bind(Uuid::new_v4())
        .bind(company_id)
        .bind(agent_id)
        .execute(base.persistence.pool())
        .await
        .unwrap();
        let wf_id = Uuid::new_v4();
        let workflow_ver = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO workflow_definitions \
                 (company_id, id, managing_department_id, revision, title, description, source) \
             VALUES ($1, $2, $3, 1, 'Stream Flow', '', '{\"version\":\"1\",\"steps\":{}}')",
        )
        .bind(company_id)
        .bind(wf_id)
        .bind(root.id.as_uuid())
        .execute(base.persistence.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO workflow_versions \
                 (company_id, workflow_id, id, draft_revision, command_key, actor_id, title, \
                  description, source, bundle, content_hash, agent_ids, max_context_bytes, google_tools) \
             VALUES ($1, $2, $3, 1, 'stream-v1', $4, 'Stream Flow', '', '{}', '\\x00'::bytea, $5, $6, 65536, '[]'::jsonb)",
        )
        .bind(company_id)
        .bind(wf_id)
        .bind(workflow_ver)
        .bind(owner_id)
        .bind("1".repeat(64))
        .bind(&[agent_id][..])
        .execute(base.persistence.pool())
        .await
        .unwrap();

        // Plain member (no department manager role on floor 1).
        let (member_uid, _) = company_person(
            base.persistence.as_ref(),
            company_id,
            crate::entities::company_member::CompanyAccessRole::Member,
        )
        .await;
        let member_account = UserPersistence::get_by_id(base.persistence.as_ref(), member_uid)
            .await
            .unwrap()
            .unwrap();

        // Manager of Office 1 (inspects floor1_dept, role can be revoked mid-stream).
        let (manager_uid, manager_principal) = company_person(
            base.persistence.as_ref(),
            company_id,
            crate::entities::company_member::CompanyAccessRole::Member,
        )
        .await;
        let manager_account = UserPersistence::get_by_id(base.persistence.as_ref(), manager_uid)
            .await
            .unwrap()
            .unwrap();
        departments
            .add_member(owner_id, company_id, floor1_dept, manager_principal)
            .await
            .unwrap();
        departments
            .assign_role(
                owner_id,
                company_id,
                floor1_dept,
                DepartmentRoleAssignment {
                    role: DepartmentRole::Lead,
                    principal: manager_principal,
                    decider: false,
                },
            )
            .await
            .unwrap();

        let to_viewer = |u: &crate::entities::user::User| Viewer {
            user_id: u.id,
            email: EmailAddress::from(u.email.clone()),
            email_verified_at: Some(chrono::Utc::now()),
        };
        let owner = to_viewer(&base.owner);

        let fixture = Self {
            base,
            workspace,
            reads,
            monitor: Arc::new(InMemoryMonitor::new()),
            departments,
            owner,
            member: to_viewer(&member_account),
            manager: to_viewer(&manager_account),
            manager_principal,
            floor1_dept,
            floor1_desk,
            floor1_desk_b,
            floor2_desk,
            bindings: Mutex::new(HashMap::new()),
            workflow_ver,
            agent_id,
        };
        for desk in [floor1_desk, floor1_desk_b, floor2_desk] {
            fixture.bind(desk).await;
        }
        Some(fixture)
    }

    /// Bind the fixture's workflow version to `desk_id`, so runs can be seeded on it.
    async fn bind(&self, desk_id: Uuid) {
        let company_id = self.company_id();
        let bid = Uuid::new_v4();
        let mut tx = self.base.persistence.pool().begin().await.unwrap();
        sqlx::query(
            "INSERT INTO workflow_bindings \
                 (company_id, id, state_revision, configuration_revision, active, channel_id, activated_at) \
             VALUES ($1, $2, 1, 1, true, $3, now())",
        )
        .bind(company_id)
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
        .bind(company_id)
        .bind(bid)
        .bind(self.workflow_ver)
        .bind(self.owner.user_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        self.bindings.lock().unwrap().insert(desk_id, bid);
    }

    /// A stream on floor 1 for `viewer`, paced by `timing`.
    async fn open(&self, viewer: &Viewer, events: &MailboxEvents, timing: RefreshTiming) -> Frames {
        let response = open_stream(
            self.state(viewer, events.clone()),
            Query(BuildingEventsQuery {
                company_id: self.company_id(),
                floor: 1,
            }),
            timing,
        )
        .await
        .unwrap()
        .into_response();
        Frames::of(response)
    }

    fn wake(&self, events: &MailboxEvents, desk_id: Uuid) {
        events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
            company_id: self.company_id(),
            target: Some(AddressTarget::Desk(desk_id)),
            thread_id: None,
            run_id: Uuid::new_v4(),
        }));
    }

    /// A fresh full read for `viewer`, as a reconnect would receive it.
    async fn read(&self, viewer: &Viewer) -> BuildingProjection {
        let scope = self
            .workspace
            .scope(viewer, self.company_id(), CompletionWindow::default())
            .await
            .unwrap();
        self.workspace
            .building(&scope, Some(1), None)
            .await
            .unwrap()
    }

    fn company_id(&self) -> Uuid {
        self.base.company.id
    }

    fn state(&self, viewer: &Viewer, events: MailboxEvents) -> BuildingStreamState {
        BuildingStreamState {
            workspace: self.workspace.clone(),
            monitoring: self.monitor.clone(),
            events,
            viewer: viewer.clone(),
        }
    }

    async fn seed_running_run(&self, desk_id: Uuid) -> Uuid {
        let binding_id = self.bindings.lock().unwrap()[&desk_id];
        let run_id = Uuid::new_v4();
        let mut tx = self.base.persistence.pool().begin().await.unwrap();
        sqlx::query(
            "INSERT INTO workflow_bundles (company_id, digest, bundle) \
             SELECT $1, sha256(version.bundle), version.bundle \
             FROM workflow_versions AS version \
             WHERE version.company_id = $1 AND version.id = $2 \
             ON CONFLICT DO NOTHING",
        )
        .bind(self.company_id())
        .bind(self.workflow_ver)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO workflow_root_budgets \
                 (company_id, root_run_id, activations, model_calls, repetitions) \
             VALUES ($1, $2, 100, 100, 100)",
        )
        .bind(self.company_id())
        .bind(run_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO workflow_runs \
                 (company_id, id, binding_id, binding_revision, workflow_id, version_id, \
                  actor_id, trigger_id, correlation_id, bundle_digest, input, params, resources, \
                  max_steps, max_context_bytes, deadline, state, channel_id, knowledge_ceiling, \
                  content_exact) \
             SELECT $1, $2, $3, 1, version.workflow_id, version.id, $4, $5, $6, \
                    sha256(version.bundle), '{}'::jsonb, '{}'::jsonb, '{}'::jsonb, 100, 65536, \
                    now() + interval '1 day', 'running', $7, 9, true \
             FROM workflow_versions AS version \
             WHERE version.company_id = $1 AND version.id = $8",
        )
        .bind(self.company_id())
        .bind(run_id)
        .bind(binding_id)
        .bind(self.owner.user_id)
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(desk_id)
        .bind(self.workflow_ver)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        run_id
    }
}

#[tokio::test]
async fn building_stream_refuses_non_member_on_valid_company_with_not_found() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let suffix = Uuid::new_v4().simple().to_string();
    let email = format!("outsider-{suffix}@example.com");
    f.base
        .persistence
        .create_user(&format!("outsider-{suffix}"), &email, "hash")
        .await
        .unwrap();
    let outsider_account = UserPersistence::get_by_email(f.base.persistence.as_ref(), &email)
        .await
        .unwrap()
        .unwrap();
    let outsider = Viewer {
        user_id: outsider_account.id,
        email: EmailAddress::from(outsider_account.email),
        email_verified_at: Some(chrono::Utc::now()),
    };
    let result = building_events_stream(
        f.state(&outsider, MailboxEvents::new()),
        Query(BuildingEventsQuery {
            company_id: f.company_id(),
            floor: 1,
        }),
    )
    .await;
    assert!(
        matches!(result, Err(AppError::NotFound(_))),
        "outsider must receive 404 for a valid company_id"
    );
}

#[tokio::test]
async fn building_stream_reconciles_render_to_subscribe_gap_and_reconnect_immediately() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();

    // A run starts between HTML render and SSE subscribe (no broadcast event seen by the stream).
    let _missed_before_connect = f.seed_running_run(f.floor1_desk).await;
    let response = building_events_stream(
        f.state(&f.owner, events.clone()),
        Query(BuildingEventsQuery {
            company_id: f.company_id(),
            floor: 1,
        }),
    )
    .await
    .unwrap()
    .into_response();
    let mut frames = Frames::of(response);
    let initial = frames.next().await;
    assert_eq!(initial.event, BUILDING_FLOOR_EVENT);
    let proj: BuildingProjection = serde_json::from_str(&initial.data).unwrap();
    let desk = proj
        .floor
        .units
        .iter()
        .flat_map(|u| u.desks.iter())
        .find(|d| d.id == f.floor1_desk)
        .unwrap();
    assert_eq!(
        desk.work.as_ref().map(|w| w.working),
        Some(1),
        "initial connect must reconcile work opened between render and subscribe"
    );

    // Drop the connection, start another run while disconnected, then reconnect -> immediate
    // `floor` reconciliation delivers both runs without waiting for another broadcast wake.
    drop(frames);
    let _missed_during_drop = f.seed_running_run(f.floor1_desk).await;
    let reconnected = building_events_stream(
        f.state(&f.owner, events),
        Query(BuildingEventsQuery {
            company_id: f.company_id(),
            floor: 1,
        }),
    )
    .await
    .unwrap()
    .into_response();
    let mut frames2 = Frames::of(reconnected);
    let recon_frame = frames2.next().await;
    assert_eq!(recon_frame.event, BUILDING_FLOOR_EVENT);
    let proj2: BuildingProjection = serde_json::from_str(&recon_frame.data).unwrap();
    let desk2 = proj2
        .floor
        .units
        .iter()
        .flat_map(|u| u.desks.iter())
        .find(|d| d.id == f.floor1_desk)
        .unwrap();
    assert_eq!(
        desk2.work.as_ref().map(|w| w.working),
        Some(2),
        "reconnect must reconcile runs opened while disconnected"
    );
}

#[tokio::test]
async fn building_stream_wakes_for_open_floor_desk_and_ignores_other_floors_inboxes_and_companies()
{
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let response = building_events_stream(
        f.state(&f.owner, events.clone()),
        Query(BuildingEventsQuery {
            company_id: f.company_id(),
            floor: 1,
        }),
    )
    .await
    .unwrap()
    .into_response();
    let mut frames = Frames::of(response);
    assert_eq!(frames.next().await.event, BUILDING_FLOOR_EVENT);

    // Seed a run on floor 2, publish wakes for other floor, inbox, and another company: none wake.
    let _r2 = f.seed_running_run(f.floor2_desk).await;
    events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
        company_id: f.company_id(),
        target: Some(AddressTarget::Desk(f.floor2_desk)),
        thread_id: None,
        run_id: Uuid::new_v4(),
    }));
    events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
        company_id: f.company_id(),
        target: Some(AddressTarget::Principal(PrincipalId::new(Uuid::new_v4()))),
        thread_id: None,
        run_id: Uuid::new_v4(),
    }));
    events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
        company_id: Uuid::new_v4(),
        target: Some(AddressTarget::Desk(f.floor1_desk)),
        thread_id: None,
        run_id: Uuid::new_v4(),
    }));

    // Seed an open run on floor 1 and emit a burst of wakes -> coalesced into one `desk` event.
    let run_id = f.seed_running_run(f.floor1_desk).await;
    for _ in 0..3 {
        events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
            company_id: f.company_id(),
            target: Some(AddressTarget::Desk(f.floor1_desk)),
            thread_id: None,
            run_id,
        }));
    }
    let frame = frames.next().await;
    assert_eq!(
        frame.event, BUILDING_DESK_EVENT,
        "expected desk event: {frame:?}"
    );
    let parsed: serde_json::Value = serde_json::from_str(&frame.data).unwrap();
    assert_eq!(parsed["desk_id"], f.floor1_desk.to_string());
    assert_eq!(parsed["work"]["working"], 1);
    assert_eq!(parsed["work"]["open_total"], 1);
    assert_eq!(
        parsed["active_agents"],
        serde_json::json!([f.agent_id.to_string()])
    );
    assert_eq!(parsed["floor_open_work"], 1);
    assert_eq!(parsed["floor_working_agents"], 1);
}

#[tokio::test]
async fn building_stream_resync_and_broadcast_lag_send_floor_event() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let response = building_events_stream(
        f.state(&f.owner, events.clone()),
        Query(BuildingEventsQuery {
            company_id: f.company_id(),
            floor: 1,
        }),
    )
    .await
    .unwrap()
    .into_response();
    let mut frames = Frames::of(response);
    assert_eq!(frames.next().await.event, BUILDING_FLOOR_EVENT);

    // 1. Explicit Resync sends `floor`.
    events.publish(MailboxEvent::Resync);
    let resync_frame = frames.next().await;
    assert_eq!(
        resync_frame.event, BUILDING_FLOOR_EVENT,
        "Resync must emit floor event: {resync_frame:?}"
    );
    let proj: BuildingProjection = serde_json::from_str(&resync_frame.data).unwrap();
    assert_eq!(proj.floor.index, 1);

    // 2. Overflowing the broadcast buffer produces lag -> emits `floor`.
    for _ in 0..=broadcast_capacity_for_tests() + 8 {
        events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
            company_id: Uuid::new_v4(),
            target: None,
            thread_id: None,
            run_id: Uuid::new_v4(),
        }));
    }
    let lag_frame = frames.next().await;
    assert_eq!(
        lag_frame.event, BUILDING_FLOOR_EVENT,
        "broadcast lag must emit floor event: {lag_frame:?}"
    );
}

#[tokio::test]
async fn building_stream_non_inspector_gets_no_work_and_revocation_sends_floor_then_suppresses_desks()
 {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();

    // 1. Plain member inspects no department on floor 1: run change sends nothing, Resync sends
    // `floor` with `work: null` for every desk (ordering proves run wake was ignored).
    let member_resp = building_events_stream(
        f.state(&f.member, events.clone()),
        Query(BuildingEventsQuery {
            company_id: f.company_id(),
            floor: 1,
        }),
    )
    .await
    .unwrap()
    .into_response();
    let mut member_frames = Frames::of(member_resp);
    assert_eq!(member_frames.next().await.event, BUILDING_FLOOR_EVENT);

    let run1 = f.seed_running_run(f.floor1_desk).await;
    events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
        company_id: f.company_id(),
        target: Some(AddressTarget::Desk(f.floor1_desk)),
        thread_id: None,
        run_id: run1,
    }));
    events.publish(MailboxEvent::Resync);
    let member_floor = member_frames.next().await;
    assert_eq!(
        member_floor.event, BUILDING_FLOOR_EVENT,
        "non-inspector must skip desk event and only receive resync floor: {member_floor:?}"
    );
    let member_proj: BuildingProjection = serde_json::from_str(&member_floor.data).unwrap();
    for unit in &member_proj.floor.units {
        for desk in &unit.desks {
            assert!(desk.work.is_none(), "non-inspector must see work: None");
        }
    }

    // 2. Manager initially inspects Office 1, then loses their Lead role mid-stream.
    let mgr_resp = building_events_stream(
        f.state(&f.manager, events.clone()),
        Query(BuildingEventsQuery {
            company_id: f.company_id(),
            floor: 1,
        }),
    )
    .await
    .unwrap()
    .into_response();
    let mut mgr_frames = Frames::of(mgr_resp);
    assert_eq!(mgr_frames.next().await.event, BUILDING_FLOOR_EVENT);

    f.departments
        .clear_role(
            f.owner.user_id,
            f.company_id(),
            f.floor1_dept,
            DepartmentRoleRemoval {
                role: DepartmentRole::Lead,
                principal: f.manager_principal,
                successor: None,
            },
        )
        .await
        .unwrap();

    // Next run wake on floor1_desk triggers re-read -> detects access loss -> emits `floor`
    // without that desk's work.
    let run2 = f.seed_running_run(f.floor1_desk).await;
    events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
        company_id: f.company_id(),
        target: Some(AddressTarget::Desk(f.floor1_desk)),
        thread_id: None,
        run_id: run2,
    }));
    let revoked_frame = mgr_frames.next().await;
    assert_eq!(
        revoked_frame.event, BUILDING_FLOOR_EVENT,
        "access revocation mid-stream must emit floor event: {revoked_frame:?}"
    );
    let revoked_proj: BuildingProjection = serde_json::from_str(&revoked_frame.data).unwrap();
    let desk_after = revoked_proj
        .floor
        .units
        .iter()
        .flat_map(|u| u.desks.iter())
        .find(|d| d.id == f.floor1_desk)
        .unwrap();
    assert!(
        desk_after.work.is_none(),
        "revoked desk must carry no work in floor event"
    );

    // Subsequent run wake on that desk produces NO later `desk` event; the next Resync arrives as
    // the very next frame (`floor`), proving no `desk` event slipped in before it.
    let run3 = f.seed_running_run(f.floor1_desk).await;
    events.publish(MailboxEvent::WorkflowRunChanged(RunScope {
        company_id: f.company_id(),
        target: Some(AddressTarget::Desk(f.floor1_desk)),
        thread_id: None,
        run_id: run3,
    }));
    events.publish(MailboxEvent::Resync);
    let after_revoke_frame = mgr_frames.next().await;
    assert_eq!(
        after_revoke_frame.event, BUILDING_FLOOR_EVENT,
        "revoked manager must receive no later desk event before resync: {after_revoke_frame:?}"
    );

    // 3. Removing company membership closes the stream on next wake.
    crate::use_cases::company_invite::CompanyInvitePersistence::remove_member(
        f.base.persistence.as_ref(),
        crate::use_cases::company_invite::RemoveCompanyMember {
            company_id: f.company_id(),
            actor_id: f.owner.user_id,
            member_user_id: f.manager.user_id,
        },
    )
    .await
    .unwrap();
    events.publish(MailboxEvent::Resync);
    mgr_frames.expect_closed().await;
}

fn desk_of(projection: &BuildingProjection, desk_id: Uuid) -> &OfficeDesk {
    projection
        .floor
        .units
        .iter()
        .flat_map(|unit| unit.desks.iter())
        .find(|desk| desk.id == desk_id)
        .unwrap_or_else(|| panic!("desk {desk_id} is drawn"))
}

/// What the browser does with a frame (`building-view.js`): a `floor` event replaces the document;
/// a `desk` event sets the desk's work and seats and the open floor's counts. Written apart from
/// the stream's mirror, so the comparison with a fresh read checks the stream, not itself.
fn apply_frame(held: &mut BuildingProjection, frame: &Frame) {
    match frame.event.as_str() {
        BUILDING_FLOOR_EVENT => *held = serde_json::from_str(&frame.data).unwrap(),
        BUILDING_DESK_EVENT => {
            let event: serde_json::Value = serde_json::from_str(&frame.data).unwrap();
            let desk_id: Uuid = serde_json::from_value(event["desk_id"].clone()).unwrap();
            let active: Vec<Uuid> = serde_json::from_value(event["active_agents"].clone()).unwrap();
            let count =
                |key: &str| serde_json::from_value::<Option<u64>>(event[key].clone()).unwrap();
            let open = held.floor.index;
            held.floor.open_work = count("floor_open_work");
            held.floor.working_agents = count("floor_working_agents");
            let summary = held
                .building
                .floors
                .iter_mut()
                .find(|f| f.index == open)
                .unwrap();
            summary.open_work = count("floor_open_work");
            summary.working_agents = count("floor_working_agents");
            let desk = held
                .floor
                .units
                .iter_mut()
                .flat_map(|unit| unit.desks.iter_mut())
                .find(|desk| desk.id == desk_id)
                .unwrap();
            desk.work = Some(serde_json::from_value(event["work"].clone()).unwrap());
            for seat in &mut desk.seats {
                seat.active = Some(active.contains(&seat.agent_id));
            }
        }
        _ => {}
    }
}

/// `plan/building-3d/05A.1` (review F1): a change on desk B observed by the read that desk A's wake
/// started is sent, even though B's own wake comes later and finds nothing new. The body is read
/// between the two wakes so they cannot merge into one pass.
#[tokio::test]
async fn building_stream_sends_a_change_seen_in_another_desks_read() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let mut frames = f.open(&f.owner, &events, BUILDING_REFRESH).await;
    assert_eq!(frames.next().await.event, BUILDING_FLOOR_EVENT);

    f.seed_running_run(f.floor1_desk_b).await;
    f.wake(&events, f.floor1_desk);
    let mut received = Vec::new();
    while let Some(frame) = frames.next_within(QUIET).await {
        received.push(frame);
    }
    f.wake(&events, f.floor1_desk_b);
    while let Some(frame) = frames.next_within(QUIET).await {
        received.push(frame);
    }

    let desk_events: Vec<serde_json::Value> = received
        .iter()
        .map(|frame| {
            assert_eq!(frame.event, BUILDING_DESK_EVENT, "{frame:?}");
            serde_json::from_str(&frame.data).unwrap()
        })
        .collect();
    assert_eq!(
        desk_events.len(),
        1,
        "one event, for desk B: {desk_events:?}"
    );
    assert_eq!(desk_events[0]["desk_id"], f.floor1_desk_b.to_string());
    assert_eq!(desk_events[0]["work"]["working"], 1);
    assert_eq!(desk_events[0]["floor_open_work"], 1);
}

/// AGENTS.md (competing claimants): two writers commit runs on two drawn desks at the same time,
/// each publishing its wake, while the stream reads. The document built from the received events
/// equals a fresh full read.
#[tokio::test]
async fn building_stream_with_competing_writers_converges_on_a_fresh_read() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let mut frames = f.open(&f.owner, &events, BUILDING_REFRESH).await;
    let first = frames.next().await;
    let mut held: BuildingProjection = serde_json::from_str(&first.data).unwrap();

    let done = AtomicBool::new(false);
    let writers = async {
        for _ in 0..4 {
            tokio::join!(
                async {
                    f.seed_running_run(f.floor1_desk).await;
                    f.wake(&events, f.floor1_desk);
                },
                async {
                    f.seed_running_run(f.floor1_desk_b).await;
                    f.wake(&events, f.floor1_desk_b);
                },
            );
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        done.store(true, Ordering::SeqCst);
    };
    let reader = async {
        let mut received = 0;
        loop {
            match frames.next_within(QUIET).await {
                Some(frame) => {
                    apply_frame(&mut held, &frame);
                    received += 1;
                }
                None if done.load(Ordering::SeqCst) => break received,
                None => {}
            }
        }
    };
    let ((), received) = tokio::join!(writers, reader);
    assert!(received > 0);

    let fresh = f.read(&f.owner).await;
    for desk in [f.floor1_desk, f.floor1_desk_b] {
        assert_eq!(desk_of(&held, desk), desk_of(&fresh, desk));
        assert_eq!(desk_of(&fresh, desk).work.as_ref().unwrap().working, 4);
    }
    assert_eq!(held.floor.open_work, fresh.floor.open_work);
    assert_eq!(held.floor.working_agents, fresh.floor.working_agents);
    assert_eq!(fresh.floor.open_work, Some(8));
}

/// `plan/building-3d/05A.3`, `05A.6`: a desk wake reads only the open floor's work, through the
/// per-desk and per-floor open-work statements and never the structural or floor-detail reads,
/// and the pass is measured with its outcome and read.
#[tokio::test]
async fn building_stream_wake_reads_only_the_floors_work_and_records_the_refresh() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let mut frames = f.open(&f.owner, &events, BUILDING_REFRESH).await;
    assert_eq!(frames.next().await.event, BUILDING_FLOOR_EVENT);
    f.reads.take();
    f.reads.take_snapshot_floors();

    f.seed_running_run(f.floor1_desk).await;
    f.wake(&events, f.floor1_desk);
    let frame = frames.next().await;
    assert_eq!(frame.event, BUILDING_DESK_EVENT, "{frame:?}");
    let payload: serde_json::Value = serde_json::from_str(&frame.data).unwrap();
    assert!(
        payload.get("origin_desks").is_none(),
        "desk envelope omits duplicate top-level origin_desks: {payload}"
    );
    assert!(
        payload["work"].get("origin_desks").is_some(),
        "work.origin_desks remains the single wire location: {payload}"
    );
    assert_eq!(
        f.reads.take(),
        vec!["building_work_snapshot"],
        "a wake runs one floor-scoped work snapshot and no structural or building-wide read"
    );
    assert_eq!(
        f.reads.take_snapshot_floors(),
        vec![vec![1]],
        "ordinary wake queries only the open floor's placements"
    );
    let stats = f.monitor.get_stats_json();
    let histograms = stats["histograms"].as_object().unwrap();
    assert!(
        histograms
            .iter()
            .any(|(name, value)| name.contains(REFRESH_METRIC)
                && name.contains("outcome=desk")
                && name.contains("read=work")
                && value["count"] == 1),
        "{histograms:?}"
    );
}

/// `plan/building-3d/05A.5`: without any wake, the recheck's full read sends the counts no
/// notification reports: a run on an undrawn desk of the open floor and a run on floor 2.
#[tokio::test]
async fn building_stream_recheck_sends_counts_of_undrawn_desks_and_other_floors() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    // Office 1 owns seven desks; it draws six.
    let mut extra = Vec::new();
    for i in 1..=6 {
        let desk = create_channel(
            &f.base.persistence,
            f.company_id(),
            ChannelWrite {
                name: format!("Office 1 Extra {i}"),
                slug: format!("office-1-extra-{i}"),
                department_id: Some(f.floor1_dept),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .id;
        f.bind(desk).await;
        extra.push(desk);
    }
    let events = MailboxEvents::new();
    let mut frames = f.open(&f.owner, &events, FAST_RECHECK).await;
    let before: BuildingProjection = serde_json::from_str(&frames.next().await.data).unwrap();
    let drawn: Vec<Uuid> = before
        .floor
        .units
        .iter()
        .flat_map(|unit| unit.desks.iter().map(|desk| desk.id))
        .collect();
    let undrawn = *extra.iter().find(|desk| !drawn.contains(desk)).unwrap();
    assert_eq!(before.floor.open_work, Some(0));

    f.seed_running_run(undrawn).await;
    f.seed_running_run(f.floor2_desk).await;
    let after = loop {
        let frame = frames
            .next_named_with_timeout(BUILDING_FLOOR_EVENT, Duration::from_secs(5))
            .await;
        let projection: BuildingProjection = serde_json::from_str(&frame.data).unwrap();
        if projection.building.floors[2].open_work == Some(1) {
            break projection;
        }
    };
    assert_eq!(
        after.floor.open_work,
        Some(1),
        "the undrawn desk's run counts"
    );
    assert_eq!(after.building.floors[1].open_work, Some(1));
    assert_eq!(after.building.open_work, Some(2));
}

/// `plan/building-3d/05A.5`: a lead whose role is removed, with no run event at all, receives a
/// `floor` event without that desk's work from the recheck, and no `desk` event for it later.
#[tokio::test]
async fn building_stream_recheck_revokes_work_without_any_wake() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let mut frames = f.open(&f.manager, &events, FAST_RECHECK).await;
    let first: BuildingProjection = serde_json::from_str(&frames.next().await.data).unwrap();
    assert!(desk_of(&first, f.floor1_desk).work.is_some());

    f.departments
        .clear_role(
            f.owner.user_id,
            f.company_id(),
            f.floor1_dept,
            DepartmentRoleRemoval {
                role: DepartmentRole::Lead,
                principal: f.manager_principal,
                successor: None,
            },
        )
        .await
        .unwrap();
    let revoked = frames
        .next_named_with_timeout(BUILDING_FLOOR_EVENT, Duration::from_secs(5))
        .await;
    let revoked: BuildingProjection = serde_json::from_str(&revoked.data).unwrap();
    assert!(desk_of(&revoked, f.floor1_desk).work.is_none());

    f.seed_running_run(f.floor1_desk).await;
    f.wake(&events, f.floor1_desk);
    assert!(
        frames.next_within(QUIET).await.is_none(),
        "no desk event for a desk the reader no longer inspects"
    );
}

async fn next_floor(frames: &mut Frames) -> BuildingProjection {
    let frame = frames
        .next_named_with_timeout(BUILDING_FLOOR_EVENT, Duration::from_secs(5))
        .await;
    serde_json::from_str(&frame.data).unwrap()
}

/// `plan/building-3d/05A.5` (03A.7 has no trigger for structure): a member added and a lead
/// changed reach the stream through the recheck as `floor` events carrying the change.
#[tokio::test]
async fn building_stream_recheck_sends_people_and_lead_changes() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let mut frames = f.open(&f.owner, &events, FAST_RECHECK).await;
    assert_eq!(frames.next().await.event, BUILDING_FLOOR_EVENT);
    let office = |projection: &BuildingProjection| {
        projection
            .floor
            .units
            .iter()
            .find(|unit| unit.id == f.floor1_dept)
            .cloned()
            .unwrap()
    };

    let (_, newcomer) = company_person(
        f.base.persistence.as_ref(),
        f.company_id(),
        crate::entities::company_member::CompanyAccessRole::Member,
    )
    .await;
    f.departments
        .add_member(f.owner.user_id, f.company_id(), f.floor1_dept, newcomer)
        .await
        .unwrap();
    let joined = next_floor(&mut frames).await;
    assert!(
        office(&joined)
            .people
            .iter()
            .any(|person| person.principal_id == newcomer),
        "the new member is in the office"
    );

    f.departments
        .clear_role(
            f.owner.user_id,
            f.company_id(),
            f.floor1_dept,
            DepartmentRoleRemoval {
                role: DepartmentRole::Lead,
                principal: f.manager_principal,
                successor: None,
            },
        )
        .await
        .unwrap();
    f.departments
        .assign_role(
            f.owner.user_id,
            f.company_id(),
            f.floor1_dept,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: newcomer,
                decider: false,
            },
        )
        .await
        .unwrap();
    loop {
        let projection = next_floor(&mut frames).await;
        if office(&projection)
            .lead
            .is_some_and(|lead| lead.principal_id == newcomer)
        {
            break;
        }
    }
}

/// `plan/building-3d/04` Limits: more than [`FLOOR_RESYNC_AFTER`] drawn desks changing in one pass
/// are sent as one `floor` event, not as desk events.
#[tokio::test]
async fn building_stream_sends_one_floor_event_when_more_than_twenty_desks_change() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let offices: Vec<DepartmentId> = f
        .read(&f.owner)
        .await
        .floor
        .units
        .iter()
        .map(|unit| unit.id)
        .collect();
    // Three more desks in each of seven offices: every one drawn, every one inspected.
    let mut desks = Vec::new();
    for (n, office) in offices.iter().take(7).enumerate() {
        for i in 0..3 {
            let desk = create_channel(
                &f.base.persistence,
                f.company_id(),
                ChannelWrite {
                    name: format!("Busy {n}-{i}"),
                    slug: format!("busy-{n}-{i}"),
                    department_id: Some(*office),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .id;
            f.bind(desk).await;
            desks.push(desk);
        }
    }
    assert!(desks.len() > FLOOR_RESYNC_AFTER);
    let events = MailboxEvents::new();
    let mut frames = f.open(&f.owner, &events, BUILDING_REFRESH).await;
    let first: BuildingProjection = serde_json::from_str(&frames.next().await.data).unwrap();
    for desk in &desks {
        assert!(desk_of(&first, *desk).work.is_some());
        f.seed_running_run(*desk).await;
    }
    f.wake(&events, desks[0]);
    let frame = frames.next().await;
    assert_eq!(frame.event, BUILDING_FLOOR_EVENT, "{frame:?}");
    let floor: BuildingProjection = serde_json::from_str(&frame.data).unwrap();
    assert!(
        desks
            .iter()
            .all(|desk| desk_of(&floor, *desk).work.as_ref().unwrap().working == 1)
    );
    assert!(
        frames.next_within(QUIET).await.is_none(),
        "one event for the pass"
    );
}

fn assert_single_run_snapshot(f: &BuildingStreamFixture, projection: &BuildingProjection) {
    let desk = desk_of(projection, f.floor1_desk);
    let open = desk.work.as_ref().unwrap().open_total;
    assert!(open <= 1);
    let seat = desk
        .seats
        .iter()
        .find(|s| s.agent_id == f.agent_id)
        .unwrap();
    assert_eq!(seat.active, Some(open == 1));
    assert_eq!(projection.floor.open_work, Some(open));
    assert_eq!(projection.floor.working_agents, Some(open));
}

/// Race each commit with a page read and a stream wake. The page can see either state,
/// but the stream must actually deliver each transition before the next write starts.
#[tokio::test]
async fn building_stream_and_page_stay_internally_consistent_under_competing_writers() {
    let Some(f) = BuildingStreamFixture::new().await else {
        return;
    };
    let events = MailboxEvents::new();
    let fast = RefreshTiming {
        debounce: Duration::from_millis(1),
        spacing: Duration::from_millis(1),
        ..BUILDING_REFRESH
    };
    let mut frames = f.open(&f.owner, &events, fast).await;
    let initial = frames.next().await;
    assert_eq!(initial.event, BUILDING_FLOOR_EVENT);
    let mut held: BuildingProjection = serde_json::from_str(&initial.data).unwrap();
    assert_single_run_snapshot(&f, &held);

    let mut running = None;
    for _ in 0..8 {
        f.wake(&events, f.floor1_desk);
        let write = async {
            let next = match running {
                None => Some(f.seed_running_run(f.floor1_desk).await),
                Some(run_id) => {
                    sqlx::query(
                        "UPDATE workflow_runs SET state = 'cancelled', finished_at = now() \
                         WHERE company_id = $1 AND id = $2",
                    )
                    .bind(f.company_id())
                    .bind(run_id)
                    .execute(f.base.persistence.pool())
                    .await
                    .unwrap();
                    None
                }
            };
            f.wake(&events, f.floor1_desk);
            next
        };
        let (next, page, frame) = tokio::join!(write, f.read(&f.owner), frames.next());
        assert_single_run_snapshot(&f, &page);
        apply_frame(&mut held, &frame);
        assert_single_run_snapshot(&f, &held);
        assert_eq!(held.floor.open_work, Some(u64::from(next.is_some())));
        running = next;
    }

    let fresh = f.read(&f.owner).await;
    assert_single_run_snapshot(&f, &fresh);
    assert_eq!(
        desk_of(&held, f.floor1_desk),
        desk_of(&fresh, f.floor1_desk)
    );
    assert_eq!(held.floor.open_work, fresh.floor.open_work);
    assert_eq!(held.floor.working_agents, fresh.floor.working_agents);
}
