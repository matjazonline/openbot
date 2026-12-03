//! `room_reply_addressing_` and `room_origin_`: reply addressing over the product and email, and
//! the origin a room message's header records (09R-P02-D1 D1.3, D1.5).
use super::*;

#[tokio::test]
async fn room_reply_addressing_explicit_reply_mentions_and_removed_author() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (carol_user, carol) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "replies",
        f.root_id().await,
        &[f.member_principal, f.owner_principal, carol],
    )
    .await;
    let opened = send(&f, lounge.id, f.owner, "kickoff", None, None, vec![])
        .await
        .unwrap();
    let (thread, root) = stored(&opened);
    // A plain message right after another member's (no reply target) addresses nobody, though
    // canonical ingress threads it onto that message.
    let plain = send(&f, lounge.id, f.member, "fyi", Some(thread), None, vec![])
        .await
        .unwrap();
    let (_, plain) = stored(&plain);
    assert!(addressees(&f, lounge.id, plain).await.is_empty());
    // Reply with no mentions addresses the parent's author.
    let reply = send(
        &f,
        lounge.id,
        f.member,
        "agreed",
        Some(thread),
        Some(root),
        vec![],
    )
    .await
    .unwrap();
    let (_, reply) = stored(&reply);
    assert_eq!(
        addressees(&f, lounge.id, reply).await,
        vec![(f.owner_principal.as_uuid(), "reply".into())]
    );
    // Explicit mentions take precedence over the reply.
    let carol_handle = handle(&f, carol).await;
    let body = format!("@{carol_handle} instead");
    let mentioned = send(
        &f,
        lounge.id,
        f.member,
        &body,
        Some(thread),
        Some(root),
        vec![span(&body, &format!("@{carol_handle}"), carol)],
    )
    .await
    .unwrap();
    let (_, mentioned) = stored(&mentioned);
    assert_eq!(
        addressees(&f, lounge.id, mentioned).await,
        vec![(carol.as_uuid(), "mention".into())]
    );
    // Replying to oneself addresses nobody.
    let own = send(
        &f,
        lounge.id,
        f.member,
        "me again",
        Some(thread),
        Some(reply),
        vec![],
    )
    .await
    .unwrap();
    let (_, own) = stored(&own);
    assert!(addressees(&f, lounge.id, own).await.is_empty());
    // Carol speaks, then leaves the room: a reply to her addresses nobody.
    let carol_post = send(&f, lounge.id, carol_user, "bye", Some(thread), None, vec![])
        .await
        .unwrap();
    let (_, carol_message) = stored(&carol_post);
    channels(&f)
        .change_room_roster(
            f.owner,
            f.company,
            lounge.id,
            crate::application::ports::channel::RoomRosterChange::Remove(carol),
        )
        .await
        .unwrap();
    let late = send(
        &f,
        lounge.id,
        f.member,
        "noted",
        Some(thread),
        Some(carol_message),
        vec![],
    )
    .await
    .unwrap();
    let (_, late) = stored(&late);
    assert!(addressees(&f, lounge.id, late).await.is_empty());
}

#[tokio::test]
async fn room_reply_addressing_foreign_and_unreadable_parents_are_refused() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(
        &f,
        "parents",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let elsewhere = room(&f, "parents-two", f.root_id().await, &[f.member_principal]).await;
    let (thread, _) = stored(
        &send(&f, lounge.id, f.owner, "here", None, None, vec![])
            .await
            .unwrap(),
    );
    let (_, foreign) = stored(
        &send(&f, elsewhere.id, f.member, "there", None, None, vec![])
            .await
            .unwrap(),
    );
    let refused = send(
        &f,
        lounge.id,
        f.member,
        "re",
        Some(thread),
        Some(foreign),
        vec![],
    )
    .await
    .unwrap();
    assert!(!refused.accepted, "a parent in another room is refused");
    // A parent above the sender's level (a stamped agent message, as p03 will publish).
    let secret = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO messages(id,company_id,author_principal_id,subject,clean_text_body,direction,role,\
             correlation_id,content_hash,audience,access_level,content_exact) \
         VALUES ($1,$2,$3,'s','classified','outbound','agent',$4,decode(repeat('ab',32),'hex'),\
             'external_conversation',5,true)",
    )
    .bind(secret)
    .bind(f.company)
    .bind(f.agent_principal.as_uuid())
    .bind(Uuid::new_v4())
    .execute(f.pool())
    .await
    .unwrap();
    crate::application::ports::thread::ThreadPersistence::associate_message(
        &f.persistence,
        thread,
        CanonicalMessageId::new(secret),
        crate::entities::message::ThreadEntryKind::Note,
    )
    .await
    .unwrap();
    let above = send(
        &f,
        lounge.id,
        f.member,
        "re",
        Some(thread),
        Some(CanonicalMessageId::new(secret)),
        vec![],
    )
    .await
    .unwrap();
    assert!(
        !above.accepted,
        "a parent above the sender's level is refused"
    );
    assert_eq!(
        above.rejection,
        Some(crate::use_cases::thread::IngestRejection::UnknownRecipient)
    );
}

