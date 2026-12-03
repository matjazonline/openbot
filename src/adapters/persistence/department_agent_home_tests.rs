//! `agent_home_`, `agent_home_takeover_`, `agent_home_competing_` (plan 11 02A–02B): an agent is a
//! member of exactly one unit, its home; only a person who manages it places it anywhere, and its
//! management, reach and desk-less run unit follow the home.
use super::*;
use crate::application::agent::{
    AgentPublicationKey, AgentPublicationScope, AgentPublications, PublishAgent,
};
use crate::application::ports::administration::{
    AdministrationPersistence, ManagementRole, ManagementTarget,
};
use crate::application::ports::department::OpenWork;
use crate::entities::agent_capability::AgentId;
use crate::use_cases::agent::{AgentPlacement, AgentWrite};

/// Every unit `principal` is a member of.
async fn homes(f: &Departments, principal: PrincipalId) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT department_id FROM department_members WHERE company_id = $1 AND principal_id = $2",
    )
    .bind(f.company)
    .bind(principal.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap()
}

async fn root(f: &Departments) -> Uuid {
    sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root")
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn agent_of(f: &Departments, principal: PrincipalId) -> AgentId {
    AgentId::new(
        sqlx::query_scalar("SELECT agent_id FROM principals WHERE company_id = $1 AND id = $2")
            .bind(f.company)
            .bind(principal.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap(),
    )
}

/// A company agent `actor` creates, in `unit` when one is named.
async fn create_agent(
    f: &Departments,
    actor: Uuid,
    slug: &str,
    unit: Option<DepartmentId>,
) -> AppResult<PrincipalId> {
    crate::adapters::persistence::test_support::company_agents(&f.persistence)
        .create(
            WorkflowActor::authenticated(actor).unwrap(),
            CompanyId::new(f.company),
            AgentWrite {
                name: format!("Agent {slug}"),
                slug: slug.into(),
                ..AgentWrite::default()
            },
            unit.map(|department| AgentPlacement {
                department,
                role: None,
            }),
        )
        .await
        .map(|created| created.principal_id)
}

async fn lead(f: &Departments, unit: DepartmentId, who: PrincipalId) {
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            unit,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: who,
                decider: false,
            },
        )
        .await
        .unwrap();
}

async fn manages_agent(f: &Departments, user: Uuid, agent: AgentId) -> Option<ManagementRole> {
    f.persistence
        .management_role(
            user,
            CompanyId::new(f.company),
            ManagementTarget::Agent(agent),
        )
        .await
        .unwrap()
}

async fn reaches(f: &Departments, agent: AgentId, unit: Uuid) -> bool {
    sqlx::query_scalar("SELECT agent_reaches($1, $2, $3)")
        .bind(f.company)
        .bind(agent.as_uuid())
        .bind(unit)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

/// Whether `principal` holds any grant on a desk of `unit`.
async fn granted(f: &Departments, unit: Uuid, principal: PrincipalId) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channel_principal_grants AS grant_row \
           JOIN channels AS desk ON desk.company_id = grant_row.company_id AND desk.id = grant_row.channel_id \
          WHERE grant_row.company_id = $1 AND desk.department_id = $2 AND desk.kind = 'desk' \
            AND grant_row.principal_id = $3)",
    )
    .bind(f.company)
    .bind(unit)
    .bind(principal.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

/// The unit a desk-less run of the agent works in.
async fn run_units(f: &Departments, principal: PrincipalId) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT department FROM workflow_target_departments($1, NULL, $2) AS department",
    )
    .bind(f.company)
    .bind(principal.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap()
}

