//! `room_membership_competing_`: roster writers, settings edits and retirement racing each other
//! and inbound commits, on their own databases with real connections.
use super::*;

/// Hold the room's settings gate exclusively, as a settings writer does, so competitors line up.
async fn hold_gate(f: &Departments, room: Uuid) -> sqlx::Transaction<'_, sqlx::Postgres> {
    let mut blocker = f.pool().begin().await.unwrap();
    crate::adapters::persistence::channel_gate::acquire_channel_gate_on(
        &mut blocker,
        crate::adapters::persistence::channel_gate::ChannelGateKey::new(f.company, room),
        crate::adapters::persistence::channel_gate::ChannelGateAccess::ChangeSettings,
    )
    .await
    .unwrap();
    blocker
}

async fn hold_company(f: &Departments) -> sqlx::Transaction<'_, sqlx::Postgres> {
    let mut blocker = f.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(f.company)
        .execute(&mut *blocker)
        .await
        .unwrap();
    blocker
}

async fn verify(f: &Departments, users: &[Uuid]) {
    for user in users {
        sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
            .bind(user)
            .execute(f.pool())
            .await
            .unwrap();
    }
}

/// An add and a remove of one member, released together: the roster and its grants agree with
/// whichever committed last, and both commands succeed in some order.
#[tokio::test]
async fn room_membership_competing_add_and_remove_leave_roster_and_grants_agreeing() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let lounge = room(&f, "add-remove", f.root_id().await, &[f.member_principal]).await;
    let blocker = hold_company(&f).await;
    let remove = tokio::spawn({
        let f = f.clone();
        async move {
            channels(&f)
                .change_room_roster(
                    f.owner,
                    f.company,
                    lounge.id,
                    RoomRosterChange::Remove(f.member_principal),
                )
                .await
        }
    });
    let add_agent = tokio::spawn({
        let f = f.clone();
        async move {
            channels(&f)
                .change_room_roster(
                    f.admin,
                    f.company,
                    lounge.id,
                    RoomRosterChange::Add(f.agent_principal),
                )
                .await
        }
    });
    wait_until_backends_are_blocked(f.pool(), 2).await;
    blocker.commit().await.unwrap();
    remove.await.unwrap().unwrap();
    add_agent.await.unwrap().unwrap();
    assert_eq!(
        roster(&f, lounge.id).await,
        vec![f.agent_principal.as_uuid()]
    );
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.agent_principal])
    );
}

/// Two adds competing for the last seat: exactly one wins, and the room holds exactly
/// `MAX_ROOM_MEMBERS`.
#[tokio::test]
async fn room_membership_competing_adds_at_the_bound_admit_exactly_one() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let mut people = vec![f.owner_principal, f.member_principal];
    while people.len() < MAX_ROOM_MEMBERS + 1 {
        let (_, person) = teammate(f.pool(), f.company, "member").await;
        people.push(person);
    }
    let (seated, contenders) = people.split_at(MAX_ROOM_MEMBERS - 1);
    let lounge = room(&f, "last-seat", f.root_id().await, seated).await;
    let blocker = hold_company(&f).await;
    let competitors: Vec<_> = contenders
        .iter()
        .copied()
        .map(|principal| {
            let f = f.clone();
            tokio::spawn(async move {
                channels(&f)
                    .change_room_roster(
                        f.owner,
                        f.company,
                        lounge.id,
                        RoomRosterChange::Add(principal),
                    )
                    .await
            })
        })
        .collect();
    wait_until_backends_are_blocked(f.pool(), 2).await;
    blocker.commit().await.unwrap();
    let mut outcomes = Vec::new();
    for competitor in competitors {
        outcomes.push(competitor.await.unwrap());
    }
    assert_eq!(
        outcomes.iter().filter(|outcome| outcome.is_ok()).count(),
        1,
        "{outcomes:?}"
    );
    assert!(
        outcomes
            .iter()
            .any(|outcome| matches!(outcome, Err(AppError::BadRequest(_)))),
        "{outcomes:?}"
    );
    assert_eq!(roster(&f, lounge.id).await.len(), MAX_ROOM_MEMBERS);
    assert_eq!(grants(&f, lounge.id).await.len(), MAX_ROOM_MEMBERS * 2);
}

/// Edit first: a room settings edit that takes the gate before a routed message commits makes
/// the commit refuse as superseded (the edit moves the revision even though no grant changes).
#[tokio::test]
async fn room_membership_competing_settings_edit_supersedes_inbound() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    verify(&f, &[f.member]).await;
    let root = f.root_id().await;
    let lounge = room(&f, "edit-first", root, &[f.member_principal]).await;
    let blocker = hold_gate(&f, lounge.id).await;
    let edit = tokio::spawn({
        let f = f.clone();
        async move {
            let mut write = settings("edit-first", root);
            write.name = "Edited while routing".into();
            channels(&f)
                .update_channel(f.owner, f.company, lounge.id, write, false)
                .await
        }
    });
    wait_until_backends_are_blocked(f.pool(), 1).await;
    let inbound = tokio::spawn({
        let f = f.clone();
        async move { try_post_as(&f, lounge.id, f.member, None).await }
    });
    wait_until_backends_are_blocked(f.pool(), 2).await;
    blocker.commit().await.unwrap();
    edit.await.unwrap().unwrap();
    let refused = inbound.await.unwrap();
    assert!(
        matches!(refused, Err(AppError::Superseded(_))),
        "the commit routed under the old settings is superseded: {refused:?}"
    );
    let retried = post_as(&f, lounge.id, f.member, None).await;
    assert!(retried.accepted, "{:?}", retried.rejection);
}

