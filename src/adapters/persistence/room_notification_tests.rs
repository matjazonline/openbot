//! `room_notification_` (plan 09 p02 B2, 02C; gate 09R-P02-D1 D1.8 + r2 F3): a room message's person
//! addressees get one in-product notice each, pinned to the membership captured when it was written
//! and withdrawn when they can no longer read it.
use super::*;
use crate::adapters::persistence::test_support::notification_worker;
use crate::application::notification::NotificationPersistence;
use crate::entities::notification::{NotificationSourceKind, NotificationState};

/// A fixture on its own database: the worker drains every pending event it can see.
async fn isolated() -> Option<(
    crate::adapters::persistence::test_support::OwnDatabase,
    Departments,
)> {
    let database = own_database().await?;
    let f = Departments::on(database.pool.clone()).await;
    Some((database, f))
}

async fn project(f: &Departments) {
    notification_worker(&f.persistence, Default::default())
        .drain_once()
        .await
        .unwrap();
    let unfinished: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notification_events WHERE company_id=$1 AND status<>'projected'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(unfinished, 0, "every event projected");
}

/// `(recipient principal, state)` of every room-mention notice, in principal order.
async fn notices(f: &Departments) -> Vec<(Uuid, String)> {
    sqlx::query_as(
        "SELECT recipient_principal_id, state FROM notifications \
          WHERE company_id=$1 AND source_kind='room_mention' ORDER BY recipient_principal_id, created_at",
    )
    .bind(f.company)
    .fetch_all(f.pool())
    .await
    .unwrap()
}

