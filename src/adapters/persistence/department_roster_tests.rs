//! The department context a run on a department-owned desk reads, against PostgreSQL
//! (01-departments p03 B3, 01DEP-P03-D11): `department_context_`.
use super::*;
use crate::adapters::persistence::department_roster::department_context_on;
use crate::application::workflow::agent::{
    DepartmentChannel, DepartmentContext, MAX_ROSTER_AGENTS, MAX_ROSTER_CHILDREN, RosterDesk,
};

const DOMAIN: &str = "agents.test";

async fn agent_of(f: &Departments, principal: PrincipalId) -> Uuid {
    sqlx::query_scalar("SELECT agent_id FROM principals WHERE company_id = $1 AND id = $2")
        .bind(f.company)
        .bind(principal.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn principal_for_agent(f: &Departments, agent: Uuid) -> PrincipalId {
    PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2")
            .bind(f.company)
            .bind(agent)
            .fetch_one(f.pool())
            .await
            .unwrap(),
    )
}

async fn address(f: &Departments, slug: &str) -> String {
    let company: String = sqlx::query_scalar("SELECT slug::text FROM companies WHERE id = $1")
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap();
    format!("{slug}@{company}.{DOMAIN}")
}

async fn context(f: &Departments, channel: Uuid, agent: Uuid) -> Option<DepartmentContext> {
    let mut connection = f.pool().acquire().await.unwrap();
    department_context_on(
        &mut connection,
        CompanyId::new(f.company),
        Some(DOMAIN),
        channel,
        agent,
    )
    .await
    .unwrap()
}

/// 03C.1 (C003): the lead's run on its department's desk reads the department's name and
/// charter, that it is the lead, and the desks around it: its own, its parent's, its children's
/// and its agents' own desks. A member's run reads the same without the lead flag; a run on an
/// agent's own unowned desk reads none, and a public desk lists no desks.
#[tokio::test]
async fn department_context_roster_lists_the_desks_around_the_department() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let revenue = f.create("Revenue", None).await;
    let sales = f.create("Sales", Some(revenue.id)).await;
    let inside = f.create("Inside sales", Some(sales.id)).await;
    sqlx::query("UPDATE departments SET charter = 'Win and keep customers.' WHERE id = $1")
        .bind(sales.id.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let closer = company_agent(&f.persistence, f.company, f.owner, "closer").await;
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            sales.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: closer,
                decider: false,
            },
        )
        .await
        .unwrap();
    f.use_cases
        .add_member(f.owner, f.company, sales.id, f.agent_principal)
        .await
        .unwrap();
    // People have no desk of their own and are not listed.
    f.use_cases
        .add_member(f.owner, f.company, sales.id, f.member_principal)
        .await
        .unwrap();
    let desk = f.desk_of(sales.id).await;
    let closer_agent = agent_of(&f, closer).await;
    let worker_agent = agent_of(&f, f.agent_principal).await;
    let lead = context(&f, desk, closer_agent)
        .await
        .expect("an owned desk");
    assert_eq!(lead.name, "Sales");
    assert_eq!(lead.slug, "sales");
    assert_eq!(lead.channel, DepartmentChannel::Desk);
    assert_eq!(lead.charter.as_deref(), Some("Win and keep customers."));
    assert!(lead.lead);
    let roster = lead.roster.clone().expect("a team desk lists its desks");
    let at = |id: Uuid, address: String| Some(RosterDesk { id, address });
    assert_eq!(roster.desk, at(desk, address(&f, "sales").await));
    let parent = roster.parent.expect("its parent");
    assert_eq!(
        (parent.name.as_str(), parent.slug.as_str()),
        ("Revenue", "revenue")
    );
    assert_eq!(
        parent.desk,
        at(f.desk_of(revenue.id).await, address(&f, "revenue").await)
    );
    assert_eq!(roster.children.len(), 1);
    assert_eq!(roster.children[0].slug, "inside-sales");
    assert_eq!(
        roster.children[0].desk,
        at(
            f.desk_of(inside.id).await,
            address(&f, "inside-sales").await
        )
    );
    assert!(!roster.more_children);
    let agents: Vec<(&str, bool, Option<crate::application::agent::AgentAddress>)> = roster
        .agents
        .iter()
        .map(|agent| (agent.slug.as_str(), agent.lead, agent.address.clone()))
        .collect();
    assert_eq!(
        agents,
        [
            (
                "closer",
                true,
                Some(crate::application::agent::AgentAddress {
                    principal_id: principal_for_agent(&f, closer_agent).await,
                    address: address(&f, "closer").await
                })
            ),
            (
                "worker",
                false,
                Some(crate::application::agent::AgentAddress {
                    principal_id: principal_for_agent(&f, worker_agent).await,
                    address: address(&f, "worker").await
                })
            ),
        ]
    );
    assert!(!roster.more_agents);

    let member = context(&f, desk, worker_agent).await.unwrap();
    assert!(!member.lead);
    assert_eq!(member.roster, lead.roster);
    // Default-created shared desks receive their root department context.
    let unowned = crate::adapters::persistence::test_support::create_channel(
        &f.persistence,
        f.company,
        crate::application::ports::channel::ChannelWrite {
            name: "Unowned".into(),
            slug: "unowned".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let root_context = context(&f, unowned.id, worker_agent)
        .await
        .expect("root owns every default desk");
    let root_name: String =
        sqlx::query_scalar("SELECT name FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.company)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(root_context.name, root_name);
    assert!(!root_context.lead);

    sqlx::query("UPDATE channels SET access_mode = 'public' WHERE id = $1")
        .bind(desk)
        .execute(f.pool())
        .await
        .unwrap();
    let public = context(&f, desk, closer_agent).await.unwrap();
    assert!(public.lead);
    assert_eq!(public.charter, lead.charter);
    assert_eq!(public.roster, None);
}

/// The roster lists at most its bound of children and agents, by slug, and says there are more.
#[tokio::test]
async fn department_context_roster_is_bounded() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let sales = f.create("Sales", None).await;
    let provenance = json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"});
    for index in 0..=MAX_ROSTER_CHILDREN {
        sqlx::query(
            "INSERT INTO departments (id, company_id, name, slug, parent_id, created_by) \
             VALUES ($1, $2, $3, $3, $4, $5)",
        )
        .bind(Uuid::new_v4())
        .bind(f.company)
        .bind(format!("child-{index:02}"))
        .bind(sales.id.as_uuid())
        .bind(&provenance)
        .execute(f.pool())
        .await
        .unwrap();
    }
    for index in 0..=MAX_ROSTER_AGENTS {
        let principal = agent_principal(f.pool(), f.company, &format!("agent-{index:02}")).await;
        sqlx::query(
            "INSERT INTO department_members (company_id, department_id, principal_id) \
             VALUES ($1, $2, $3)",
        )
        .bind(f.company)
        .bind(sales.id.as_uuid())
        .bind(principal.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    }
    let any_agent = agent_of(&f, f.agent_principal).await;
    let roster = context(&f, f.desk_of(sales.id).await, any_agent)
        .await
        .unwrap()
        .roster
        .unwrap();
    assert_eq!(roster.children.len(), MAX_ROSTER_CHILDREN);
    assert_eq!(roster.children[0].slug, "child-00");
    assert!(roster.more_children);
    assert_eq!(roster.agents.len(), MAX_ROSTER_AGENTS);
    assert_eq!(roster.agents[0].slug, "agent-00");
    // Bare agents have no default desk record.
    assert!(roster.agents.iter().all(|agent| agent.address.is_none()));
    assert!(roster.more_agents);
}

/// A run on a department-owned room identifies the channel as that room (with its primary address
/// when an app domain is configured, and without one when none is configured), while still keeping
/// the department's own desk in the roster.
#[tokio::test]
async fn department_context_room_identifies_the_room_and_its_address() {
    use crate::application::ports::channel::{ChannelPersistence, ChannelWrite, RoomCreate};
    let Some(f) = Departments::new().await else {
        return;
    };
    let sales = f.create("Sales", None).await;
    let actor = crate::application::workflow::WorkflowActor::authenticated(f.owner).unwrap();
    let room = f
        .persistence
        .create_room(
            actor,
            f.company,
            RoomCreate {
                settings: ChannelWrite {
                    name: "construction-room".into(),
                    slug: "construction".into(),
                    enabled: true,
                    department_id: Some(sales.id),
                    ..ChannelWrite::default()
                },
                members: vec![f.owner_principal],
            },
        )
        .await
        .unwrap();
    let agent = agent_of(&f, f.agent_principal).await;

    let with_domain = context(&f, room.id, agent)
        .await
        .expect("a department-owned room");
    assert_eq!(with_domain.name, "Sales");
    assert_eq!(with_domain.slug, "sales");
    assert_eq!(
        with_domain.channel,
        DepartmentChannel::Room {
            name: "construction-room".into(),
            address: Some(address(&f, "construction").await),
        }
    );
    let roster = with_domain.roster.expect("rooms are never public");
    assert_eq!(
        roster.desk,
        Some(RosterDesk {
            id: f.desk_of(sales.id).await,
            address: address(&f, "sales").await,
        })
    );

    // Without an app domain, a room without department desk addresses still prepares without
    // requiring a domain and leaves its own address absent.
    let bare = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO departments (id, company_id, parent_id, name, slug, created_by) \
         VALUES ($1, $2, (SELECT id FROM departments WHERE company_id=$2 AND is_root), 'Bare', 'bare', \
           '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(bare)
    .bind(f.company)
    .execute(f.pool())
    .await
    .unwrap();
    let bare_room = f
        .persistence
        .create_room(
            actor,
            f.company,
            RoomCreate {
                settings: ChannelWrite {
                    name: "bare-room".into(),
                    slug: "bare-room".into(),
                    enabled: true,
                    department_id: Some(DepartmentId::new(bare)),
                    ..ChannelWrite::default()
                },
                members: vec![f.owner_principal],
            },
        )
        .await
        .unwrap();
    let mut connection = f.pool().acquire().await.unwrap();
    let without_domain = department_context_on(
        &mut connection,
        CompanyId::new(f.company),
        None,
        bare_room.id,
        agent,
    )
    .await
    .unwrap()
    .expect("a department-owned room without app domain");
    assert_eq!(
        without_domain.channel,
        DepartmentChannel::Room {
            name: "bare-room".into(),
            address: None,
        }
    );
}
