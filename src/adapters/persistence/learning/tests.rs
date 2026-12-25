//! Database-backed tests for feedback learning storage, modes, authority, caps, concurrency,
//! and cascades (`plan/.archive/feedback-learning/01-learning-records-and-prompt-layers.md`).
use std::sync::Arc;

use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::{
    adapters::persistence::{
        PostgresPersistence,
        department::PostgresDepartments,
        test_support::{create_channel, provisioning_templates, test_pool},
    },
    application::{
        learning::{
            AddLearning, CAP_REACHED_CODE, CHAIN_CAP_REACHED_CODE, LearningOwnerScope,
            LearningUseCases, SetDepartmentMode, SetDeskMode, SupersedeLearning, limits,
        },
        ports::{
            channel::{ChannelPersistence, ChannelUpdate, ChannelWrite},
            department::{DepartmentEdit, DepartmentRoleAssignment, DepartmentWrite, OpenWork},
        },
        use_cases::{
            company::{CompanyPersistence, CompanyWrite},
            department::DepartmentUseCases,
        },
    },
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        channel::Channel,
        department::{Department, DepartmentId, DepartmentRole},
        learning::{LearningKind, LearningMode, LearningScope, LearningState},
        transport::PrincipalId,
    },
};

struct LearningFixture {
    persistence: PostgresPersistence,
    use_cases: LearningUseCases,
    departments: DepartmentUseCases,
    company: CompanyId,
    owner: Uuid,
    root: DepartmentId,
}

impl LearningFixture {
    async fn new() -> Option<Self> {
        let pool = test_pool().await?;
        Some(Self::on(pool).await)
    }