/// `workflow_definition_management_role` over the agent's own direct workflow.
async fn manages_agent_workflow(f: &Departments, user: Uuid, principal: PrincipalId) -> bool {
    let role: Option<String> = sqlx::query_scalar(
        "SELECT workflow_definition_management_role($1, $2, version.workflow_id) \
         FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id = binding.company_id \
          AND configuration.binding_id = binding.id AND configuration.revision = binding.configuration_revision \
         JOIN workflow_versions AS version ON version.company_id = configuration.company_id \
          AND version.id = configuration.version_id \
         WHERE binding.company_id = $2 AND binding.principal_id = $3 AND binding.active LIMIT 1",
    )
    .bind(user)
    .bind(f.company)
    .bind(principal.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    role.is_some()
}

async fn history(f: &Departments, unit: DepartmentId) -> Vec<String> {
    f.use_cases
        .administration_history(f.owner, f.company, unit)
        .await
        .unwrap()
        .into_iter()
        .map(|entry| format!("{:?}", entry.action))
        .collect()
}

/// One membership in the database; creation without a unit lands on the root, with a unit there;
/// a move needs both managers and replaces the home; removal is refused everywhere; deleting the
/// home moves the agent to the parent.
#[tokio::test]
async fn agent_home_one_membership_from_creation_and_moves() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = root(&f).await;
    let worker = f.agent_principal;
    assert_eq!(
        homes(&f, worker).await,
        [root],
        "unplaced creation lives at the root"
    );

    // The database refuses a second membership.
    let a = f.create("Alpha", None).await.id;
    let refused = sqlx::query(
        "INSERT INTO department_members (company_id, department_id, principal_id) VALUES ($1, $2, $3)",
    )
    .bind(f.company)
    .bind(a.as_uuid())
    .bind(worker.as_uuid())
    .execute(f.pool())
    .await
    .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("department_members_agent_home"),
        "{refused}"
    );

    // A unit lead creates an agent in their own unit; it lives there only.
    let (a_lead_user, a_lead) = teammate(f.pool(), f.company, "member").await;
    lead(&f, a, a_lead).await;
    let helper = create_agent(&f, a_lead_user, "helper", Some(a))
        .await
        .unwrap();
    assert_eq!(homes(&f, helper).await, [a.as_uuid()]);
    // Without a unit the creation is the root's, which the lead does not manage.
    let stray = create_agent(&f, a_lead_user, "stray", None)
        .await
        .unwrap_err();
    assert!(matches!(stray, AppError::NotFound(_)), "{stray:?}");

    // A move: the owner moves the root agent to Alpha; one row, history on both units.
    f.use_cases
        .add_member(f.owner, f.company, a, worker)
        .await
        .unwrap();
    assert_eq!(homes(&f, worker).await, [a.as_uuid()]);
    // The desk grants follow a move (11A-P02-B1-R1-F5), for an agent made by production creation.
    let mover = create_agent(&f, f.owner, "mover", None).await.unwrap();
    let gamma = f.create("Gamma", None).await.id;
    assert!(!granted(&f, a.as_uuid(), mover).await);
    f.use_cases
        .add_member(f.owner, f.company, a, mover)
        .await
        .unwrap();
    assert!(granted(&f, a.as_uuid(), mover).await, "the new home's desk");
    f.use_cases
        .add_member(f.owner, f.company, gamma, mover)
        .await
        .unwrap();
    assert!(granted(&f, gamma.as_uuid(), mover).await);
    assert!(
        !granted(&f, a.as_uuid(), mover).await,
        "the old home's desk is revoked"
    );
    let moved_out = history(&f, DepartmentId::new(root)).await;
    assert!(
        moved_out
            .first()
            .is_some_and(|event| event.contains("MemberRemoved")),
        "{moved_out:?}"
    );
    // Alpha's lead manages the agent now, yet cannot move it to a unit they do not manage.
    let b = f.create("Beta", None).await.id;
    assert!(
        manages_agent(&f, a_lead_user, agent_of(&f, worker).await)
            .await
            .is_some()
    );
    let outside = f
        .use_cases
        .add_member(a_lead_user, f.company, b, worker)
        .await
        .unwrap_err();
    assert!(matches!(outside, AppError::NotFound(_)), "{outside:?}");
    assert_eq!(homes(&f, worker).await, [a.as_uuid()]);

    // Removal is refused, below the root and at it.
    let refused = f
        .use_cases
        .remove_member(f.owner, f.company, a, worker)
        .await
        .unwrap_err();
    assert!(matches!(refused, AppError::BadRequest(_)), "{refused:?}");
    let rooted = create_agent(&f, f.owner, "rooted", None).await.unwrap();
    let refused = f
        .use_cases
        .remove_member(f.owner, f.company, DepartmentId::new(root), rooted)
        .await
        .unwrap_err();
    assert!(matches!(refused, AppError::BadRequest(_)), "{refused:?}");
    assert_eq!(homes(&f, rooted).await, [root]);

    // Deleting a unit moves the agents homed there to its parent, with the parent's desk grants.
    let below = f.create("Below", Some(a)).await.id;
    for agent in [worker, mover] {
        f.use_cases
            .add_member(f.owner, f.company, below, agent)
            .await
            .unwrap();
    }
    assert!(!granted(&f, a.as_uuid(), mover).await);
    f.drop_desk(below).await;
    f.use_cases
        .delete_department(f.owner, f.company, below)
        .await
        .unwrap();
    assert_eq!(homes(&f, worker).await, [a.as_uuid()]);
    assert_eq!(homes(&f, mover).await, [a.as_uuid()]);
    assert!(
        granted(&f, a.as_uuid(), mover).await,
        "the parent's desk grants the re-homed agent"
    );
}