async fn events_for(f: &Departments, principal: PrincipalId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM notification_events AS event \
           JOIN room_message_addressees AS addressee ON addressee.company_id=event.company_id \
            AND addressee.id=event.source_id \
          WHERE event.company_id=$1 AND event.source_kind='room_mention' AND addressee.principal_id=$2",
    )
    .bind(f.company)
    .bind(principal.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

async fn user_of(f: &Departments, principal: PrincipalId) -> Uuid {
    sqlx::query_scalar("SELECT user_id FROM principals WHERE company_id=$1 AND id=$2")
        .bind(f.company)
        .bind(principal.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn mention(
    f: &Departments,
    room: Uuid,
    author: Uuid,
    named: &[PrincipalId],
    thread: Option<Uuid>,
    reply_to: Option<CanonicalMessageId>,
) -> (Uuid, CanonicalMessageId) {
    let mut body = String::from("ping");
    let mut spans = Vec::new();
    for principal in named {
        let token = format!("@{}", handle(f, *principal).await);
        body.push(' ');
        let start = body.len();
        body.push_str(&token);
        spans.push(MentionSpan {
            start,
            end: body.len(),
            principal: *principal,
        });
    }
    stored(
        &send(f, room, author, &body, thread, reply_to, spans)
            .await
            .unwrap(),
    )
}

/// Exactly the addressed persons: no notice for the author, an agent addressee, or an unaddressed
/// member; a repeated mention and a reply that also mentions the parent's author give one notice;
/// the notice links to the room thread; nothing creates a direct inbox entry or a thread.
#[tokio::test]
async fn room_notification_exact_recipients_dedupe_and_no_direct_copy() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (_, carol) = teammate(f.pool(), f.company, "member").await;
    let (_, dave) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "notices",
        f.root_id().await,
        &[
            f.member_principal,
            f.owner_principal,
            carol,
            dave,
            f.agent_principal,
        ],
    )
    .await;
    let threads_before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM threads WHERE company_id=$1")
            .bind(f.company)
            .fetch_one(f.pool())
            .await
            .unwrap();
    let (thread, root) = mention(
        &f,
        lounge.id,
        f.member,
        &[
            f.owner_principal,
            carol,
            f.owner_principal,
            f.agent_principal,
            f.member_principal,
        ],
        None,
        None,
    )
    .await;
    // Carol replies to the member's message and also mentions them: one addressee row, one notice.
    let carol_user = user_of(&f, carol).await;
    mention(
        &f,
        lounge.id,
        carol_user,
        &[f.member_principal],
        Some(thread),
        Some(root),
    )
    .await;
    let rows = |f: &Departments| {
        let pool = f.pool().clone();
        let company = f.company;
        async move {
            sqlx::query_as::<_, (i64, i64, i64)>(
                "SELECT (SELECT count(*) FROM messages WHERE company_id=$1), \
                        (SELECT count(*) FROM thread_messages WHERE company_id=$1), \
                        (SELECT count(*) FROM workflow_message_intents WHERE company_id=$1)",
            )
            .bind(company)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let before = rows(&f).await;
    project(&f).await;
    // Projection re-enters nothing: no message, association or intent is created.
    assert_eq!(rows(&f).await, before);
    let mut expected = vec![
        (f.owner_principal.as_uuid(), "active".to_string()),
        (carol.as_uuid(), "active".to_string()),
        (f.member_principal.as_uuid(), "active".to_string()),
    ];
    expected.sort();
    assert_eq!(notices(&f).await, expected);
    assert_eq!(events_for(&f, f.agent_principal).await, 0);
    assert_eq!(events_for(&f, dave).await, 0);
    assert_eq!(events_for(&f, f.member_principal).await, 1);
    let page = f
        .persistence
        .list_notifications(f.company, f.owner, f.owner_principal, &[lounge.id])
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(
        page.items[0].source_kind,
        NotificationSourceKind::RoomMention
    );
    let href = f
        .persistence
        .open_notification(
            f.company,
            f.owner,
            f.owner_principal,
            &[lounge.id],
            page.items[0].id,
        )
        .await
        .unwrap();
    assert_eq!(
        href,
        format!(
            "/ui?company_id={}&channel_id={}&thread_id={thread}",
            f.company, lounge.id
        )
    );
    // Notices are rows only: no direct-inbox association and no new thread.
    let direct: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages WHERE company_id=$1 AND principal_id IS NOT NULL",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(direct, 0);
    let threads_after: i64 = sqlx::query_scalar("SELECT count(*) FROM threads WHERE company_id=$1")
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(threads_after, threads_before + 1, "only the room thread");
}

/// Two deliveries of the same email held at the room gate until both wait, then released together,
/// and a later redelivery: one stored message, one event, one notice.
#[tokio::test]
async fn room_notification_redelivery_and_competing_deliveries_notify_once() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let f = Arc::new(f);
    verify_emails(&f, &[f.member]).await;
    let lounge = room(
        &f,
        "mailnotice",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let owner = handle(&f, f.owner_principal).await;
    let body = format!("hi @{owner}");
    let mut gate = f.pool().begin().await.unwrap();
    crate::adapters::persistence::channel_gate::acquire_channel_gate_on(
        &mut gate,
        crate::adapters::persistence::channel_gate::ChannelGateKey::new(f.company, lounge.id),
        crate::adapters::persistence::channel_gate::ChannelGateAccess::ChangeSettings,
    )
    .await
    .unwrap();
    let racers: Vec<_> = (0..2)
        .map(|_| {
            let f = f.clone();
            let body = body.clone();
            tokio::spawn(async move {
                let inbound =
                    mail_message(&f, f.member, &["mailnotice"], "race-1", Some(&body), None).await;
                crate::adapters::persistence::test_support::thread_use_cases(&f.persistence, DOMAIN)
                    .ingest(inbound)
                    .await
            })
        })
        .collect();
    // Both deliveries are inside their commit, waiting (at the gate or behind the other's
    // per-message lock), before either can finish.
    wait_until_backends_are_blocked(f.pool(), 2).await;
    gate.commit().await.unwrap();
    let mut stored_messages = Vec::new();
    for racer in racers {
        match racer.await.unwrap() {
            Ok(result) => {
                assert!(result.accepted, "{:?}", result.rejection);
                stored_messages.extend(result.inbound_message.map(|message| message.canonical_id));
            }
            // A loser that lost the race to a now-changed state is superseded, storing nothing.
            Err(AppError::Superseded(_)) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    stored_messages.dedup();
    assert_eq!(
        stored_messages.len(),
        1,
        "both report the one stored message"
    );
    mail(&f, f.member, &["mailnotice"], "race-1", Some(&body), None).await;
    assert_eq!(room_messages(&f, lounge.id).await, 1);
    assert_eq!(events_for(&f, f.owner_principal).await, 1);
    project(&f).await;
    assert_eq!(
        notices(&f).await,
        vec![(f.owner_principal.as_uuid(), "active".to_string())]
    );
}

/// Roster removal withdraws an active notice and makes a pending one project as withdrawn; adding
/// the member back revives neither. Removal from the company withdraws too.
#[tokio::test]
async fn room_notification_roster_and_company_removal_withdraw_without_revival() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (carol_user, carol) = teammate(f.pool(), f.company, "member").await;
    let (dave_user, dave) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "leaving",
        f.root_id().await,
        &[f.member_principal, carol, dave],
    )
    .await;
    mention(&f, lounge.id, f.member, &[carol, dave], None, None).await;
    project(&f).await;
    let roster = |change| {
        let f = &f;
        async move {
            channels(f)
                .change_room_roster(f.owner, f.company, lounge.id, change)
                .await
                .unwrap()
        }
    };
    roster(crate::application::ports::channel::RoomRosterChange::Remove(carol)).await;
    let state = |principal: PrincipalId| {
        let f = &f;
        async move {
            notices(f)
                .await
                .into_iter()
                .filter(|(recipient, _)| *recipient == principal.as_uuid())
                .map(|(_, state)| state)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(state(carol).await, vec!["withdrawn".to_string()]);
    assert_eq!(state(dave).await, vec!["active".to_string()]);
    // A notice still pending when its recipient leaves projects as withdrawn.
    let (_, erin) = teammate(f.pool(), f.company, "member").await;
    roster(crate::application::ports::channel::RoomRosterChange::Add(
        erin,
    ))
    .await;
    mention(&f, lounge.id, f.member, &[erin], None, None).await;
    roster(crate::application::ports::channel::RoomRosterChange::Remove(erin)).await;
    project(&f).await;
    let erin_user = user_of(&f, erin).await;
    assert!(
        f.persistence
            .list_notifications(f.company, erin_user, erin, &[lounge.id])
            .await
            .unwrap()
            .items
            .iter()
            .all(|item| item.state != NotificationState::Active)
    );
    // Back on the roster: the old notice stays withdrawn.
    roster(crate::application::ports::channel::RoomRosterChange::Add(
        carol,
    ))
    .await;
    assert_eq!(state(carol).await, vec!["withdrawn".to_string()]);
    let listed = f
        .persistence
        .list_notifications(f.company, carol_user, carol, &[lounge.id])
        .await
        .unwrap();
    assert!(
        listed
            .items
            .iter()
            .all(|item| item.state != NotificationState::Active)
    );
    // An owner addressee removed from the roster loses the notice too (they could still read the
    // room); an event pending across remove → re-add projects withdrawn (09R-P02-D1 r4).
    roster(crate::application::ports::channel::RoomRosterChange::Add(
        f.owner_principal,
    ))
    .await;
    mention(&f, lounge.id, f.member, &[f.owner_principal], None, None).await;
    project(&f).await;
    assert_eq!(state(f.owner_principal).await, vec!["active".to_string()]);
    roster(crate::application::ports::channel::RoomRosterChange::Remove(f.owner_principal)).await;
    assert_eq!(
        state(f.owner_principal).await,
        vec!["withdrawn".to_string()]
    );
    mention(&f, lounge.id, f.member, &[dave], None, None).await;
    roster(crate::application::ports::channel::RoomRosterChange::Remove(dave)).await;
    roster(crate::application::ports::channel::RoomRosterChange::Add(
        dave,
    ))
    .await;
    project(&f).await;
    // The first notice ended with dave's first tenure; the pending one projected withdrawn, which
    // writes no row, so it never became active.
    assert_eq!(events_for(&f, dave).await, 2);
    assert_eq!(state(dave).await, vec!["withdrawn".to_string()]);
    // A mention under the new tenure is active; removal from the company withdraws it.
    mention(&f, lounge.id, f.member, &[dave], None, None).await;
    project(&f).await;
    assert_eq!(
        state(dave).await,
        vec!["withdrawn".to_string(), "active".to_string()]
    );
    crate::use_cases::company_invite::CompanyInvitePersistence::remove_member(
        &f.persistence,
        crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: f.owner,
            company_id: f.company,
            member_user_id: dave_user,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        state(dave).await,
        vec!["withdrawn".to_string(), "withdrawn".to_string()]
    );
}

/// A notice is readable only while the message is within the recipient's level: an addressed
/// message above a lowered level withdraws the notice (built raw: human messages are level 0 and
/// agent-origin recipients arrive with p03).
#[tokio::test]
async fn room_notification_level_drop_withdraws() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (carol_user, carol) = teammate(f.pool(), f.company, "member").await;
    sqlx::query(
        "UPDATE department_members SET access_level=5 \
          WHERE company_id=$1 AND principal_id=$2 AND root_user_id=$3",
    )
    .bind(f.company)
    .bind(carol.as_uuid())
    .bind(carol_user)
    .execute(f.pool())
    .await
    .unwrap();
    let lounge = room(
        &f,
        "levels",
        f.root_id().await,
        &[f.member_principal, carol, f.agent_principal],
    )
    .await;
    let (thread, _) = stored(
        &send(&f, lounge.id, f.member, "open", None, None, vec![])
            .await
            .unwrap(),
    );
    let message = Uuid::new_v4();
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query(
        "INSERT INTO messages(id,company_id,author_principal_id,subject,clean_text_body,direction,role,\
             correlation_id,content_hash,audience,access_level,content_exact) \
         VALUES ($1,$2,$3,'s','for carol','outbound','agent',$4,decode(repeat('ef',32),'hex'),\
             'external_conversation',3,true)",
    )
    .bind(message)
    .bind(f.company)
    .bind(f.agent_principal.as_uuid())
    .bind(Uuid::new_v4())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) \
         VALUES ($1, $2, $3, $4, $5, 'conversation')",
    )
    .bind(Uuid::new_v4())
    .bind(f.company)
    .bind(lounge.id)
    .bind(thread)
    .bind(message)
    .execute(&mut *tx)
    .await
    .unwrap();
    crate::adapters::persistence::room_addressing::record_on(
        &mut tx,
        crate::adapters::persistence::room_addressing::AddressingKey {
            company_id: f.company,
            room_id: lounge.id,
            thread_id: thread,
            message_id: message,
        },
        crate::entities::room_addressing::AddressingOrigin::Agent,
        &crate::entities::room_addressing::RoomAddressing {
            source: crate::entities::room_addressing::MentionSource::Structured,
            addressees: vec![crate::entities::room_addressing::RoomAddressee {
                principal: carol,
                reason: crate::entities::room_addressing::AddressReason::Mention,
                settings_revision: 0,
            }],
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    project(&f).await;
    assert_eq!(
        notices(&f).await,
        vec![(carol.as_uuid(), "active".to_string())]
    );
    sqlx::query(
        "UPDATE department_members SET access_level=1 \
          WHERE company_id=$1 AND principal_id=$2 AND root_user_id=$3",
    )
    .bind(f.company)
    .bind(carol.as_uuid())
    .bind(carol_user)
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(
        notices(&f).await,
        vec![(carol.as_uuid(), "withdrawn".to_string())]
    );
}

/// A deleted source resolves its notice; the schema refuses a notice or event that is not the
/// addressee's own, and rewriting a notice's identity.
#[tokio::test]
async fn room_notification_deleted_source_resolves_and_guards_refuse_forgeries() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (_, carol) = teammate(f.pool(), f.company, "member").await;
    let (dave_user, dave) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "guarded",
        f.root_id().await,
        &[f.member_principal, carol, dave],
    )
    .await;
    let (_, message) = mention(&f, lounge.id, f.member, &[carol], None, None).await;
    project(&f).await;
    let (event, source, membership, actor): (Uuid, Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT id, source_id, direct_membership_id, actor_principal_id FROM notification_events \
          WHERE company_id=$1 AND source_kind='room_mention'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let dave_membership: Uuid = sqlx::query_scalar("SELECT id FROM membership_of($2, $1)")
        .bind(f.company)
        .bind(dave_user)
        .fetch_one(f.pool())
        .await
        .unwrap();
    // An event for the addressee under another member's membership (the guard runs before the
    // identity key would see the duplicate).
    assert_ne!(membership, dave_membership);
    let forged = sqlx::query(
        "INSERT INTO notification_events(company_id,source_kind,source_id,action_kind,source_generation,\
             actor_principal_id,direct_membership_id) \
         VALUES ($1,'room_mention',$2,'room_mention_received',1,$3,$4)",
    )
    .bind(f.company)
    .bind(source)
    .bind(actor)
    .bind(dave_membership)
    .execute(f.pool())
    .await;
    assert_eq!(refused_by(forged), "room_mention_event_source");
    // A notice for someone the message did not address.
    let wrong = sqlx::query(
        "INSERT INTO notifications(company_id,recipient_user_id,recipient_principal_id,event_id,source_kind,\
             source_id,action_kind,source_generation,channel_id) \
         VALUES ($1,$2,$3,$4,'room_mention',$5,'room_mention_received',1,$6)",
    )
    .bind(f.company)
    .bind(dave_user)
    .bind(dave.as_uuid())
    .bind(event)
    .bind(source)
    .bind(lounge.id)
    .execute(f.pool())
    .await;
    assert_eq!(refused_by(wrong), "room_mention_notification_recipient");
    // An event naming another tenure, and a rewrite of the captured tenure.
    let forged_tenure = sqlx::query(
        "INSERT INTO notification_events(company_id,source_kind,source_id,action_kind,source_generation,\
             actor_principal_id,direct_membership_id,room_member_id) \
         VALUES ($1,'room_mention',$2,'room_mention_received',1,$3,$4,gen_random_uuid())",
    )
    .bind(f.company)
    .bind(source)
    .bind(actor)
    .bind(membership)
    .execute(f.pool())
    .await;
    assert_eq!(refused_by(forged_tenure), "room_mention_event_source");
    let retenure =
        sqlx::query("UPDATE notification_events SET room_member_id=gen_random_uuid() WHERE id=$1")
            .bind(event)
            .execute(f.pool())
            .await;
    assert_eq!(
        refused_by(retenure),
        "workflow_guard:guard_notification_event_identity"
    );
    // The tenure ends; a re-inserted roster row cannot choose the old tenure id back.
    let old_tenure: Uuid =
        sqlx::query_scalar("SELECT room_member_id FROM notification_events WHERE id=$1")
            .bind(event)
            .fetch_one(f.pool())
            .await
            .unwrap();
    channels(&f)
        .change_room_roster(
            f.owner,
            f.company,
            lounge.id,
            crate::application::ports::channel::RoomRosterChange::Remove(carol),
        )
        .await
        .unwrap();
    assert_eq!(
        notices(&f).await,
        vec![(carol.as_uuid(), "withdrawn".to_string())]
    );
    sqlx::query(
        "INSERT INTO room_members (id, company_id, channel_id, principal_id, created_by) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(old_tenure)
    .bind(f.company)
    .bind(lounge.id)
    .bind(carol.as_uuid())
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .execute(f.pool())
    .await
    .unwrap();
    let minted: Uuid =
        sqlx::query_scalar("SELECT id FROM room_members WHERE channel_id=$1 AND principal_id=$2")
            .bind(lounge.id)
            .bind(carol.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_ne!(minted, old_tenure, "the guard mints the tenure id");
    // Reactivating the notice of an ended tenure is refused.
    let revive = sqlx::query(
        "UPDATE notifications SET state='active' WHERE company_id=$1 AND source_kind='room_mention'",
    )
    .bind(f.company)
    .execute(f.pool())
    .await;
    assert_eq!(refused_by(revive), "room_mention_notification_recipient");
    let rewrite = sqlx::query(
        "UPDATE notifications SET channel_id=NULL WHERE company_id=$1 AND source_kind='room_mention'",
    )
    .bind(f.company)
    .execute(f.pool())
    .await;
    assert_eq!(refused_by(rewrite), "room_mention_notification_identity");
    // Under carol's new tenure a fresh mention is active; deleting its association removes the
    // header and addressees, which resolves that notice (the withdrawn one stays withdrawn).
    let (_, second) = mention(&f, lounge.id, f.member, &[carol], None, None).await;
    project(&f).await;
    assert_eq!(
        notices(&f).await,
        vec![
            (carol.as_uuid(), "withdrawn".to_string()),
            (carol.as_uuid(), "active".to_string())
        ]
    );
    sqlx::query("DELETE FROM thread_messages WHERE company_id=$1 AND message_id=$2")
        .bind(f.company)
        .bind(second.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    assert_eq!(
        notices(&f).await,
        vec![
            (carol.as_uuid(), "withdrawn".to_string()),
            (carol.as_uuid(), "resolved".to_string())
        ]
    );
    let _ = message;
}

#[path = "room_notification_race_tests.rs"]
mod races;
