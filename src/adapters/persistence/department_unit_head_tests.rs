//! `unit_head_`, `unit_head_desk_`, `unit_head_desk_competing_` (plan 11 01A–01B): one definition of
//! who heads a unit, `heads_unit`, which management, the default unit and the one-step desk view
//! all ask. A head is the lead, whoever holds it, or the deciding sponsor when that sponsor is a
//! person.
use super::*;
use crate::application::ports::department::{DepartmentRoleRemoval, OpenWork};

async fn assign(
    f: &Departments,
    unit: DepartmentId,
    role: DepartmentRole,
    who: PrincipalId,
    decider: bool,
) {
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            unit,
            DepartmentRoleAssignment {
                role,
                principal: who,
                decider,
            },
        )
        .await
        .unwrap_or_else(|error| panic!("assign {role:?} to {who:?}: {error:?}"));
}

/// `heads_unit` over the holder's row.
async fn heads(
    f: &Departments,
    unit: DepartmentId,
    who: PrincipalId,
    role: DepartmentRole,
) -> bool {
    sqlx::query_scalar(
        "SELECT public.heads_unit(holder) FROM department_roles AS holder \
         WHERE holder.company_id = $1 AND holder.department_id = $2 \
           AND holder.principal_id = $3 AND holder.role = $4",
    )
    .bind(f.company)
    .bind(unit.as_uuid())
    .bind(who.as_uuid())
    .bind(role.as_str())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

async fn manages(f: &Departments, user: Uuid, unit: DepartmentId) -> Option<String> {
    sqlx::query_scalar("SELECT public.unit_management_role($1, $2, $3)")
        .bind(user)
        .bind(f.company)
        .bind(unit.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn manages_any(f: &Departments, user: Uuid) -> Option<String> {
    sqlx::query_scalar("SELECT public.any_unit_management_role($1, $2)")
        .bind(user)
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn default_unit(f: &Departments, user: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("SELECT public.resource_default_unit($1, $2)")
        .bind(user)
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

/// The unit's own desk.
async fn own_desk(f: &Departments, unit: DepartmentId) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM channels WHERE company_id = $1 AND department_id = $2 AND kind = 'desk' \
         ORDER BY created_at LIMIT 1",
    )
    .bind(f.company)
    .bind(unit.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

/// Whether `who` holds the department-derived view of `desk`.
async fn sees(f: &Departments, desk: Uuid, who: PrincipalId) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channel_principal_grants WHERE company_id = $1 \
           AND channel_id = $2 AND principal_id = $3 AND capability = 'view' \
           AND provenance = 'department_membership')",
    )
    .bind(f.company)
    .bind(desk)
    .bind(who.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

/// The SQL matrix: lead (person, agent), deciding sponsor (person, agent), informed sponsor and
/// reviewer, active and archived. `heads_unit` answers for the row; management also needs the
/// unit active.
#[tokio::test]
async fn unit_head_matrix_over_holders_and_archived_units() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let people = f.create("People", None).await.id;
    let below = f.create("Below", Some(people)).await.id;
    let agents = f.create("Agents", None).await.id;
    let (lead_user, lead) = teammate(f.pool(), f.company, "member").await;
    let (decider_user, decider) = teammate(f.pool(), f.company, "member").await;
    let (informed_user, informed) = teammate(f.pool(), f.company, "member").await;
    let (reviewer_user, reviewer) = teammate(f.pool(), f.company, "member").await;
    let helper = company_agent(&f.persistence, f.company, f.owner, "helper").await;
    assign(&f, people, DepartmentRole::Lead, lead, false).await;
    assign(&f, people, DepartmentRole::Sponsor, decider, true).await;
    assign(&f, people, DepartmentRole::Sponsor, informed, false).await;
    assign(&f, people, DepartmentRole::Reviewer, reviewer, false).await;
    assign(&f, agents, DepartmentRole::Lead, f.agent_principal, false).await;
    assign(&f, agents, DepartmentRole::Sponsor, helper, true).await;

    let rows = [
        (people, lead, DepartmentRole::Lead, true),
        (people, decider, DepartmentRole::Sponsor, true),
        (people, informed, DepartmentRole::Sponsor, false),
        (people, reviewer, DepartmentRole::Reviewer, false),
        (agents, f.agent_principal, DepartmentRole::Lead, true),
        (agents, helper, DepartmentRole::Sponsor, false),
    ];
    for (unit, who, role, expected) in rows {
        assert_eq!(
            heads(&f, unit, who, role).await,
            expected,
            "{role:?} {who:?}"
        );
    }
    let people_id = people.as_uuid();
    for (user, expected) in [
        (lead_user, Some(format!("lead:{people_id}"))),
        (decider_user, Some(format!("sponsor:{people_id}"))),
        (informed_user, None),
        (reviewer_user, None),
    ] {
        assert_eq!(manages(&f, user, people).await, expected, "{user}");
        assert_eq!(manages(&f, user, below).await, expected, "{user} below");
        assert_eq!(manages_any(&f, user).await, expected, "{user} any");
        let default = expected.as_ref().map(|_| people_id);
        assert_eq!(default_unit(&f, user).await, default, "{user} default");
    }

    for unit in [people, agents] {
        f.use_cases
            .archive_department(f.owner, f.company, unit, OpenWork::Refuse)
            .await
            .expect("archived");
    }
    // The row's answer does not change; management from an archived unit does.
    for (unit, who, role, expected) in rows {
        assert_eq!(
            heads(&f, unit, who, role).await,
            expected,
            "archived {role:?}"
        );
    }
    for user in [lead_user, decider_user, informed_user, reviewer_user] {
        assert_eq!(manages(&f, user, people).await, None, "archived {user}");
        assert_eq!(manages_any(&f, user).await, None, "archived {user} any");
        assert_eq!(
            default_unit(&f, user).await,
            None,
            "archived {user} default"
        );
    }
}

/// One step both ways, for the head: a person who decides for the parent sees the child's desk,
/// one who decides for a child sees the parent's; an agent decider and an informed sponsor see
/// neither. Moving the decider flag, and naming a successor when the decider is removed, moves
/// the grants in the same commit.
#[tokio::test]
async fn unit_head_desk_follows_the_deciding_sponsor() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let parent = f.create("Parent", None).await.id;
    let child = f.create("Child", Some(parent)).await.id;
    let sibling = f.create("Sibling", Some(parent)).await.id;
    let (parent_desk, child_desk) = (own_desk(&f, parent).await, own_desk(&f, child).await);
    let sibling_desk = own_desk(&f, sibling).await;
    let (_, parent_decider) = teammate(f.pool(), f.company, "member").await;
    let (_, child_decider) = teammate(f.pool(), f.company, "member").await;
    let (_, informed) = teammate(f.pool(), f.company, "member").await;
    let helper = company_agent(&f.persistence, f.company, f.owner, "helper").await;
    assign(&f, parent, DepartmentRole::Sponsor, parent_decider, true).await;
    assign(&f, parent, DepartmentRole::Sponsor, informed, false).await;
    assign(&f, child, DepartmentRole::Sponsor, child_decider, true).await;
    assign(&f, sibling, DepartmentRole::Sponsor, helper, true).await;

    assert!(
        sees(&f, child_desk, parent_decider).await,
        "parent's decider, child's desk"
    );
    assert!(
        sees(&f, sibling_desk, parent_decider).await,
        "parent's decider, sibling's desk"
    );
    assert!(
        sees(&f, parent_desk, child_decider).await,
        "child's decider, parent's desk"
    );
    assert!(
        !sees(&f, sibling_desk, child_decider).await,
        "no sideways step"
    );
    assert!(
        !sees(&f, child_desk, informed).await,
        "an informed sponsor is not a head"
    );
    assert!(
        !sees(&f, parent_desk, helper).await,
        "an agent decider is not a head"
    );
    assert!(
        sees(&f, sibling_desk, helper).await,
        "a role holder sees its own unit's desk"
    );

    // The flag moves to the informed sponsor: the grants move with it in that commit.
    assign(&f, parent, DepartmentRole::Sponsor, informed, true).await;
    assert!(sees(&f, child_desk, informed).await);
    assert!(!sees(&f, child_desk, parent_decider).await);
    // The decider is removed with a successor: the successor heads.
    f.use_cases
        .clear_role(
            f.owner,
            f.company,
            parent,
            DepartmentRoleRemoval {
                role: DepartmentRole::Sponsor,
                principal: informed,
                successor: Some(parent_decider),
            },
        )
        .await
        .unwrap();
    assert!(sees(&f, child_desk, parent_decider).await);
    assert!(!sees(&f, child_desk, informed).await);
}

/// A decider move racing a desk edit, lined up behind the company lock in both orders, leaves the
/// child desk's grants matching the committed decider.
#[tokio::test]
async fn unit_head_desk_competing_decider_move_and_desk_edit_agree() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let parent = f.create("Parent", None).await.id;
    let child = f.create("Child", Some(parent)).await.id;
    let child_desk = own_desk(&f, child).await;
    let (_, first) = teammate(f.pool(), f.company, "member").await;
    let (_, second) = teammate(f.pool(), f.company, "member").await;
    assign(&f, parent, DepartmentRole::Sponsor, first, true).await;
    assign(&f, parent, DepartmentRole::Sponsor, second, false).await;
    for (round, move_queues_first) in [(0, true), (1, false)] {
        let (from, to) = if round == 0 {
            (first, second)
        } else {
            (second, first)
        };
        let edited = reload(&f, child_desk).await;
        let blocker = super::super::competing::hold_company(&f).await;
        let spawn_move = || {
            let f = f.clone();
            tokio::spawn(async move {
                f.use_cases
                    .assign_role(
                        f.owner,
                        f.company,
                        parent,
                        DepartmentRoleAssignment {
                            role: DepartmentRole::Sponsor,
                            principal: to,
                            decider: true,
                        },
                    )
                    .await
            })
        };
        let spawn_edit = || {
            let f = f.clone();
            let edited = edited.clone();
            tokio::spawn(async move { save(&f, &edited, Some(child), None).await.map(drop) })
        };
        let (moving, editing) = if move_queues_first {
            let moving = spawn_move();
            wait_until_backends_are_blocked(f.pool(), 1).await;
            (moving, spawn_edit())
        } else {
            let editing = spawn_edit();
            wait_until_backends_are_blocked(f.pool(), 1).await;
            (spawn_move(), editing)
        };
        wait_until_backends_are_blocked(f.pool(), 2).await;
        blocker.commit().await.unwrap();
        moving.await.unwrap().expect("the decider moves");
        editing.await.unwrap().expect("the desk is saved");
        assert!(
            sees(&f, child_desk, to).await,
            "round {round}: the new decider"
        );
        assert!(
            !sees(&f, child_desk, from).await,
            "round {round}: not the old one"
        );
    }
}