/// Management, reach and the desk-less run unit come from the home and roles; an archived home
/// leaves the agent to root management and reaches nothing.
#[tokio::test]
async fn agent_home_management_reach_and_run_unit_follow_the_home() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let a = f.create("Alpha", None).await.id;
    let b = f.create("Beta", None).await.id;
    let goal = f.create("Goal", Some(b)).await.id;
    let elsewhere = f.create("Elsewhere", None).await.id;
    let (a_lead_user, a_lead) = teammate(f.pool(), f.company, "member").await;
    let (b_lead_user, b_lead) = teammate(f.pool(), f.company, "member").await;
    lead(&f, a, a_lead).await;
    lead(&f, b, b_lead).await;
    let planner = create_agent(&f, f.owner, "planner", Some(a)).await.unwrap();
    let agent = agent_of(&f, planner).await;
    // The owner manages both, so may make Alpha's agent lead of a unit under Beta.
    lead(&f, goal, planner).await;

    assert!(manages_agent(&f, a_lead_user, agent).await.is_some());
    assert_eq!(
        manages_agent(&f, b_lead_user, agent).await,
        None,
        "a role gives Beta nothing"
    );
    assert!(manages_agent_workflow(&f, a_lead_user, planner).await);
    assert!(!manages_agent_workflow(&f, b_lead_user, planner).await);
    for (unit, expected) in [
        (a.as_uuid(), true),
        (goal.as_uuid(), true),
        (b.as_uuid(), true),
        (elsewhere.as_uuid(), false),
    ] {
        assert_eq!(reaches(&f, agent, unit).await, expected, "{unit}");
    }
    assert_eq!(
        run_units(&f, planner).await,
        [a.as_uuid()],
        "home, not the led unit"
    );

    f.use_cases
        .archive_department(f.owner, f.company, a, OpenWork::Refuse)
        .await
        .unwrap();
    assert_eq!(manages_agent(&f, a_lead_user, agent).await, None);
    assert!(
        manages_agent(&f, f.owner, agent).await.is_some(),
        "the root's"
    );
    assert!(!reaches(&f, agent, a.as_uuid()).await);
    assert!(
        reaches(&f, agent, goal.as_uuid()).await,
        "its role still reaches"
    );
    assert!(run_units(&f, planner).await.is_empty());

    // Deleting a unit inside an archived subtree has no active parent to move its agents to.
    let inner = f.create("Inner", Some(elsewhere)).await.id;
    let keeper = create_agent(&f, f.owner, "keeper", Some(inner))
        .await
        .unwrap();
    f.use_cases
        .archive_department(f.owner, f.company, elsewhere, OpenWork::Refuse)
        .await
        .unwrap();
    f.drop_desk(inner).await;
    let refused = f
        .use_cases
        .delete_department(f.owner, f.company, inner)
        .await
        .unwrap_err();
    assert!(matches!(refused, AppError::Conflict(_)), "{refused:?}");
    assert_eq!(homes(&f, keeper).await, [inner.as_uuid()], "nothing moved");
}