    async fn on(pool: PgPool) -> Self {
        let persistence = PostgresPersistence::new(pool.clone());
        let suffix = Uuid::new_v4().simple().to_string();
        let owner = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users (id, username, email, password_hash) \
             VALUES ($1, $2, $3, 'hash')",
        )
        .bind(owner)
        .bind(format!("owner-{suffix}"))
        .bind(format!("owner-{suffix}@example.test"))
        .execute(&pool)
        .await
        .unwrap();
        let company = CompanyPersistence::create(
            &persistence,
            owner,
            CompanyWrite {
                name: format!("Learning Co {suffix}"),
                slug: format!("learn-{suffix}"),
                ..CompanyWrite::default()
            },
        )
        .await
        .unwrap();
        let company_uuid = company.id;
        let root_id: Uuid =
            sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root")
                .bind(company_uuid)
                .fetch_one(&pool)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO company_model_connections \
                 (company_id, unit_id, provider, api_key, models, default_for_unit) \
             VALUES ($1, $2, 'openai', 'sk-test-learning', ARRAY['gpt-4o-mini'], true)",
        )
        .bind(company_uuid)
        .bind(root_id)
        .execute(&pool)
        .await
        .unwrap();
        let departments = DepartmentUseCases::new(
            Arc::new(persistence.clone()),
            Arc::new(PostgresDepartments::new(
                persistence.clone(),
                provisioning_templates(),
            )),
        );
        let use_cases = LearningUseCases::new(Arc::new(persistence.clone()));
        Self {
            persistence,
            use_cases,
            departments,
            company: CompanyId::new(company_uuid),
            owner,
            root: DepartmentId::new(root_id),
        }
    }

    fn pool(&self) -> &PgPool {
        self.persistence.pool()
    }

    async fn add_member(&self, role: &str, access_level: AccessLevel) -> (Uuid, PrincipalId) {
        let suffix = Uuid::new_v4().simple().to_string();
        let user_id = Uuid::new_v4();
        let principal_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users (id, username, email, password_hash) \
             VALUES ($1, $2, $3, 'hash')",
        )
        .bind(user_id)
        .bind(format!("member-{suffix}"))
        .bind(format!("member-{suffix}@example.test"))
        .execute(self.pool())
        .await
        .unwrap();
        let mut tx = self.pool().begin().await.unwrap();
        sqlx::query(
            "INSERT INTO principals (id, company_id, kind, user_id, display_label) \
             VALUES ($1, $2, 'person', $3, $4)",
        )
        .bind(principal_id)
        .bind(self.company.as_uuid())
        .bind(user_id)
        .bind(format!("member-{suffix}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO department_members (company_id, department_id, principal_id, root_user_id, access_level) \
             VALUES ($1, $2, $3, $4, $5::smallint)",
        )
        .bind(self.company.as_uuid())
        .bind(self.root.as_uuid())
        .bind(principal_id)
        .bind(user_id)
        .bind(access_level.as_i16())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        if role == "admin" {
            sqlx::query(
                "INSERT INTO department_roles (company_id, department_id, role, principal_id) \
                 VALUES ($1, $2, 'admin', $3)",
            )
            .bind(self.company.as_uuid())
            .bind(self.root.as_uuid())
            .bind(principal_id)
            .execute(self.pool())
            .await
            .unwrap();
        }
        (user_id, PrincipalId::new(principal_id))
    }

    async fn create_dept(
        &self,
        name: &str,
        slug: &str,
        parent: Option<DepartmentId>,
    ) -> Department {
        self.departments
            .create_department(
                self.owner,
                self.company.as_uuid(),
                DepartmentWrite {
                    name: name.into(),
                    slug: slug.into(),
                    parent_id: parent,
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap()
    }

    async fn assign_lead(&self, dept: DepartmentId, principal: PrincipalId) {
        self.departments
            .assign_role(
                self.owner,
                self.company.as_uuid(),
                dept,
                DepartmentRoleAssignment {
                    role: DepartmentRole::Lead,
                    principal,
                    decider: false,
                },
            )
            .await
            .unwrap();
    }

    async fn create_desk(
        &self,
        name: &str,
        slug: &str,
        dept: DepartmentId,
        public: bool,
    ) -> Channel {
        let participants = if public {
            Some(vec!["@public".to_owned()])
        } else {
            None
        };
        create_channel(
            &self.persistence,
            self.company.as_uuid(),
            ChannelWrite {
                name: name.into(),
                description: None,
                slug: slug.into(),
                alias_slugs: vec![],
                participant_emails: participants,
                enabled: true,
                add_3rd_party: true,
                created_by: None,
                department_id: Some(dept),
            },
        )
        .await
        .unwrap()
    }

    async fn create_room(&self, name: &str, _slug: &str, dept: DepartmentId) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO channels (id, company_id, name, access_mode, add_3rd_party, department_id, kind, created_by) \
             VALUES ($1, $2, $3, 'members', false, $4, 'room', \
                     '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
        )
        .bind(id)
        .bind(self.company.as_uuid())
        .bind(name)
        .bind(dept.as_uuid())
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    async fn create_workflow(&self, managing_dept: DepartmentId) -> WorkflowId {
        let id = Uuid::new_v4();
        let source = serde_json::json!({
            "format_version": 1, "workflow_id": id, "entry": "route",
            "input_schema": {"type": "object"}, "parameter_schema": {"type": "object"},
            "output_schema": true, "resources": [],
            "steps": {
                "route": {"type":"ai.classify", "with": {
                    "agent": {"literal": "assistant"}, "context": {"ref": "/input"},
                    "output_schema": {"literal": {"type": "string", "enum": ["billing"]}}
                }, "routes": {"success": "draft"}},
                "draft": {"type": "agent.run", "with": {"agent": {"literal": "assistant"}},
                          "routes": {"success": "$end"}}
            }
        })
        .to_string();
        sqlx::query(
            "INSERT INTO workflow_definitions (company_id, id, managing_department_id, revision, title, description, source) \
             VALUES ($1, $2, $3, 1, 'Test Workflow', 'desc', $4)",
        )
        .bind(self.company.as_uuid())
        .bind(id)
        .bind(managing_dept.as_uuid())
        .bind(source)
        .execute(self.pool())
        .await
        .unwrap();
        WorkflowId::new(id)
    }
}

#[tokio::test]
async fn learning_storage_shapes_bounds_and_public_desk_check() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let sales = f.create_dept("Sales", "sales", None).await;
    let members_desk = f
        .create_desk("Members Desk", "members-desk", sales.id, false)
        .await;
    let public_desk = f
        .create_desk("Public Desk", "public-desk", sales.id, true)
        .await;
    let room = f.create_room("War Room", "war-room", sales.id).await;
    let workflow = f.create_workflow(sales.id).await;

    // Public desk cannot store `auto` via use case or raw SQL.
    let err = f
        .use_cases
        .set_desk_mode(
            f.owner,
            f.company,
            public_desk.id,
            SetDeskMode {
                mode: Some(LearningMode::Auto),
                expected_revision: 0,
                reason: "Try auto on public".into(),
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::BadRequest(_)), "{err:?}");
    let raw_public =
        sqlx::query("UPDATE channels SET learning_mode = 'auto' WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(public_desk.id)
            .execute(f.pool())
            .await;
    assert!(
        raw_public.is_err(),
        "DB CHECK must reject auto on public desk"
    );

    // Flipping an `auto` members desk to `public` via ChannelPersistence::update is refused cleanly.
    f.use_cases
        .set_desk_mode(
            f.owner,
            f.company,
            members_desk.id,
            SetDeskMode {
                mode: Some(LearningMode::Auto),
                expected_revision: 0,
                reason: "Enable auto on internal desk".into(),
            },
        )
        .await
        .unwrap();
    let flip = ChannelPersistence::update(
        &f.persistence,
        ChannelUpdate {
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            company_id: f.company.as_uuid(),
            channel_id: members_desk.id,
            write: ChannelWrite {
                name: members_desk.name.clone(),
                description: None,
                slug: members_desk.slug.as_str().to_owned(),
                alias_slugs: vec![],
                participant_emails: Some(vec!["@public".to_owned()]),
                enabled: true,
                add_3rd_party: true,
                created_by: None,
                department_id: Some(sales.id),
            },
        },
    )
    .await;
    assert!(
        matches!(flip, Err(AppError::BadRequest(_))),
        "making an auto desk public must fail with BadRequest: {flip:?}"
    );

    // Room refuses learning mode and desk learnings (both via use case and raw SQL trigger).
    let room_mode = sqlx::query(
        "UPDATE channels SET learning_mode = 'review' WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(room)
    .execute(f.pool())
    .await;
    assert!(room_mode.is_err(), "DB CHECK must reject mode on room");
    let room_learning = sqlx::query(
        "INSERT INTO learnings (id, company_id, scope, channel_id, kind, text, origin, created_by) \
         VALUES ($1, $2, 'desk', $3, 'rule', 'No room rule', 'manual', \
                 '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(Uuid::new_v4())
    .bind(f.company.as_uuid())
    .bind(room)
    .execute(f.pool())
    .await;
    assert!(
        room_learning.is_err(),
        "trigger must reject desk learning on room"
    );

    // Text/label bounds and scope/kind shapes.
    assert!(matches!(
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: sales.id
                    },
                    kind: LearningKind::Rule,
                    text: "x".repeat(limits::MAX_LEARNING_TEXT_BYTES + 1),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk {
                        channel_id: members_desk.id
                    },
                    kind: LearningKind::Example,
                    text: "Example on desk".into(),
                    label: Some("billing".into()),
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: workflow,
                        step_key: "route".into()
                    },
                    kind: LearningKind::Example,
                    text: "Overlong label".into(),
                    label: Some("l".repeat(limits::MAX_EXAMPLE_LABEL_BYTES + 1)),
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await,
        Err(AppError::BadRequest(_))
    ));

    // Immutability trigger: rows never change except retirement, and retired rows are frozen.
    let created = f
        .use_cases
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: sales.id,
                },
                kind: LearningKind::Rule,
                text: "Always verify VAT ID".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let mutate_text =
        sqlx::query("UPDATE learnings SET text = 'Mutated' WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(created.id.as_uuid())
            .execute(f.pool())
            .await;
    assert!(
        mutate_text.is_err(),
        "immutability trigger must reject text edit"
    );

    f.use_cases
        .retire_manual(f.owner, f.company, created.id, None)
        .await
        .unwrap();
    let unretire = sqlx::query(
        "UPDATE learnings SET state = 'active', retired_at = NULL, retired_by = NULL, retired_reason = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(created.id.as_uuid())
    .execute(f.pool())
    .await;
    assert!(
        unretire.is_err(),
        "immutability trigger must reject un-retiring"
    );
}

#[tokio::test]
async fn learning_effective_mode_resolution() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let ops = f.create_dept("Ops", "ops", None).await;
    let internal = f.create_desk("Internal", "internal", ops.id, false).await;
    let public = f.create_desk("Public", "public", ops.id, true).await;
    let room = f.create_room("Room", "room", ops.id).await;

    // Default off.
    assert_eq!(
        f.use_cases
            .effective_desk_mode(f.company, internal.id)
            .await
            .unwrap(),
        Some(LearningMode::Off)
    );
    // Set department to auto: internal desk inherits auto, public desk reads as review, room stays off.
    f.use_cases
        .set_department_mode(
            f.owner,
            f.company,
            ops.id,
            SetDepartmentMode {
                mode: LearningMode::Auto,
                expected_revision: 0,
                reason: "Enable auto for ops".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        f.use_cases
            .effective_desk_mode(f.company, internal.id)
            .await
            .unwrap(),
        Some(LearningMode::Auto)
    );
    assert_eq!(
        f.use_cases
            .effective_desk_mode(f.company, public.id)
            .await
            .unwrap(),
        Some(LearningMode::Review)
    );
    assert_eq!(
        f.use_cases
            .effective_desk_mode(f.company, room)
            .await
            .unwrap(),
        Some(LearningMode::Off)
    );
    // Desk override to off takes precedence over department auto.
    f.use_cases
        .set_desk_mode(
            f.owner,
            f.company,
            internal.id,
            SetDeskMode {
                mode: Some(LearningMode::Off),
                expected_revision: 0,
                reason: "Pause this desk".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        f.use_cases
            .effective_desk_mode(f.company, internal.id)
            .await
            .unwrap(),
        Some(LearningMode::Off)
    );
}

#[tokio::test]
async fn learning_mode_revision_and_audit() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let ops = f.create_dept("Ops", "ops", None).await;
    let desk = f.create_desk("Ops Desk", "ops-desk", ops.id, false).await;

    // Blank and >500-char reason refused.
    assert!(matches!(
        f.use_cases
            .set_department_mode(
                f.owner,
                f.company,
                ops.id,
                SetDepartmentMode {
                    mode: LearningMode::Review,
                    expected_revision: 0,
                    reason: "   ".into(),
                },
            )
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        f.use_cases
            .set_department_mode(
                f.owner,
                f.company,
                ops.id,
                SetDepartmentMode {
                    mode: LearningMode::Review,
                    expected_revision: 0,
                    reason: "r".repeat(limits::MAX_MODE_REASON_CHARS + 1),
                },
            )
            .await,
        Err(AppError::BadRequest(_))
    ));

    // Valid change bumps revision and persists audit metadata; stale revision gets 409 Conflict.
    let updated = f
        .use_cases
        .set_department_mode(
            f.owner,
            f.company,
            ops.id,
            SetDepartmentMode {
                mode: LearningMode::Review,
                expected_revision: 0,
                reason: "Start review pilot".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.revision, 1);
    assert_eq!(updated.mode, LearningMode::Review);
    let change = updated.changed.expect("mode change audit must be recorded");
    assert_eq!(change.changed_by, f.owner);
    assert_eq!(change.reason, "Start review pilot");

    let stale = f
        .use_cases
        .set_department_mode(
            f.owner,
            f.company,
            ops.id,
            SetDepartmentMode {
                mode: LearningMode::Auto,
                expected_revision: 0,
                reason: "Stale revision".into(),
            },
        )
        .await;
    assert!(matches!(stale, Err(AppError::Conflict(_))), "{stale:?}");

    // Archiving department refuses further mode changes and rule adds even for owner.
    f.departments
        .archive_department(f.owner, f.company.as_uuid(), ops.id, OpenWork::Refuse)
        .await
        .unwrap();
    assert!(matches!(
        f.use_cases
            .set_department_mode(
                f.owner,
                f.company,
                ops.id,
                SetDepartmentMode {
                    mode: LearningMode::Off,
                    expected_revision: 1,
                    reason: "Should fail on archived".into(),
                },
            )
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        f.use_cases
            .set_desk_mode(
                f.owner,
                f.company,
                desk.id,
                SetDeskMode {
                    mode: Some(LearningMode::Review),
                    expected_revision: 0,
                    reason: "Should fail on archived desk".into(),
                },
            )
            .await,
        Err(AppError::BadRequest(_))
    ));
}

#[tokio::test]
async fn learning_authority_and_level_redaction() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let parent = f.create_dept("Revenue", "revenue", None).await;
    let child = f.create_dept("Billing", "billing", Some(parent.id)).await;
    let child_desk = f
        .create_desk("Billing Desk", "billing-desk", child.id, false)
        .await;
    let workflow = f.create_workflow(child.id).await;

    let (parent_head, parent_head_p) = f.add_member("member", AccessLevel::L2).await;
    let (child_lead, child_lead_p) = f.add_member("member", AccessLevel::L2).await;
    let (member, _) = f.add_member("member", AccessLevel::L9).await;
    f.assign_lead(parent.id, parent_head_p).await;
    f.assign_lead(child.id, child_lead_p).await;

    // Non-manager gets 404 everywhere.
    assert!(matches!(
        f.use_cases
            .department_overview(member, f.company, child.id)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .desk_overview(member, f.company, child_desk.id)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .workflow_overview(member, f.company, workflow)
            .await,
        Err(AppError::NotFound(_))
    ));

    // Child lead cannot manage parent department.
    assert!(matches!(
        f.use_cases
            .department_overview(child_lead, f.company, parent.id)
            .await,
        Err(AppError::NotFound(_))
    ));

    // Parent head manages child department, child desk, and child's workflow step learnings.
    let added = f
        .use_cases
        .add_manual(
            parent_head,
            f.company,
            AddLearning {
                scope: LearningScope::Desk {
                    channel_id: child_desk.id,
                },
                kind: LearningKind::Rule,
                text: "Always include invoice number".into(),
                label: None,
                access_level: AccessLevel::L2,
            },
        )
        .await
        .unwrap();
    assert_eq!(added.text.as_deref(), Some("Always include invoice number"));
    f.use_cases
        .add_manual(
            parent_head,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: workflow,
                    step_key: "route".into(),
                },
                kind: LearningKind::Example,
                text: "Duplicate charge".into(),
                label: Some("billing".into()),
                access_level: AccessLevel::L1,
            },
        )
        .await
        .unwrap();

    // Owner adds a level-6 rule; level-2 child_lead sees a restricted placeholder and gets 403 on
    // add(L6), supersede, and retire.
    let secret_rule = f
        .use_cases
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: child.id,
                },
                kind: LearningKind::Rule,
                text: "Board-level escalation threshold is 50k".into(),
                label: None,
                access_level: AccessLevel::L6,
            },
        )
        .await
        .unwrap();
    let overview = f
        .use_cases
        .department_overview(child_lead, f.company, child.id)
        .await
        .unwrap();
    assert_eq!(overview.active.len(), 1);
    assert!(overview.active[0].restricted);
    assert!(overview.active[0].text.is_none());
    assert!(overview.active[0].label.is_none());
    assert_eq!(overview.active[0].access_level, AccessLevel::L6);

    assert!(matches!(
        f.use_cases
            .add_manual(
                child_lead,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: child.id
                    },
                    kind: LearningKind::Rule,
                    text: "Too high".into(),
                    label: None,
                    access_level: AccessLevel::L6,
                },
            )
            .await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        f.use_cases
            .supersede_manual(
                child_lead,
                f.company,
                secret_rule.id,
                None,
                SupersedeLearning {
                    text: "Lowered".into(),
                    label: None,
                    access_level: Some(AccessLevel::L1),
                },
            )
            .await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        f.use_cases
            .retire_manual(child_lead, f.company, secret_rule.id, None)
            .await,
        Err(AppError::Forbidden(_))
    ));

    // F1: expected_owner mismatch refuses supersede & retire with 404 without mutating row.
    assert!(matches!(
        f.use_cases
            .retire_manual(
                f.owner,
                f.company,
                secret_rule.id,
                Some(LearningOwnerScope::Department(parent.id)),
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .supersede_manual(
                f.owner,
                f.company,
                secret_rule.id,
                Some(LearningOwnerScope::Desk(child_desk.id)),
                SupersedeLearning {
                    text: "Wrong owner".into(),
                    label: None,
                    access_level: None,
                },
            )
            .await,
        Err(AppError::NotFound(_))
    ));

    // F4 + S1: omitting access_level preserves existing L6, and blank label normalizes to None.
    let preserved = f
        .use_cases
        .supersede_manual(
            f.owner,
            f.company,
            secret_rule.id,
            Some(LearningOwnerScope::Department(child.id)),
            SupersedeLearning {
                text: "Updated board threshold is 75k".into(),
                label: Some("   ".into()),
                access_level: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(preserved.access_level, AccessLevel::L6);
    assert_eq!(
        preserved.text.as_deref(),
        Some("Updated board threshold is 75k")
    );

    // AC4 active-binding rule (`01` B.2): workflow managed by Dept A with an active binding on
    // Dept B's desk grants step-learning management to Dept B's lead and denies Dept A's lead.
    let dept_a = f.create_dept("Design", "design", None).await;
    let dept_b = f.create_dept("Operations", "operations", None).await;
    let desk_b = f
        .create_desk("Ops Desk", "ops-desk", dept_b.id, false)
        .await;
    let (lead_a, lead_a_p) = f.add_member("member", AccessLevel::L4).await;
    let (lead_b, lead_b_p) = f.add_member("member", AccessLevel::L4).await;
    f.assign_lead(dept_a.id, lead_a_p).await;
    f.assign_lead(dept_b.id, lead_b_p).await;
    let bound_wf = f.create_workflow(dept_a.id).await;
    let version_id = Uuid::new_v4();
    let binding_id = Uuid::new_v4();
    let content_hash = format!("{:064x}", 1u64);
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query(
        "INSERT INTO workflow_versions \
             (company_id, workflow_id, id, draft_revision, command_key, actor_id, title, \
              description, source, bundle, content_hash, agent_ids, max_context_bytes, google_tools) \
         VALUES ($1, $2, $3, 1, 'bound-wf', $4, 'Bound WF', '', 'steps: {triage: {type: agent.run}}', '\\x00'::bytea, \
                 $5, ARRAY[]::uuid[], 1024, '[]'::jsonb)",
    )
    .bind(f.company.as_uuid())
    .bind(bound_wf.as_uuid())
    .bind(version_id)
    .bind(f.owner)
    .bind(&content_hash)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_bindings \
             (company_id, id, state_revision, configuration_revision, active, channel_id, activated_at) \
         VALUES ($1, $2, 1, 1, true, $3, clock_timestamp())",
    )
    .bind(f.company.as_uuid())
    .bind(binding_id)
    .bind(desk_b.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_binding_revisions \
             (company_id, binding_id, revision, version_id, params, resources, actor_id, run_as_user_id) \
         VALUES ($1, $2, 1, $3, '{}'::jsonb, '{}'::jsonb, $4, $4)",
    )
    .bind(f.company.as_uuid())
    .bind(binding_id)
    .bind(version_id)
    .bind(f.owner)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Dept B lead (active binding owner) can list and add step learnings.
    let bound_rule = f
        .use_cases
        .add_manual(
            lead_b,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: bound_wf,
                    step_key: "triage".into(),
                },
                kind: LearningKind::Rule,
                text: "Ops triage rule".into(),
                label: None,
                access_level: AccessLevel::L2,
            },
        )
        .await
        .unwrap();
    assert_eq!(bound_rule.text.as_deref(), Some("Ops triage rule"));
    assert_eq!(
        f.use_cases
            .workflow_overview(lead_b, f.company, bound_wf)
            .await
            .unwrap()
            .active
            .len(),
        1
    );
    // Dept A lead (managing_department_id only, no active binding) gets 404.
    assert!(matches!(
        f.use_cases
            .workflow_overview(lead_a, f.company, bound_wf)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .add_manual(
                lead_a,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: bound_wf,
                        step_key: "triage".into(),
                    },
                    kind: LearningKind::Rule,
                    text: "Denied".into(),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await,
        Err(AppError::NotFound(_))
    ));

    // Cross-tenant 404 across department, desk, workflow, supersede, and retire.
    let foreign = LearningFixture::new().await.unwrap();
    assert!(matches!(
        f.use_cases
            .department_overview(foreign.owner, foreign.company, child.id)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .desk_overview(foreign.owner, foreign.company, child_desk.id)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .workflow_overview(foreign.owner, foreign.company, bound_wf)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .set_desk_mode(
                foreign.owner,
                foreign.company,
                child_desk.id,
                SetDeskMode {
                    mode: Some(LearningMode::Review),
                    expected_revision: 0,
                    reason: "cross tenant".into(),
                },
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .supersede_manual(
                foreign.owner,
                foreign.company,
                preserved.id,
                None,
                SupersedeLearning {
                    text: "hijack".into(),
                    label: None,
                    access_level: None,
                },
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .retire_manual(foreign.owner, foreign.company, preserved.id, None)
            .await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn learning_caps_and_chain_cap_deep_descendant() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let d1 = f.create_dept("D1", "d1", None).await;
    let d2 = f.create_dept("D2", "d2", Some(d1.id)).await;
    let d3 = f
        .create_dept("DeepestLeaf", "deepest-leaf", Some(d2.id))
        .await;
    let desk = f.create_desk("Cap Desk", "cap-desk", d3.id, false).await;
    let workflow = f.create_workflow(d3.id).await;

    // Fill root (12), d1 (6), d3 (6) -> total along root->d1->d2->d3 is 24.
    for i in 0..limits::MAX_DEPARTMENT_RULES {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: f.root,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Root rule {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    // 13th root rule hits scope cap.
    let err = f
        .use_cases
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: f.root,
                },
                kind: LearningKind::Rule,
                text: "13th root rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains(CAP_REACHED_CODE), "{err:?}");

    for i in 0..6 {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: d1.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("D1 rule {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: d3.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("D3 rule {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    // Adding a rule to d2 breaks chain cap (12 + 6 + 1 + 6 = 25) and names DeepestLeaf!
    let chain_err = f
        .use_cases
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: d2.id,
                },
                kind: LearningKind::Rule,
                text: "Overflow chain".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap_err();
    let msg = chain_err.to_string();
    assert!(
        msg.contains(CHAIN_CAP_REACHED_CODE) && msg.contains("DeepestLeaf"),
        "{msg}"
    );

    // Reparenting a sibling with 1 rule under d3 would exceed 24 and is refused.
    let sibling = f.create_dept("Sibling", "sibling", None).await;
    f.use_cases
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: sibling.id,
                },
                kind: LearningKind::Rule,
                text: "Sibling rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let reparent_err = f
        .departments
        .update_department(
            f.owner,
            f.company.as_uuid(),
            sibling.id,
            DepartmentEdit {
                parent_id: Some(Some(d3.id)),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(
        reparent_err.to_string().contains(CHAIN_CAP_REACHED_CODE),
        "{reparent_err:?}"
    );

    // Desk cap (20) and step caps (10 rules, 20 examples).
    for i in 0..limits::MAX_DESK_RULES {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk {
                        channel_id: desk.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Desk rule {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    assert!(
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk {
                        channel_id: desk.id,
                    },
                    kind: LearningKind::Rule,
                    text: "21st desk rule".into(),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap_err()
            .to_string()
            .contains(CAP_REACHED_CODE)
    );
    for i in 0..limits::MAX_STEP_RULES {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: workflow,
                        step_key: "route".into(),
                    },
                    kind: LearningKind::Rule,
                    text: format!("Step rule {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    assert!(
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: workflow,
                        step_key: "route".into(),
                    },
                    kind: LearningKind::Rule,
                    text: "11th step rule".into(),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap_err()
            .to_string()
            .contains(CAP_REACHED_CODE)
    );
    for i in 0..limits::MAX_STEP_EXAMPLES {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: workflow,
                        step_key: "route".into(),
                    },
                    kind: LearningKind::Example,
                    text: format!("Sample {i}"),
                    label: Some("billing".into()),
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    assert!(
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: workflow,
                        step_key: "route".into(),
                    },
                    kind: LearningKind::Example,
                    text: "21st example".into(),
                    label: Some("billing".into()),
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap_err()
            .to_string()
            .contains(CAP_REACHED_CODE)
    );
}

#[tokio::test]
async fn learning_competing_adds_for_last_slot() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let dept = f.create_dept("RaceDept", "race-dept", None).await;
    let desk = f.create_desk("RaceDesk", "race-desk", dept.id, false).await;

    // 1. Race on 12th department slot.
    for i in 0..(limits::MAX_DEPARTMENT_RULES - 1) {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Dept seed {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for idx in 0..2 {
        let uc = f.use_cases.clone();
        let b = barrier.clone();
        let owner = f.owner;
        let company = f.company;
        let dept_id = dept.id;
        handles.push(tokio::spawn(async move {
            b.wait().await;
            uc.add_manual(
                owner,
                company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept_id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Dept racer {idx}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
        }));
    }
    let mut ok = 0;
    let mut cap_err = 0;
    for h in handles {
        match h.await.unwrap() {
            Ok(_) => ok += 1,
            Err(e) if e.to_string().contains(CAP_REACHED_CODE) => cap_err += 1,
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
    assert_eq!(
        (ok, cap_err),
        (1, 1),
        "exactly one department racer must win"
    );

    // 2. Race on 20th desk slot.
    for i in 0..(limits::MAX_DESK_RULES - 1) {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk {
                        channel_id: desk.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Desk seed {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for idx in 0..2 {
        let uc = f.use_cases.clone();
        let b = barrier.clone();
        let owner = f.owner;
        let company = f.company;
        let cid = desk.id;
        handles.push(tokio::spawn(async move {
            b.wait().await;
            uc.add_manual(
                owner,
                company,
                AddLearning {
                    scope: LearningScope::Desk { channel_id: cid },
                    kind: LearningKind::Rule,
                    text: format!("Desk racer {idx}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
        }));
    }
    let mut ok = 0;
    let mut cap_err = 0;
    for h in handles {
        match h.await.unwrap() {
            Ok(_) => ok += 1,
            Err(e) if e.to_string().contains(CAP_REACHED_CODE) => cap_err += 1,
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
    assert_eq!((ok, cap_err), (1, 1), "exactly one desk racer must win");

    // 3. Race on 24th chain-cap slot across Root (11 rules) + Child (12 rules already).
    for i in 0..11 {
        f.use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: f.root,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Root chain seed {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    let leaf = f.create_dept("RaceLeaf", "race-leaf", Some(dept.id)).await;
    // Root has 11, dept has 12 -> total 23 along Root->dept->leaf. Race Root + leaf simultaneously!
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let uc1 = f.use_cases.clone();
    let uc2 = f.use_cases.clone();
    let b1 = barrier.clone();
    let b2 = barrier.clone();
    let (owner, company, root_id, leaf_id) = (f.owner, f.company, f.root, leaf.id);
    let h1 = tokio::spawn(async move {
        b1.wait().await;
        uc1.add_manual(
            owner,
            company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: root_id,
                },
                kind: LearningKind::Rule,
                text: "Root 12th racing leaf".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
    });
    let h2 = tokio::spawn(async move {
        b2.wait().await;
        uc2.add_manual(
            owner,
            company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: leaf_id,
                },
                kind: LearningKind::Rule,
                text: "Leaf 1st racing root".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
    });
    let r1 = h1.await.unwrap();
    let r2 = h2.await.unwrap();
    let successes = [r1.is_ok(), r2.is_ok()].into_iter().filter(|b| *b).count();
    assert_eq!(
        successes, 1,
        "chain cap race must allow exactly 1: r1={r1:?}, r2={r2:?}"
    );
}

#[tokio::test]
async fn learning_supersede_racing_retire() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let dept = f.create_dept("EditRace", "edit-race", None).await;
    let initial = f
        .use_cases
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Original rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let uc1 = f.use_cases.clone();
    let uc2 = f.use_cases.clone();
    let b1 = barrier.clone();
    let b2 = barrier.clone();
    let (owner, company, lid) = (f.owner, f.company, initial.id);
    let h_sup = tokio::spawn(async move {
        b1.wait().await;
        uc1.supersede_manual(
            owner,
            company,
            lid,
            None,
            SupersedeLearning {
                text: "Edited rule".into(),
                label: None,
                access_level: Some(AccessLevel::PUBLIC),
            },
        )
        .await
    });
    let h_ret = tokio::spawn(async move {
        b2.wait().await;
        uc2.retire_manual(owner, company, lid, None).await
    });
    let r_sup = h_sup.await.unwrap();
    let r_ret = h_ret.await.unwrap();
    match (r_sup, r_ret) {
        (Ok(new_row), Err(AppError::Conflict(_))) => {
            assert_eq!(new_row.replaces_id, Some(initial.id));
            assert!(matches!(new_row.state, LearningState::Active));
        }
        (Err(AppError::Conflict(_)), Ok(retired)) => {
            assert!(!retired.state.is_active());
        }
        other => panic!("expected exactly one winner and one conflict, got {other:?}"),
    }
}

#[tokio::test]
async fn learning_cascades_on_owner_deletion() {
    let Some(f) = LearningFixture::new().await else {
        return;
    };
    let dept = f.create_dept("TempDept", "temp-dept", None).await;
    let desk = f.create_desk("TempDesk", "temp-desk", dept.id, false).await;
    let workflow = f.create_workflow(dept.id).await;

    // Seed superseded chains (L2.replaces_id = L1.id) on department, desk, and workflow.
    for scope in [
        LearningScope::Department {
            department_id: dept.id,
        },
        LearningScope::Desk {
            channel_id: desk.id,
        },
        LearningScope::Step {
            workflow_id: workflow,
            step_key: "draft".into(),
        },
    ] {
        let l1 = f
            .use_cases
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope,
                    kind: LearningKind::Rule,
                    text: "V1 rule".into(),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        f.use_cases
            .supersede_manual(
                f.owner,
                f.company,
                l1.id,
                None,
                SupersedeLearning {
                    text: "V2 rule".into(),
                    label: None,
                    access_level: Some(AccessLevel::PUBLIC),
                },
            )
            .await
            .unwrap();
    }

    // Delete desk -> cascades its 2 learnings cleanly.
    sqlx::query("DELETE FROM channels WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(desk.id)
        .execute(f.pool())
        .await
        .unwrap();
    let desk_left: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM learnings WHERE company_id = $1 AND scope = 'desk'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(desk_left, 0);

    // Delete workflow -> cascades its 2 learnings cleanly.
    sqlx::query("DELETE FROM workflow_definitions WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(workflow.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let wf_left: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM learnings WHERE company_id = $1 AND scope = 'step'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(wf_left, 0);

    // Delete department (first clearing its auto-provisioned team room channel, which has RESTRICT)
    // -> cascades its 2 learnings cleanly.
    sqlx::query("DELETE FROM channels WHERE company_id = $1 AND department_id = $2")
        .bind(f.company.as_uuid())
        .bind(dept.id.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    sqlx::query("DELETE FROM departments WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(dept.id.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let dept_left: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM learnings WHERE company_id = $1 AND department_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(dept_left, 0);

    // Seed a superseded chain on the root department and delete the whole company -> cascades cleanly.
    let root_l1 = f
        .use_cases
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: f.root,
                },
                kind: LearningKind::Rule,
                text: "Root v1 rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    f.use_cases
        .supersede_manual(
            f.owner,
            f.company,
            root_l1.id,
            None,
            SupersedeLearning {
                text: "Root v2 rule".into(),
                label: None,
                access_level: Some(AccessLevel::PUBLIC),
            },
        )
        .await
        .unwrap();
    CompanyPersistence::delete(&f.persistence, f.company.as_uuid())
        .await
        .unwrap();
    let company_left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM learnings WHERE company_id = $1")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(company_left, 0);
}