/// Remove first: a roster removal that takes the gate before a routed message commits makes the
/// commit refuse; routed again, the message is unauthorized.
#[tokio::test]
async fn room_membership_competing_removal_supersedes_inbound() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    verify(&f, &[f.member]).await;
    let lounge = room(&f, "remove-first", f.root_id().await, &[f.member_principal]).await;
    let blocker = hold_gate(&f, lounge.id).await;
    let remove = tokio::spawn({
        let f = f.clone();
        async move {
            channels(&f)
                .change_room_roster(
                    f.owner,
                    f.company,
                    lounge.id,
                    RoomRosterChange::Remove(f.member_principal),
                )
                .await
        }
    });
    wait_until_backends_are_blocked(f.pool(), 1).await;
    let inbound = tokio::spawn({
        let f = f.clone();
        async move { try_post_as(&f, lounge.id, f.member, None).await }
    });
    wait_until_backends_are_blocked(f.pool(), 2).await;
    blocker.commit().await.unwrap();
    remove.await.unwrap().unwrap();
    let refused = inbound.await.unwrap();
    assert!(
        matches!(refused, Err(AppError::Superseded(_))),
        "superseded, nothing stored: {refused:?}"
    );
    let retried = post_as(&f, lounge.id, f.member, None).await;
    assert!(
        !retried.accepted,
        "routed again, the former member is refused"
    );
}

/// Retirement does not take the gate (09R-P01-D1 r2 F3): a teammate removed while a routed
/// message waits makes that commit refuse; a message committed before the removal stays; in
/// both orders nothing of the membership survives and the next message is refused.
#[tokio::test]
async fn room_membership_competing_retirement_vs_inbound() {
    use crate::use_cases::company_invite::CompanyInvitePersistence;
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let (leaver, leaver_principal) = teammate(f.pool(), f.company, "member").await;
    let (_, stayer) = teammate(f.pool(), f.company, "member").await;
    verify(&f, &[leaver, f.member]).await;
    let lounge = room(
        &f,
        "retirement",
        f.root_id().await,
        &[leaver_principal, f.member_principal, stayer],
    )
    .await;
    // Commit first: stored before the removal.
    let before = post_as(&f, lounge.id, leaver, None).await;
    assert!(before.accepted, "{:?}", before.rejection);

    // Retirement first: the routed commit waits at the gate while the removal commits.
    let blocker = hold_gate(&f, lounge.id).await;
    let inbound = tokio::spawn({
        let f = f.clone();
        async move { try_post_as(&f, lounge.id, leaver, None).await }
    });
    wait_until_backends_are_blocked(f.pool(), 1).await;
    CompanyInvitePersistence::remove_member(
        &f.persistence,
        crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: f.owner,
            company_id: f.company,
            member_user_id: leaver,
        },
    )
    .await
    .expect("retirement does not wait for the gate");
    blocker.commit().await.unwrap();
    let refused = inbound.await.unwrap();
    assert!(
        matches!(refused, Err(AppError::Superseded(_))),
        "superseded by the retirement's revision: {refused:?}"
    );
    assert!(
        !roster(&f, lounge.id)
            .await
            .contains(&leaver_principal.as_uuid())
    );
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.member_principal, stayer])
    );
    let after = post_as(&f, lounge.id, leaver, None).await;
    assert!(!after.accepted, "the former member is refused");
}

/// An add and the principal's demotion: either the add commits first and the demotion removes
/// the row, or the add sees the external principal and is refused. Never a surviving row.
#[tokio::test]
async fn room_membership_competing_add_vs_demotion() {
    use crate::use_cases::agent::AgentPersistence;
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let draft = agent_principal(f.pool(), f.company, "racing-draft").await;
    let lounge = room(&f, "demotion", f.root_id().await, &[]).await;
    let agent: Uuid = sqlx::query_scalar("SELECT agent_id FROM principals WHERE id = $1")
        .bind(draft.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
    let blocker = hold_company(&f).await;
    let add = tokio::spawn({
        let f = f.clone();
        async move {
            channels(&f)
                .change_room_roster(f.owner, f.company, lounge.id, RoomRosterChange::Add(draft))
                .await
        }
    });
    wait_until_backends_are_blocked(f.pool(), 1).await;
    let delete = tokio::spawn({
        let f = f.clone();
        async move { AgentPersistence::delete(&f.persistence, agent).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    blocker.commit().await.unwrap();
    let added = add.await.unwrap();
    delete.await.unwrap().expect("the agent deletes");
    assert!(
        added.is_ok() || matches!(added, Err(AppError::BadRequest(_))),
        "{added:?}"
    );
    assert!(roster(&f, lounge.id).await.is_empty());
    assert!(grants(&f, lounge.id).await.is_empty());
}