/// Origin comes from authenticated facts: a person's product or mail message is `human`. The
/// agent cases are `room_origin_relay_` and `room_origin_workflow_writer_`; agent notices target a
/// principal inbox only (`agent_notice_message.rs`), so none reaches a room.
#[tokio::test]
async fn room_origin_person_messages_are_human() {
    let Some(f) = Departments::new().await else {
        return;
    };
    verify_emails(&f, &[f.member]).await;
    let lounge = room(
        &f,
        "origins",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let (_, product) = stored(
        &send(&f, lounge.id, f.member, "product", None, None, vec![])
            .await
            .unwrap(),
    );
    let (_, mailed) =
        stored(&mail(&f, f.member, &["origins"], "origin-1", Some("mail"), None).await);
    for message in [product, mailed] {
        assert_eq!(headers(&f, message).await[0].1, "human");
    }
}

/// Structured spans are a product caller's alone: an external email or an internal relay carrying
/// them (forged into its directives; the real relay builds none, `ingest/relay.rs`) is refused
/// before commit and stores nothing.
#[tokio::test]
async fn room_origin_structured_spans_on_email_and_relay_ingress_are_refused() {
    let Some(f) = Departments::new().await else {
        return;
    };
    verify_emails(&f, &[f.member]).await;
    let lounge = room(
        &f,
        "forged",
        f.root_id().await,
        &[f.member_principal, f.owner_principal, f.agent_principal],
    )
    .await;
    let owner = handle(&f, f.owner_principal).await;
    let body = format!("hi @{owner}");
    let use_cases =
        crate::adapters::persistence::test_support::thread_use_cases(&f.persistence, DOMAIN);
    for relay in [false, true] {
        let key = format!("forged-{relay}");
        let mut inbound = mail_message(&f, f.member, &["forged"], &key, Some(&body), None).await;
        inbound.draft.directives.mentions =
            vec![span(&body, &format!("@{owner}"), f.owner_principal)];
        if relay {
            let source = crate::entities::address::AddressTarget::Principal(f.agent_principal);
            inbound.draft.directives.source_target = Some(source);
            inbound.origin = IngressOrigin::Internal {
                company_id: f.company,
                source_target: source,
                // An agent on the roster, so the relay passes the room's access check and
                // reaches addressing. A relay's writer is always an agent: routing and the commit
                // admit a room by `relay_desk_can_participate`, which counts agents only.
                agent_principal: Some(f.agent_principal),
                // A room admits by roster only; no asking unit is needed (plan 11 03B.2).
                asking_unit: None,
                proof: crate::transport::test_support::relay_proof(f.company),
            };
        }
        let refused = use_cases.ingest(inbound).await;
        assert!(
            matches!(refused, Err(AppError::Forbidden(ref message)) if message.contains("structured mentions")),
            "relay={relay}: {refused:?}"
        );
    }
    assert_eq!(room_messages(&f, lounge.id).await, 0);
}

/// The sender retired while their routed commit waits at the room gate: the commit is superseded
/// (the retirement moved the room's revision; a non-person author at commit is refused the same
/// way, 09R-P02-D1 r2 F5.1) and nothing is stored.
#[tokio::test]
async fn room_origin_sender_retired_before_commit_supersedes() {
    use crate::use_cases::company_invite::CompanyInvitePersistence;
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let (leaver, leaver_principal) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "sender-race",
        f.root_id().await,
        &[leaver_principal, f.owner_principal],
    )
    .await;
    let mut blocker = f.pool().begin().await.unwrap();
    crate::adapters::persistence::channel_gate::acquire_channel_gate_on(
        &mut blocker,
        crate::adapters::persistence::channel_gate::ChannelGateKey::new(f.company, lounge.id),
        crate::adapters::persistence::channel_gate::ChannelGateAccess::ChangeSettings,
    )
    .await
    .unwrap();
    let inbound = tokio::spawn({
        let f = f.clone();
        async move { send(&f, lounge.id, leaver, "leaving soon", None, None, vec![]).await }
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
    .unwrap();
    blocker.commit().await.unwrap();
    let refused = inbound.await.unwrap();
    assert!(
        matches!(refused, Err(AppError::Superseded(_))),
        "{refused:?}"
    );
    assert_eq!(room_messages(&f, lounge.id).await, 0);
}

/// Email replies (02B.1; gate r2 F5.3): an `In-Reply-To` naming a member's room message addresses
/// its author; one naming another room's message, or a message above the sender's level, is
/// accepted as a plain message addressing nobody.
#[tokio::test]
async fn room_reply_addressing_email_in_reply_to() {
    let Some(f) = Departments::new().await else {
        return;
    };
    verify_emails(&f, &[f.member, f.owner]).await;
    let lounge = room(
        &f,
        "mail-replies",
        f.root_id().await,
        &[f.member_principal, f.owner_principal, f.agent_principal],
    )
    .await;
    room(
        &f,
        "mail-elsewhere",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let opened = mail(
        &f,
        f.owner,
        &["mail-replies"],
        "owner-1",
        Some("kickoff"),
        None,
    )
    .await;
    let (thread, _) = stored(&opened);
    // Email standing on a thread is party membership (`authorize_thread_injection`); a room member
    // who has not taken part yet is refused as an injection (09R-C003 r3 item 6, p05). Taking
    // part in the product first makes the member a party.
    send(
        &f,
        lounge.id,
        f.member,
        "joining",
        Some(thread),
        None,
        vec![],
    )
    .await
    .unwrap();
    let reply = mail_reply(
        &f,
        f.member,
        &["mail-replies"],
        "member-1",
        "owner-1",
        "agreed",
    )
    .await;
    let (reply_thread, reply_message) = stored(&reply);
    assert_eq!(reply_thread, thread);
    assert_eq!(
        addressees(&f, lounge.id, reply_message).await,
        vec![(f.owner_principal.as_uuid(), "reply".into())]
    );
    // Another room's message.
    mail(
        &f,
        f.owner,
        &["mail-elsewhere"],
        "owner-2",
        Some("there"),
        None,
    )
    .await;
    let foreign = mail_reply(&f, f.member, &["mail-replies"], "member-2", "owner-2", "re").await;
    assert!(foreign.accepted, "{foreign:?}");
    let (_, foreign_message) = stored(&foreign);
    assert_eq!(
        headers(&f, foreign_message).await,
        vec![(lounge.id, "human".into(), "text".into())]
    );
    assert!(addressees(&f, lounge.id, foreign_message).await.is_empty());
    // A message in this thread above the sender's level (a stamped agent message, as p03 will
    // publish), reachable by its mail key. Its author is on the roster, so only the level rule
    // keeps them from being addressed (09R-P02-B1-R3-S5).
    let secret = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO messages(id,company_id,author_principal_id,subject,clean_text_body,direction,role,\
             correlation_id,content_hash,audience,access_level,content_exact) \
         VALUES ($1,$2,$3,'s','classified','outbound','agent',$4,decode(repeat('cd',32),'hex'),\
             'external_conversation',5,true)",
    )
    .bind(secret)
    .bind(f.company)
    .bind(f.agent_principal.as_uuid())
    .bind(Uuid::new_v4())
    .execute(f.pool())
    .await
    .unwrap();
    crate::application::ports::thread::ThreadPersistence::associate_message(
        &f.persistence,
        thread,
        CanonicalMessageId::new(secret),
        crate::entities::message::ThreadEntryKind::Note,
    )
    .await
    .unwrap();
    let mapped = sqlx::query(
        "INSERT INTO external_messages (id, company_id, binding_id, external_message_key, message_id) \
         SELECT gen_random_uuid(), mapping.company_id, mapping.binding_id, \
                replace(mapping.external_message_key, 'owner-1', 'secret-1'), $2 \
           FROM external_messages AS mapping \
           JOIN email_message_metadata AS mail ON mail.company_id = mapping.company_id \
            AND mail.message_id = mapping.message_id \
          WHERE mapping.company_id = $1 AND mail.rfc_message_id LIKE '%owner-1@sender.test%'",
    )
    .bind(f.company)
    .bind(secret)
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(mapped.rows_affected(), 1);
    let above = mail_reply(
        &f,
        f.member,
        &["mail-replies"],
        "member-3",
        "secret-1",
        "re",
    )
    .await;
    assert!(above.accepted, "{above:?}");
    let (_, above_message) = stored(&above);
    assert!(addressees(&f, lounge.id, above_message).await.is_empty());
}
