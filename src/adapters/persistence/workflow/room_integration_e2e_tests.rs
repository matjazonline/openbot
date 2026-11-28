//! Plan 09 p06 B1: the coordination items the final phase owns (09R-C006 r2, 09R-C007 r1).
use super::*;

/// The bodies stored in `thread`, oldest first.
async fn stored_bodies(d: &Deployment, thread: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT message.clean_text_body FROM thread_messages AS association \
         JOIN messages AS message ON message.company_id = association.company_id \
           AND message.id = association.message_id \
         WHERE association.company_id = $1 AND association.thread_id = $2 \
         ORDER BY message.created_at, message.id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// 09R-C006 r2: a product post is what its author typed, so the ingest keeps it whole. The same
/// text posted twice into one thread is two messages with the full text, in a room and in a desk;
/// a post repeating an earlier line or carrying a `>` line keeps those words too. Before the fix
/// the second identical post was stored with an empty body (stripped as quoted history).
#[tokio::test]
async fn room_integration_an_identical_product_post_is_stored_whole_in_a_room_and_a_desk() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let owner = owner_principal(&d).await;
    let room = open_room(&d, "twice", &[owner]).await;
    let text = "Thanks\nplease look";
    for channel in [room, d.channel] {
        let (thread, _) = ask_in(&d, channel, None, &[], text).await;
        ask_in(&d, channel, Some(thread), &[], text).await;
        ask_in(&d, channel, Some(thread), &[], "Thanks").await;
        ask_in(&d, channel, Some(thread), &[], "> please look\nmy answer").await;
        assert_eq!(
            stored_bodies(&d, thread).await,
            [text, text, "Thanks", "> please look\nmy answer"],
            "channel {channel}: every post is stored as written"
        );
    }
}

/// A verified person in the company with `role`: their account, principal and email.
pub(super) async fn verified_person(
    d: &Deployment,
    role: crate::entities::company_member::CompanyAccessRole,
) -> (Uuid, Uuid, String) {
    let pool = d.p().pool();
    let user = Uuid::new_v4();
    let email = format!("{}@example.test", user.simple());
    sqlx::query(
        "INSERT INTO users (id, username, email, password_hash, email_verified_at) \
         VALUES ($1, $2, $3, 'test', clock_timestamp())",
    )
    .bind(user)
    .bind(user.simple().to_string())
    .bind(&email)
    .execute(pool)
    .await
    .unwrap();
    let principal = crate::adapters::persistence::test_support::insert_root_member(
        pool,
        d.fixture.target.company,
        user,
        role,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    let mut connection = pool.acquire().await.unwrap();
    crate::adapters::persistence::participant::create_person_principal_on(
        &mut connection,
        d.fixture.target.company.as_uuid(),
        user,
        "Person",
        &email,
    )
    .await
    .unwrap();
    (user, principal.as_uuid(), email)
}

/// 09R-C007 item 3: the delivery recheck of a room's email (`room_email_refusal_on`) and room
/// admission (`Channel::participant_access`) decide the same way over every role and roster
/// standing. The SQL reads facts and calls `room_participant_authorized`; this matrix guards the
/// facts — owner, membership role, roster row versus materialized `participate` grant.
#[tokio::test]
async fn room_integration_the_room_email_recheck_and_room_admission_agree_over_roles_and_roster() {
    use crate::application::ports::channel::RoomRosterChange;
    use crate::application::ports::participant::PrincipalAccessPersistence;
    use crate::entities::company_member::CompanyAccessRole;
    use crate::use_cases::company_invite::CompanyInvitePersistence;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let company = d.fixture.target.company.as_uuid();
    let owner_email: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
        .bind(d.fixture.target.actor.user_id())
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    // The owner's address is verified too: the recheck only ever emails a verified address.
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(d.fixture.target.actor.user_id())
        .execute(d.p().pool())
        .await
        .unwrap();
    crate::adapters::persistence::participant::create_person_principal_on(
        &mut d.p().pool().acquire().await.unwrap(),
        company,
        d.fixture.target.actor.user_id(),
        "Owner",
        &owner_email,
    )
    .await
    .unwrap();
    let (_, admin, admin_email) = verified_person(&d, CompanyAccessRole::Admin).await;
    let (_, member, member_email) = verified_person(&d, CompanyAccessRole::Member).await;
    let (leaver_user, leaver, leaver_email) = verified_person(&d, CompanyAccessRole::Member).await;
    let owner = owner_principal(&d).await;
    let room = open_room(&d, "matrix", &[owner, admin, member, leaver]).await;
    let roster = async |change| {
        ChannelPersistence::change_room_roster(
            d.p(),
            d.fixture.target.actor,
            company,
            room,
            change,
        )
        .await
        .unwrap();
    };
    // Both sides of one case, (recheck, admission); `None` when no verified person answers.
    let decide = async |email: &str| {
        let mut connection = d.p().pool().acquire().await.unwrap();
        let receiver =
            crate::adapters::persistence::workflow::message::receipts::room_email_receiver_on(
                &mut connection,
                company,
                room,
                email,
            )
            .await
            .unwrap();
        let channel = ChannelPersistence::get_by_id(d.p(), room)
            .await
            .unwrap()
            .unwrap();
        let context = d
            .p()
            .access_context_for_identity(
                company,
                &crate::application::ports::thread::qualified_email_identity(email.to_owned())
                    .unwrap(),
            )
            .await
            .unwrap();
        (
            receiver.map(|receiver| receiver.authorized().unwrap()),
            channel.participant_access(context).authorized,
        )
    };
    let people = [
        ("owner", owner, owner_email.as_str()),
        ("admin", admin, admin_email.as_str()),
        ("member", member, member_email.as_str()),
    ];
    let mut cases = Vec::new();
    for listed in [true, false] {
        for (name, principal, email) in people {
            let (recheck, admission) = decide(email).await;
            cases.push((name, listed, recheck, admission));
            if listed && name != "owner" {
                roster(RoomRosterChange::Remove(
                    crate::entities::transport::PrincipalId::new(principal),
                ))
                .await;
            }
        }
        if listed {
            // Removing the owner from the roster leaves the owner exemption to decide.
            roster(RoomRosterChange::Remove(
                crate::entities::transport::PrincipalId::new(owner),
            ))
            .await;
        }
    }
    // A member who left the company: listed until the removal, then a stranger.
    d.p()
        .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: d.fixture.target.actor.user_id(),
            company_id: company,
            member_user_id: leaver_user,
        })
        .await
        .unwrap();
    let (recheck, admission) = decide(&leaver_email).await;
    cases.push(("left the company", true, recheck, admission));
    for (name, listed, recheck, admission) in &cases {
        assert_eq!(
            recheck.unwrap_or(false),
            *admission,
            "{name}, listed {listed}: recheck {recheck:?}, admission {admission}"
        );
    }
    let expected = [
        ("owner", true, true),
        ("admin", true, true),
        ("member", true, true),
        ("owner", false, true),
        ("admin", false, false),
        ("member", false, false),
        ("left the company", true, false),
    ];
    assert_eq!(
        cases
            .iter()
            .map(|(name, listed, _, admission)| (*name, *listed, *admission))
            .collect::<Vec<_>>(),
        expected
    );
    // Every current member is a verified person the recheck finds.
    assert!(cases[..6].iter().all(|case| case.2.is_some()), "{cases:?}");
}
