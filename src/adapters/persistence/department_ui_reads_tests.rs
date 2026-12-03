//! The reads behind the Departments tab (01-departments 04A), against PostgreSQL: the people and
//! agents its pickers offer, the names its detail shows, and the desks a department owns.
//! `department_ui_`.
use super::*;
use crate::entities::department::MAX_DEPARTMENT_PRINCIPAL_CHOICES;

#[tokio::test]
async fn department_ui_reads_name_people_and_agents_and_list_owned_desks() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let company = CompanyId::new(f.company);
    let scope = DepartmentScope {
        actor: WorkflowActor::authenticated(f.owner).unwrap(),
        company,
    };
    let choices = f
        .departments
        .principals(
            scope,
            ChoiceAgents::Managed,
            MAX_DEPARTMENT_PRINCIPAL_CHOICES,
        )
        .await
        .unwrap();
    // People and agents only, agents first; external and system principals are never offered.
    let ids: Vec<PrincipalId> = choices.iter().map(|choice| choice.principal_id).collect();
    assert!(!ids.contains(&f.external_principal) && !ids.contains(&f.system_principal));
    let first_person = choices
        .iter()
        .position(|choice| choice.kind == PrincipalKind::Person)
        .unwrap();
    assert!(
        choices[..first_person]
            .iter()
            .all(|choice| choice.kind == PrincipalKind::Agent)
    );
    assert!(
        choices[first_person..]
            .iter()
            .all(|choice| choice.kind == PrincipalKind::Person)
    );
    // An agent by its current name and handle, a person by username and email.
    let worker = choices
        .iter()
        .find(|choice| choice.principal_id == f.agent_principal)
        .expect("the agent is offered");
    assert_eq!(worker.detail, "worker");
    sqlx::query(
        "UPDATE agents SET name = 'Renamed worker' WHERE id = \
         (SELECT agent_id FROM principals WHERE id = $1)",
    )
    .bind(f.agent_principal.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let member = choices
        .iter()
        .find(|choice| choice.principal_id == f.member_principal)
        .expect("the member is offered");
    let (username, email): (String, String) =
        sqlx::query_as("SELECT username::text, email::text FROM users WHERE id = $1")
            .bind(f.member)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(
        (member.name.as_str(), member.detail.as_str()),
        (username.as_str(), email.as_str())
    );
    // The bound holds.
    assert_eq!(
        f.departments
            .principals(scope, ChoiceAgents::Managed, 1)
            .await
            .unwrap()
            .len(),
        1
    );

    // By id: only this company's, under the agent's current name.
    let named = f
        .departments
        .principals_by_id(
            company,
            &[f.agent_principal, f.member_principal, f.foreign_principal],
        )
        .await
        .unwrap();
    let names: Vec<&str> = named.iter().map(|named| named.name.as_str()).collect();
    assert_eq!(named.len(), 2, "{names:?}");
    assert!(names.contains(&"Renamed worker"));
    assert!(
        f.departments
            .principals_by_id(company, &[])
            .await
            .unwrap()
            .is_empty()
    );

    // A department owns its own desk, listed at its primary address.
    let sales = f.create("Sales", None).await;
    let desk = f.desk_of(sales.id).await;
    let desks = f.departments.desks(company, sales.id).await.unwrap();
    assert_eq!(desks.len(), 1);
    assert_eq!((desks[0].id, desks[0].slug.as_str()), (desk, "sales"));
    assert!(desks[0].own, "the department's own desk is marked");
    // A second desk the department owns is listed after its own, unmarked.
    let extra = crate::adapters::persistence::test_support::create_channel(
        &f.persistence,
        f.company,
        crate::application::ports::channel::ChannelWrite {
            name: "Sales overflow".into(),
            slug: "sales-overflow".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
    sqlx::query("UPDATE channels SET department_id = $2 WHERE id = $1")
        .bind(extra)
        .bind(sales.id.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let desks = f.departments.desks(company, sales.id).await.unwrap();
    assert_eq!(
        desks
            .iter()
            .map(|desk| (desk.id, desk.own))
            .collect::<Vec<_>>(),
        [(desk, true), (extra, false)]
    );
    let other = f.create("Support", None).await;
    assert!(
        f.departments
            .desks(company, other.id)
            .await
            .unwrap()
            .iter()
            .all(|listed| listed.id != desk)
    );

    // The use case's view names the department's people and refuses a member's choices.
    f.use_cases
        .add_member(f.owner, f.company, sales.id, f.member_principal)
        .await
        .unwrap();
    let view = f
        .use_cases
        .department_view(f.owner, f.company, sales.id)
        .await
        .unwrap();
    assert!(view.principal(f.member_principal).is_some());
    assert_eq!(view.desks.len(), 2);
    assert!(view.desks[0].own);
    assert!(matches!(
        f.use_cases
            .principal_choices(
                f.member,
                f.company,
                crate::application::ports::department::ChoiceAgents::Managed
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    let (offered, cut) = f
        .use_cases
        .principal_choices(
            f.admin,
            f.company,
            crate::application::ports::department::ChoiceAgents::Managed,
        )
        .await
        .unwrap();
    assert!(!cut && offered.len() == choices.len());
}

/// The workspace's roster reads (plan `ui-department` 01): an agent lead is named with its
/// picture; a person's picture comes from their account, and a stored value the domain refuses
/// shows the initial; the lead is flagged among the members; one principal in two departments
/// counts in both.
#[tokio::test]
async fn department_workspace_roster_names_agent_leads_avatars_and_shared_principals() {
    use crate::entities::department::DepartmentRole;
    let Some(f) = Departments::new().await else {
        return;
    };
    let company = CompanyId::new(f.company);
    let support = f.create("Support", None).await;
    let sales = f.create("Sales", None).await;
    for department in [&support, &sales] {
        f.use_cases
            .add_member(f.owner, f.company, department.id, f.member_principal)
            .await
            .unwrap();
    }
    f.use_cases
        .add_member(f.owner, f.company, support.id, f.agent_principal)
        .await
        .unwrap();
    for (department, lead) in [(&support, f.agent_principal), (&sales, f.member_principal)] {
        f.use_cases
            .assign_role(
                f.owner,
                f.company,
                department.id,
                crate::application::ports::department::DepartmentRoleAssignment {
                    role: DepartmentRole::Lead,
                    principal: lead,
                    decider: false,
                },
            )
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE agents SET avatar_url = 'https://example.test/agent.png' WHERE id = \
         (SELECT agent_id FROM principals WHERE id = $1)",
    )
    .bind(f.agent_principal.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let account_avatar = async |value: Option<&str>| {
        sqlx::query("UPDATE users SET avatar_url = $2 WHERE id = $1")
            .bind(f.member)
            .bind(value)
            .execute(f.pool())
            .await
            .unwrap();
    };
    // Passes the column's scheme check, but `AvatarUrl` refuses a bare scheme.
    account_avatar(Some("http://")).await;

    let summaries = f
        .departments
        .summaries(company, &[support.id, sales.id])
        .await
        .unwrap();
    let summary = |id| summaries.iter().find(|summary| summary.id == id).unwrap();
    assert_eq!(
        (summary(support.id).people, summary(support.id).agents),
        (1, 1)
    );
    assert_eq!(summary(support.id).lead, Some(f.agent_principal));
    assert_eq!(
        (summary(sales.id).people, summary(sales.id).agents),
        (1, 0),
        "the shared member counts in both"
    );
    assert_eq!(summary(sales.id).lead, Some(f.member_principal));

    let members = |department| {
        let departments = f.departments.clone();
        async move {
            departments
                .member_page(company, department, None, 10)
                .await
                .unwrap()
        }
    };
    let avatar = |principal: &DepartmentPrincipal| {
        principal
            .avatar
            .as_ref()
            .map(|avatar| avatar.as_str().to_owned())
    };
    let support_members = members(support.id).await;
    assert_eq!(support_members.len(), 2);
    let (agent, agent_leads) = support_members
        .iter()
        .find(|(principal, _)| principal.principal_id == f.agent_principal)
        .unwrap();
    assert_eq!(agent.kind, PrincipalKind::Agent);
    assert!(*agent_leads, "the agent lead is flagged");
    assert_eq!(
        avatar(agent).as_deref(),
        Some("https://example.test/agent.png")
    );
    let (person, person_leads) = support_members
        .iter()
        .find(|(principal, _)| principal.principal_id == f.member_principal)
        .unwrap();
    assert!(!*person_leads);
    assert_eq!(
        avatar(person),
        None,
        "a refused stored value shows the initial"
    );
    let sales_members = members(sales.id).await;
    assert_eq!(sales_members.len(), 1);
    assert!(sales_members[0].1, "the lead is also a member");

    let lead = f
        .departments
        .principals_by_id(company, &[f.agent_principal])
        .await
        .unwrap();
    assert_eq!(
        avatar(&lead[0]).as_deref(),
        Some("https://example.test/agent.png")
    );
    account_avatar(Some("https://example.test/me.png")).await;
    let sales_members = members(sales.id).await;
    assert_eq!(
        avatar(&sales_members[0].0).as_deref(),
        Some("https://example.test/me.png")
    );
    account_avatar(None).await;
    assert_eq!(avatar(&members(sales.id).await[0].0), None);
}