/// Beta's manager cannot take Alpha's agent: not as member, not as role holder, not through the
/// persistence port directly, and gets the stranger's `NotFound`. After the owner makes it lead of
/// a unit under Beta, Beta's manager still cannot publish it.
#[tokio::test]
async fn agent_home_takeover_is_refused_as_not_found() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let a = f.create("Alpha", None).await.id;
    let b = f.create("Beta", None).await.id;
    let goal = f.create("Goal", Some(b)).await.id;
    let (b_lead_user, b_lead) = teammate(f.pool(), f.company, "member").await;
    lead(&f, b, b_lead).await;
    let helper = create_agent(&f, f.owner, "helper", Some(a)).await.unwrap();
    let as_b = DepartmentScope {
        actor: WorkflowActor::authenticated(b_lead_user).unwrap(),
        company: CompanyId::new(f.company),
    };
    let lead_of_goal = DepartmentRoleAssignment {
        role: DepartmentRole::Lead,
        principal: helper,
        decider: false,
    };

    let refusals = [
        f.use_cases
            .add_member(b_lead_user, f.company, b, helper)
            .await
            .unwrap_err(),
        f.departments.add_member(as_b, b, helper).await.unwrap_err(),
        f.use_cases
            .assign_role(b_lead_user, f.company, goal, lead_of_goal)
            .await
            .unwrap_err(),
        f.departments
            .assign_role(as_b, goal, lead_of_goal)
            .await
            .unwrap_err(),
    ];
    for refused in refusals {
        assert!(matches!(refused, AppError::NotFound(_)), "{refused:?}");
    }
    // A stranger's principal gets the same answer.
    let foreign = f
        .use_cases
        .add_member(b_lead_user, f.company, b, f.foreign_principal)
        .await
        .unwrap_err();
    assert!(matches!(foreign, AppError::NotFound(_)), "{foreign:?}");
    assert_eq!(homes(&f, helper).await, [a.as_uuid()]);

    lead(&f, goal, helper).await;
    let agent = agent_of(&f, helper).await;
    assert_eq!(manages_agent(&f, b_lead_user, agent).await, None);
    let scope = AgentPublicationScope {
        company: CompanyId::new(f.company),
        actor: WorkflowActor::authenticated(f.owner).unwrap(),
        agent,
    };
    let preview = f.persistence.preview_agent(scope).await.unwrap();
    let publish = f
        .persistence
        .publish_agent(PublishAgent {
            scope: AgentPublicationScope {
                actor: WorkflowActor::authenticated(b_lead_user).unwrap(),
                ..scope
            },
            expected_draft_revision: preview.draft_revision,
            expected_active_revision: preview.active_revision,
            key: AgentPublicationKey::parse(Uuid::new_v4().to_string()).unwrap(),
        })
        .await
        .err();
    assert!(
        matches!(publish, Some(AppError::NotFound(_))),
        "{publish:?}"
    );
}

/// The placement picker offers every person and only the agents the actor manages; a room
/// roster's picker still offers every agent (rooms are unchanged, `11A-P02-B1-R1-F1`).
#[tokio::test]
async fn agent_home_picker_offers_managed_agents_only() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let a = f.create("Alpha", None).await.id;
    let b = f.create("Beta", None).await.id;
    let (a_lead_user, a_lead) = teammate(f.pool(), f.company, "member").await;
    let (_, b_lead) = teammate(f.pool(), f.company, "member").await;
    lead(&f, a, a_lead).await;
    lead(&f, b, b_lead).await;
    let ours = create_agent(&f, f.owner, "ours", Some(a)).await.unwrap();
    let theirs = create_agent(&f, f.owner, "theirs", Some(b)).await.unwrap();
    let (choices, _) = f
        .use_cases
        .principal_choices(
            a_lead_user,
            f.company,
            crate::application::ports::department::ChoiceAgents::Managed,
        )
        .await
        .unwrap();
    let offered: Vec<PrincipalId> = choices.iter().map(|choice| choice.principal_id).collect();
    assert!(offered.contains(&ours));
    assert!(!offered.contains(&theirs));
    assert!(!offered.contains(&f.agent_principal), "the root's agent");
    assert!(
        offered.contains(&b_lead) && offered.contains(&f.member_principal),
        "every person"
    );
    let (roster, _) = f
        .use_cases
        .principal_choices(
            a_lead_user,
            f.company,
            crate::application::ports::department::ChoiceAgents::All,
        )
        .await
        .unwrap();
    let rostered: Vec<PrincipalId> = roster.iter().map(|choice| choice.principal_id).collect();
    assert!(
        rostered.contains(&ours)
            && rostered.contains(&theirs)
            && rostered.contains(&f.agent_principal),
        "a room roster offers every agent"
    );
    let (owner_choices, _) = f
        .use_cases
        .principal_choices(
            f.owner,
            f.company,
            crate::application::ports::department::ChoiceAgents::Managed,
        )
        .await
        .unwrap();
    let offered: Vec<PrincipalId> = owner_choices
        .iter()
        .map(|choice| choice.principal_id)
        .collect();
    assert!(
        offered.contains(&ours)
            && offered.contains(&theirs)
            && offered.contains(&f.agent_principal)
    );
}

/// Two moves of one agent leave one home; a move racing a publish by the old home's manager,
/// lined up behind the company lock in both orders, leaves the publish refused (move first) or
/// applied under the old home's manager (publish first).
#[tokio::test]
async fn agent_home_competing_moves_and_publish_agree() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let a = f.create("Alpha", None).await.id;
    let b = f.create("Beta", None).await.id;
    let c = f.create("Gamma", None).await.id;
    let (a_lead_user, a_lead) = teammate(f.pool(), f.company, "member").await;
    lead(&f, a, a_lead).await;
    let helper = create_agent(&f, f.owner, "helper", Some(a)).await.unwrap();
    let agent = agent_of(&f, helper).await;

    let spawn_move = |unit: DepartmentId| {
        let f = f.clone();
        tokio::spawn(async move {
            f.use_cases
                .add_member(f.owner, f.company, unit, helper)
                .await
        })
    };
    let blocker = super::competing::hold_company(&f).await;
    let first = spawn_move(b);
    wait_until_backends_are_blocked(f.pool(), 1).await;
    let second = spawn_move(c);
    wait_until_backends_are_blocked(f.pool(), 2).await;
    blocker.commit().await.unwrap();
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(
        homes(&f, helper).await,
        [c.as_uuid()],
        "one home, the last move's"
    );

    let revisions = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM agent_revisions WHERE company_id = $1 AND agent_id = $2",
        )
        .bind(f.company)
        .bind(agent.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
    };
    for move_queues_first in [true, false] {
        // Home in Alpha again, managed by Alpha's lead.
        f.use_cases
            .add_member(f.owner, f.company, a, helper)
            .await
            .unwrap();
        let scope = AgentPublicationScope {
            company: CompanyId::new(f.company),
            actor: WorkflowActor::authenticated(a_lead_user).unwrap(),
            agent,
        };
        let preview = f.persistence.preview_agent(scope).await.unwrap();
        let before = revisions().await;
        let spawn_publish = || {
            let f = f.clone();
            tokio::spawn(async move {
                f.persistence
                    .publish_agent(PublishAgent {
                        scope,
                        expected_draft_revision: preview.draft_revision,
                        expected_active_revision: preview.active_revision,
                        key: AgentPublicationKey::parse(Uuid::new_v4().to_string()).unwrap(),
                    })
                    .await
            })
        };
        let blocker = super::competing::hold_company(&f).await;
        let (moving, publishing) = if move_queues_first {
            let moving = spawn_move(b);
            wait_until_backends_are_blocked(f.pool(), 1).await;
            (moving, spawn_publish())
        } else {
            let publishing = spawn_publish();
            wait_until_backends_are_blocked(f.pool(), 1).await;
            (spawn_move(b), publishing)
        };
        wait_until_backends_are_blocked(f.pool(), 2).await;
        blocker.commit().await.unwrap();
        moving.await.unwrap().expect("the owner moves it");
        let published = publishing.await.unwrap();
        assert_eq!(homes(&f, helper).await, [b.as_uuid()]);
        if move_queues_first {
            let refused = published.err();
            assert!(
                matches!(refused, Some(AppError::NotFound(_))),
                "moved first: Alpha's lead no longer manages it: {refused:?}"
            );
            assert_eq!(revisions().await, before);
        } else {
            assert!(published.is_ok(), "published first, under Alpha's lead");
            assert_eq!(revisions().await, before + 1);
        }
    }
}
