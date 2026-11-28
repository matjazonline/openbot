//! Plan 09 p02 B1: `room_addressed_write_`, `room_reply_addressing_`, `room_origin_` and the
//! email cases of `room_mention_parse_email_` (gate 09R-P02-D1 r3).
use super::*;
use crate::adapters::protocols::email::{
    EmailIngressAdapter, EmailIngressTrust, VerifiedEmailAuth, parser::RawInboundPayload,
};
use crate::entities::address::AddressTarget;
use crate::entities::auth::AuthVerdict;
use crate::entities::message::CanonicalMessageId;
use crate::entities::room_addressing::MentionSpan;
use crate::use_cases::thread::{
    CanonicalMessageIngress, InboundIngestResult, IngressOrigin, ReplyDelivery,
};

const DOMAIN: &str = "example.test";

/// The principal's address handle, creating one for a fixture principal that has none.
async fn handle(f: &Departments, principal: PrincipalId) -> String {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id = $1 AND principal_id = $2",
    )
    .bind(f.company)
    .bind(principal.as_uuid())
    .fetch_optional(f.pool())
    .await
    .unwrap();
    if let Some(slug) = existing {
        return slug;
    }
    let slug = format!("h{}", &Uuid::new_v4().simple().to_string()[..10]);
    sqlx::query(
        "INSERT INTO addresses (company_id, slug, target_kind, principal_id, is_primary) \
         VALUES ($1, $2, 'principal', $3, true)",
    )
    .bind(f.company)
    .bind(&slug)
    .bind(principal.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    slug
}

/// A product write into a room, as `/ui/compose` and `/ui/reply` make it.
async fn send(
    f: &Departments,
    room: Uuid,
    user: Uuid,
    body: &str,
    thread: Option<Uuid>,
    reply_to: Option<CanonicalMessageId>,
    mentions: Vec<MentionSpan>,
) -> AppResult<InboundIngestResult> {
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(f.pool())
        .await
        .unwrap();
    let mut ingress = CanonicalMessageIngress::new(
        f.company,
        AddressTarget::Desk(room),
        crate::application::ports::thread::qualified_email_identity(email).unwrap(),
        body,
        IngressOrigin::TrustedApplication,
    )
    .with_subject("Room subject")
    .with_mentions(mentions);
    if let Some(thread) = thread {
        ingress = ingress.with_target_thread(thread);
    }
    if let Some(reply_to) = reply_to {
        ingress = ingress.with_reply_to_message(reply_to);
    }
    crate::adapters::persistence::test_support::thread_use_cases(&f.persistence, DOMAIN)
        .ingest_canonical(ingress)
        .await
}

fn span(body: &str, text: &str, principal: PrincipalId) -> MentionSpan {
    let start = body.find(text).expect("span text in body");
    MentionSpan {
        start,
        end: start + text.len(),
        principal,
    }
}

fn stored(result: &InboundIngestResult) -> (Uuid, CanonicalMessageId) {
    assert!(result.accepted, "{:?}", result.rejection);
    let message = result.inbound_message.as_ref().expect("stored message");
    (message.thread_id, message.canonical_id)
}

/// `(room, origin, mention_source)` of every header of a message.
async fn headers(f: &Departments, message: CanonicalMessageId) -> Vec<(Uuid, String, String)> {
    sqlx::query_as(
        "SELECT channel_id, origin, mention_source FROM room_message_addressing \
          WHERE company_id = $1 AND message_id = $2 ORDER BY channel_id",
    )
    .bind(f.company)
    .bind(message.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap()
}

/// `(principal, reason)` of a message's addressees in one room, in position order.
async fn addressees(
    f: &Departments,
    room: Uuid,
    message: CanonicalMessageId,
) -> Vec<(Uuid, String)> {
    sqlx::query_as(
        "SELECT principal_id, reason FROM room_message_addressees \
          WHERE company_id = $1 AND channel_id = $2 AND message_id = $3 ORDER BY position",
    )
    .bind(f.company)
    .bind(room)
    .bind(message.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap()
}

async fn room_messages(f: &Departments, room: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM thread_messages WHERE channel_id = $1")
        .bind(room)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn company_slug(f: &Departments) -> String {
    sqlx::query_scalar("SELECT slug::text FROM companies WHERE id = $1")
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

/// An authenticated external email from `user` to the named room slugs, through the real email
/// adapter.
async fn mail(
    f: &Departments,
    user: Uuid,
    rooms: &[&str],
    key: &str,
    text: Option<&str>,
    html: Option<&str>,
) -> InboundIngestResult {
    let inbound = mail_message(f, user, rooms, key, text, html).await;
    crate::adapters::persistence::test_support::thread_use_cases(&f.persistence, DOMAIN)
        .ingest(inbound)
        .await
        .unwrap()
}

async fn mail_message(
    f: &Departments,
    user: Uuid,
    rooms: &[&str],
    key: &str,
    text: Option<&str>,
    html: Option<&str>,
) -> crate::use_cases::thread::InboundMessage {
    mail_message_with(f, user, rooms, key, "", text, html).await
}

/// An email reply: `in_reply_to` is the `Message-ID` key of the answered mail.
async fn mail_reply(
    f: &Departments,
    user: Uuid,
    rooms: &[&str],
    key: &str,
    in_reply_to: &str,
    text: &str,
) -> InboundIngestResult {
    let extra = format!(
        "In-Reply-To: <{in_reply_to}@sender.test>\nReferences: <{in_reply_to}@sender.test>\n"
    );
    let inbound = mail_message_with(f, user, rooms, key, &extra, Some(text), None).await;
    crate::adapters::persistence::test_support::thread_use_cases(&f.persistence, DOMAIN)
        .ingest(inbound)
        .await
        .unwrap()
}

#[allow(clippy::too_many_arguments)]
async fn mail_message_with(
    f: &Departments,
    user: Uuid,
    rooms: &[&str],
    key: &str,
    extra_headers: &str,
    text: Option<&str>,
    html: Option<&str>,
) -> crate::use_cases::thread::InboundMessage {
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(f.pool())
        .await
        .unwrap();
    let company = company_slug(f).await;
    let to = rooms
        .iter()
        .map(|slug| format!("{slug}@{company}.{DOMAIN}"))
        .collect::<Vec<_>>()
        .join(", ");
    let pass = VerifiedEmailAuth {
        spf: AuthVerdict::Pass,
        dkim: AuthVerdict::Pass,
        dmarc: AuthVerdict::Pass,
        spam_score: None,
    };
    EmailIngressAdapter::new(DOMAIN)
        .accept(
            RawInboundPayload {
                from: email,
                to,
                subject: Some("Mail subject".into()),
                text: text.map(str::to_string),
                html: html.map(str::to_string),
                headers: Some(format!("Message-ID: <{key}@sender.test>\n{extra_headers}")),
                ..Default::default()
            },
            EmailIngressTrust::Verified(pass),
        )
        .unwrap()
        .into_inbound(IngressOrigin::ExternalTransport, ReplyDelivery::Send)
}

async fn verify_emails(f: &Departments, users: &[Uuid]) {
    for user in users {
        sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
            .bind(user)
            .execute(f.pool())
            .await
            .unwrap();
    }
}

// ---- room_addressed_write_ ------------------------------------------------------------------
#[tokio::test]
async fn room_addressed_write_structured_mentions_store_header_and_ordered_addressees() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, carol) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "mentions",
        f.root_id().await,
        &[f.member_principal, f.owner_principal, carol],
    )
    .await;
    let (owner, carol_handle) = (handle(&f, f.owner_principal).await, handle(&f, carol).await);
    let body = format!("@{carol_handle} and @{owner}, again @{carol_handle}");
    let first = body.find(&format!("@{carol_handle}")).unwrap();
    let mentions = vec![
        span(&body, &format!("@{carol_handle}"), carol),
        span(&body, &format!("@{owner}"), f.owner_principal),
        MentionSpan {
            start: body.rfind(&format!("@{carol_handle}")).unwrap(),
            end: body.len(),
            principal: carol,
        },
    ];
    assert_eq!(mentions[0].start, first);
    let result = send(&f, lounge.id, f.member, &body, None, None, mentions)
        .await
        .unwrap();
    let (_, message) = stored(&result);
    assert_eq!(
        headers(&f, message).await,
        vec![(lounge.id, "human".into(), "structured".into())]
    );
    assert_eq!(
        addressees(&f, lounge.id, message).await,
        vec![
            (carol.as_uuid(), "mention".into()),
            (f.owner_principal.as_uuid(), "mention".into())
        ]
    );
}

#[tokio::test]
async fn room_addressed_write_structured_refusals_store_nothing() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, outsider) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "strict",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let plain = desk(&f, "strict-desk", f.root_id().await).await;
    let owner = handle(&f, f.owner_principal).await;
    let outsider_handle = handle(&f, outsider).await;
    let body = format!("ping @{owner} and @{outsider_handle}");
    let good = span(&body, &format!("@{owner}"), f.owner_principal);
    let cases = vec![
        vec![MentionSpan {
            end: good.end - 1,
            ..good
        }],
        vec![MentionSpan {
            principal: f.member_principal,
            ..good
        }],
        vec![span(&body, &format!("@{outsider_handle}"), outsider)],
        vec![MentionSpan {
            start: 0,
            end: body.len() + 1,
            ..good
        }],
    ];
    for mentions in cases {
        let refused = send(&f, lounge.id, f.member, &body, None, None, mentions.clone()).await;
        assert!(
            matches!(refused, Err(AppError::BadRequest(_))),
            "{mentions:?}: {refused:?}"
        );
    }
    assert_eq!(room_messages(&f, lounge.id).await, 0, "all or nothing");
    let on_desk = send(&f, plain.id, f.owner, &body, None, None, vec![good]).await;
    assert!(
        matches!(on_desk, Err(AppError::BadRequest(_))),
        "{on_desk:?}"
    );
    assert_eq!(room_messages(&f, plain.id).await, 0);
}

#[tokio::test]
async fn room_addressed_write_plain_message_and_internal_note() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(&f, "plain", f.root_id().await, &[f.member_principal]).await;
    let result = send(&f, lounge.id, f.member, "no audience", None, None, vec![])
        .await
        .unwrap();
    let (thread, message) = stored(&result);
    assert_eq!(
        headers(&f, message).await,
        vec![(lounge.id, "human".into(), "none".into())]
    );
    assert!(addressees(&f, lounge.id, message).await.is_empty());
    // A member's internal note on the room thread commits and carries no header (F1).
    let notes =
        crate::adapters::persistence::test_support::thread_use_cases(&f.persistence, DOMAIN);
    let actor = crate::application::ports::participant::PrincipalAccessPersistence::access_context_for_user(
        &f.persistence,
        f.company,
        f.member,
    )
    .await
    .unwrap()
    .unwrap();
    let note = notes
        .add_internal_note(
            crate::entities::internal_note::AddInternalNote {
                company_id: f.company,
                target: AddressTarget::Desk(lounge.id),
                thread_id: thread,
                text: "a private note @someone".into(),
                command_id: Uuid::new_v4(),
                supersedes_note_id: None,
                provenance: crate::entities::internal_note::InternalNoteProvenance::HumanUi,
            },
            actor,
        )
        .await;
    assert!(note.is_ok(), "{note:?}");
    let header_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM room_message_addressing WHERE channel_id = $1")
            .bind(lounge.id)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(header_rows, 1, "only the conversation entry has a header");
}

#[tokio::test]
async fn room_addressed_write_schema_guards() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, outsider) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(&f, "guards", f.root_id().await, &[f.member_principal]).await;
    let other = room(&f, "guards-two", f.root_id().await, &[f.member_principal]).await;
    let plain = desk(&f, "guards-desk", f.root_id().await).await;
    let result = send(&f, lounge.id, f.member, "hello", None, None, vec![])
        .await
        .unwrap();
    let (thread, message) = stored(&result);
    let key = (f.company, lounge.id, thread, message.as_uuid());
    let insert_addressee = |principal: Uuid, position: i16| {
        sqlx::query(
            "INSERT INTO room_message_addressees \
                 (company_id, channel_id, thread_id, message_id, principal_id, position, reason) \
             VALUES ($1, $2, $3, $4, $5, $6, 'mention')",
        )
        .bind(key.0)
        .bind(key.1)
        .bind(key.2)
        .bind(key.3)
        .bind(principal)
        .bind(position)
    };
    assert_eq!(
        refused_by(
            insert_addressee(outsider.as_uuid(), 0)
                .execute(f.pool())
                .await
        ),
        "room_message_addressees_member"
    );
    assert_eq!(
        refused_by(
            insert_addressee(f.member_principal.as_uuid(), 16)
                .execute(f.pool())
                .await
        ),
        "room_message_addressees_position"
    );
    assert_eq!(
        refused_by(
            sqlx::query(
                "UPDATE room_message_addressing SET mention_source = 'text' WHERE message_id = $1"
            )
            .bind(message.as_uuid())
            .execute(f.pool())
            .await
        ),
        "room_message_addressing_immutable"
    );
    assert_eq!(
        refused_by(
            sqlx::query(
                "UPDATE room_message_addressing SET origin = 'agent' WHERE message_id = $1"
            )
            .bind(message.as_uuid())
            .execute(f.pool())
            .await
        ),
        "room_message_addressing_immutable"
    );
    // A desk association cannot carry a header; an agent or system header cannot carry text
    // mentions.
    let desk_post = send(&f, plain.id, f.owner, "desk", None, None, vec![])
        .await
        .unwrap();
    let (desk_thread, desk_message) = stored(&desk_post);
    let header = |channel: Uuid, thread: Uuid, message: Uuid, origin: &str, source: &str| {
        sqlx::query(
            "INSERT INTO room_message_addressing \
                 (company_id, channel_id, thread_id, message_id, origin, mention_source) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(f.company)
        .bind(channel)
        .bind(thread)
        .bind(message)
        .bind(origin.to_string())
        .bind(source.to_string())
    };
    assert_eq!(
        refused_by(
            header(
                plain.id,
                desk_thread,
                desk_message.as_uuid(),
                "human",
                "none"
            )
            .execute(f.pool())
            .await
        ),
        "room_message_addressing_room"
    );
    for (origin, source) in [("agent", "text"), ("system", "structured")] {
        assert_eq!(
            refused_by(
                header(lounge.id, thread, message.as_uuid(), origin, source)
                    .execute(f.pool())
                    .await
            ),
            "room_message_addressing_source"
        );
    }
    // Keys name a real association of the same tenant: a header for a message the room thread
    // does not hold, or under another company, is refused; an addressee needs its header, and a
    // principal of another company is never a member.
    assert_eq!(
        refused_by(
            header(lounge.id, thread, desk_message.as_uuid(), "human", "none")
                .execute(f.pool())
                .await
        ),
        "room_message_addressing_association_fk"
    );
    let foreign = Departments::new().await.unwrap();
    assert_eq!(
        refused_by(
            sqlx::query(
                "INSERT INTO room_message_addressing \
                     (company_id, channel_id, thread_id, message_id, origin, mention_source) \
                 VALUES ($1, $2, $3, $4, 'human', 'none')",
            )
            .bind(foreign.company)
            .bind(lounge.id)
            .bind(thread)
            .bind(message.as_uuid())
            .execute(f.pool())
            .await
        ),
        "room_message_addressing_room"
    );
    assert_eq!(
        refused_by(
            insert_addressee(foreign.member_principal.as_uuid(), 0)
                .execute(f.pool())
                .await
        ),
        "room_message_addressees_member"
    );
    assert_eq!(
        refused_by(
            sqlx::query(
                "INSERT INTO room_message_addressees \
                     (company_id, channel_id, thread_id, message_id, principal_id, position, reason) \
                 VALUES ($1, $2, $3, $4, $5, 0, 'mention')",
            )
            .bind(f.company)
            .bind(lounge.id)
            .bind(thread)
            .bind(desk_message.as_uuid())
            .bind(f.member_principal.as_uuid())
            .execute(f.pool())
            .await
        ),
        "room_message_addressees_header_fk"
    );
    // A conversation entry in a room without its header is refused at commit.
    let mut tx = f.pool().begin().await.unwrap();
    let raw_thread = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads (id, company_id, channel_id, subject) VALUES ($1, $2, $3, 'raw')",
    )
    .bind(raw_thread)
    .bind(f.company)
    .bind(other.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) \
         VALUES ($1, $2, $3, $4, $5, 'conversation')",
    )
    .bind(Uuid::new_v4())
    .bind(f.company)
    .bind(other.id)
    .bind(raw_thread)
    .bind(message.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        refused_by(tx.commit().await),
        "room_message_addressing_required"
    );
}

/// A rename of a mentioned member between routing and commit refuses the commit (the stored
/// principal would no longer be the one the handle names); routed again it resolves afresh.
#[tokio::test]
async fn room_addressed_write_rename_between_routing_and_commit_supersedes() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let lounge = room(
        &f,
        "rename-race",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let owner = handle(&f, f.owner_principal).await;
    let body = format!("over to @{owner}");
    let mentions = vec![span(&body, &format!("@{owner}"), f.owner_principal)];
    let mut blocker = f.pool().begin().await.unwrap();
    crate::adapters::persistence::channel_gate::acquire_channel_gate_on(
        &mut blocker,
        crate::adapters::persistence::channel_gate::ChannelGateKey::new(f.company, lounge.id),
        crate::adapters::persistence::channel_gate::ChannelGateAccess::ChangeSettings,
    )
    .await
    .unwrap();
    let inbound = tokio::spawn({
        let (f, body, mentions) = (f.clone(), body.clone(), mentions.clone());
        async move { send(&f, lounge.id, f.member, &body, None, None, mentions).await }
    });
    wait_until_backends_are_blocked(f.pool(), 1).await;
    sqlx::query("UPDATE addresses SET slug = $2 WHERE company_id = $1 AND principal_id = $3")
        .bind(f.company)
        .bind(format!("{owner}-renamed"))
        .bind(f.owner_principal.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    blocker.commit().await.unwrap();
    let refused = inbound.await.unwrap();
    assert!(
        matches!(refused, Err(AppError::Superseded(_))),
        "{refused:?}"
    );
    assert_eq!(room_messages(&f, lounge.id).await, 0);
    // Routed again, the old handle no longer names the owner: the span is refused.
    let again = send(&f, lounge.id, f.member, &body, None, None, mentions).await;
    assert!(matches!(again, Err(AppError::BadRequest(_))), "{again:?}");
}

/// A mentioned member retired between routing and commit (no gate) supersedes the commit.
#[tokio::test]
async fn room_addressed_write_mentioned_member_retired_before_commit_supersedes() {
    use crate::use_cases::company_invite::CompanyInvitePersistence;
    let Some(database) = own_database().await else {
        return;
    };
    let f = Arc::new(Departments::on(database.pool.clone()).await);
    let (leaver, leaver_principal) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "retire-race",
        f.root_id().await,
        &[f.member_principal, leaver_principal],
    )
    .await;
    let leaver_handle = handle(&f, leaver_principal).await;
    let body = format!("over to @{leaver_handle}");
    let mentions = vec![span(&body, &format!("@{leaver_handle}"), leaver_principal)];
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
        async move { send(&f, lounge.id, f.member, &body, None, None, mentions).await }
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

// ---- room_mention_parse_email_ ---------------------------------------------------------------

#[tokio::test]
async fn room_mention_parse_email_multipart_reads_the_html_rendering() {
    let Some(f) = Departments::new().await else {
        return;
    };
    verify_emails(&f, &[f.member]).await;
    let lounge = room(
        &f,
        "mailroom",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let owner = handle(&f, f.owner_principal).await;
    let html = format!(
        "<p>Hi @{owner}</p><pre>@{owner} in pre</pre><p><code>@{owner}</code></p>\
         <blockquote>@{owner} quoted</blockquote>"
    );
    // The plain part shows no code or quote markers; only the HTML part can.
    let text = format!("Hi\n@{owner} in pre\n@{owner}\n@{owner} quoted");
    let only_paragraph = mail(
        &f,
        f.member,
        &["mailroom"],
        "multi-1",
        Some(&text),
        Some(&html),
    )
    .await;
    let (_, message) = stored(&only_paragraph);
    assert_eq!(
        headers(&f, message).await,
        vec![(lounge.id, "human".into(), "text".into())]
    );
    assert_eq!(
        addressees(&f, lounge.id, message).await,
        vec![(f.owner_principal.as_uuid(), "mention".into())]
    );
    let all_code = format!("<pre>@{owner}</pre><blockquote><p>@{owner}</p></blockquote>");
    let none = mail(
        &f,
        f.member,
        &["mailroom"],
        "multi-2",
        Some(&format!("@{owner}")),
        Some(&all_code),
    )
    .await;
    let (_, message) = stored(&none);
    assert!(addressees(&f, lounge.id, message).await.is_empty());
    // Text-only mail: `>` lines and a signature are not authored.
    let text_only = mail(
        &f,
        f.member,
        &["mailroom"],
        "text-1",
        Some(&format!("> @{owner} said\n-- \n@{owner}")),
        None,
    )
    .await;
    let (_, message) = stored(&text_only);
    assert!(addressees(&f, lounge.id, message).await.is_empty());
    // Forwarded mail is unseparable: accepted, no automatic mentions, outcome recorded.
    let forwarded = mail(
        &f,
        f.member,
        &["mailroom"],
        "fwd-1",
        Some(&format!(
            "---------- Forwarded message ---------\nFrom: x@y.test\n@{owner}"
        )),
        None,
    )
    .await;
    let (_, message) = stored(&forwarded);
    assert_eq!(
        headers(&f, message).await,
        vec![(lounge.id, "human".into(), "text_unseparable".into())]
    );
}

// ---- room_transport_ (09R-P05-D2 D2.2) --------------------------------------------------------

fn room_not_alone(result: &InboundIngestResult) -> &crate::use_cases::thread::BounceInfo {
    assert!(!result.accepted);
    match &result.rejection {
        Some(crate::use_cases::thread::IngestRejection::RoomNotAlone(bounce)) => bounce,
        other => panic!("expected RoomNotAlone, got {other:?}"),
    }
}

/// A room takes mail addressed to it alone: two rooms, or a room and a desk, are refused whole
/// with a bounce naming why, and nothing is stored; a redelivery of a room's own mail still adds
/// nothing. Replaces p02's `room_addressed_write_two_rooms_and_redelivery`, whose two-room filing
/// D2.2 withdraws.
#[tokio::test]
async fn room_transport_a_room_with_another_destination_is_refused_whole_with_a_bounce() {
    let Some(f) = Departments::new().await else {
        return;
    };
    verify_emails(&f, &[f.member, f.owner]).await;
    let (_, carol) = teammate(f.pool(), f.company, "member").await;
    let first = room(
        &f,
        "first-room",
        f.root_id().await,
        &[f.member_principal, carol],
    )
    .await;
    let second = room(&f, "second-room", f.root_id().await, &[f.member_principal]).await;
    let help = super::desk(&f, "helpdesk", f.root_id().await).await;
    let carol_handle = handle(&f, carol).await;
    let body = format!("@{carol_handle} please look");
    for (sender, to, key) in [
        (f.member, ["first-room", "second-room"], "two-rooms"),
        (f.owner, ["first-room", "helpdesk"], "room-and-desk"),
        (f.owner, ["helpdesk", "second-room"], "desk-then-room"),
    ] {
        let result = mail(&f, sender, &to, key, Some(&body), None).await;
        let bounce = room_not_alone(&result);
        assert_eq!(
            bounce.cause,
            Some(crate::use_cases::thread::BounceCause::RoomNotAlone),
            "{key}"
        );
        assert_eq!(
            crate::use_cases::thread::bounce_cause(bounce),
            "a room takes mail addressed to it alone"
        );
        assert!(bounce.available_channels.is_empty(), "{key}");
        assert_eq!(
            result.bounce_info().map(|bounce| bounce.cause),
            Some(Some(crate::use_cases::thread::BounceCause::RoomNotAlone)),
            "every transport that bounces sends this one"
        );
    }
    assert_eq!(room_messages(&f, first.id).await, 0);
    assert_eq!(room_messages(&f, second.id).await, 0);
    assert_eq!(room_messages(&f, help.id).await, 0);

    let alone = mail(&f, f.member, &["first-room"], "alone", Some(&body), None).await;
    let (_, message) = stored(&alone);
    let again = mail(&f, f.member, &["first-room"], "alone", Some(&body), None).await;
    assert!(again.accepted);
    assert_eq!(
        headers(&f, message).await.len(),
        1,
        "redelivery adds nothing"
    );
}

/// The refusal is decided over the destinations the sender may write to: someone the room does
/// not admit who mails it beside a desk reaches the desk as before and learns nothing about the
/// room; mailing only the room is refused silently, with no bounce (D2.2).
#[tokio::test]
async fn room_transport_a_non_member_is_refused_silently_and_learns_nothing_about_the_room() {
    let Some(f) = Departments::new().await else {
        return;
    };
    verify_emails(&f, &[f.member, f.owner]).await;
    let lounge = room(&f, "members-only", f.root_id().await, &[f.owner_principal]).await;
    let help = super::desk(&f, "frontdesk", f.root_id().await).await;
    sqlx::query("UPDATE channels SET access_mode = 'public' WHERE id = $1")
        .bind(help.id)
        .execute(f.pool())
        .await
        .unwrap();
    let both = mail(
        &f,
        f.member,
        &["members-only", "frontdesk"],
        "outsider-both",
        Some("hello"),
        None,
    )
    .await;
    assert!(both.accepted, "{:?}", both.rejection);
    assert_eq!(room_messages(&f, lounge.id).await, 0);
    assert_eq!(room_messages(&f, help.id).await, 1);
    let only = mail(
        &f,
        f.member,
        &["members-only"],
        "outsider-only",
        Some("hello"),
        None,
    )
    .await;
    assert!(!only.accepted);
    assert_eq!(
        only.rejection,
        Some(crate::use_cases::thread::IngestRejection::Unauthorized)
    );
    assert!(only.bounce_info().is_none(), "an outsider is not bounced");
    assert_eq!(room_messages(&f, lounge.id).await, 0);
}

/// A room's roster is its standing (C003 item 6): a member who is not yet a party to a thread
/// replies to it by email and the reply joins it; once removed, the same reply is refused with
/// no bounce.
#[tokio::test]
async fn room_transport_members_reply_by_email_into_any_thread_and_removed_members_cannot() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (carol_user, carol) = teammate(f.pool(), f.company, "member").await;
    verify_emails(&f, &[f.member, carol_user]).await;
    let lounge = room(
        &f,
        "standing",
        f.root_id().await,
        &[f.member_principal, carol],
    )
    .await;
    let opened = mail(&f, f.member, &["standing"], "opening", Some("first"), None).await;
    let (thread, _) = stored(&opened);
    let joined = mail_reply(
        &f,
        carol_user,
        &["standing"],
        "carol-1",
        "opening",
        "me too",
    )
    .await;
    assert!(joined.accepted, "{:?}", joined.rejection);
    assert_eq!(stored(&joined).0, thread, "the reply joins the thread");
    channels(&f)
        .change_room_roster(
            f.owner,
            f.company,
            lounge.id,
            RoomRosterChange::Remove(carol),
        )
        .await
        .unwrap();
    let refused = mail_reply(&f, carol_user, &["standing"], "carol-2", "opening", "again").await;
    assert!(!refused.accepted);
    assert_eq!(
        refused.rejection,
        Some(crate::use_cases::thread::IngestRejection::Unauthorized)
    );
    assert!(refused.bounce_info().is_none());
    assert_eq!(room_messages(&f, lounge.id).await, 2);
}

/// More than 16 distinct resolved text mentions refuse the email; nothing is stored.
#[tokio::test]
async fn room_addressed_write_text_overflow_refuses_the_email() {
    let Some(f) = Departments::new().await else {
        return;
    };
    verify_emails(&f, &[f.member]).await;
    let mut members = vec![f.member_principal];
    let mut body = String::new();
    for _ in 0..=crate::entities::room_addressing::MAX_ROOM_ADDRESSEES {
        let (_, person) = teammate(f.pool(), f.company, "member").await;
        body.push_str(&format!("@{} ", handle(&f, person).await));
        members.push(person);
    }
    let lounge = room(&f, "crowded", f.root_id().await, &members).await;
    let refused = mail(&f, f.member, &["crowded"], "crowded-1", Some(&body), None).await;
    assert!(!refused.accepted);
    // Refused rather than truncated, and the sender is told why (09R-P05-D2 D2.2).
    let Some(crate::use_cases::thread::IngestRejection::TooManyAddressees(bounce)) =
        &refused.rejection
    else {
        panic!("expected TooManyAddressees, got {:?}", refused.rejection);
    };
    assert_eq!(
        bounce.cause,
        Some(crate::use_cases::thread::BounceCause::TooManyAddressees)
    );
    assert_eq!(
        crate::use_cases::thread::bounce_cause(bounce),
        "a room message can address at most 16 members"
    );
    assert!(bounce.available_channels.is_empty());
    assert_eq!(room_messages(&f, lounge.id).await, 0);
}

// ---- room_reply_addressing_ -----------------------------------------------------------------

/// Outlook quotes without a `<blockquote>`: OWA after an `<hr>`, desktop under a bordered `<div>`,
/// each with a bold `From:`/`Sent:` block. A member mentioned only in the quoted original is not
/// addressed; the authored mention is. `<kbd>`/`<samp>`/`<tt>` are code.
#[tokio::test]
async fn room_mention_parse_email_outlook_replies_cut_the_quoted_original() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, carol) = teammate(f.pool(), f.company, "member").await;
    verify_emails(&f, &[f.member]).await;
    let lounge = room(
        &f,
        "outlook",
        f.root_id().await,
        &[f.member_principal, f.owner_principal, carol],
    )
    .await;
    let owner = handle(&f, f.owner_principal).await;
    let carol_handle = handle(&f, carol).await;
    let owa = format!(
        "<html><body><div>Thanks @{owner}</div><div id=\"appendonsend\"></div><hr \
         style=\"display:inline-block;width:98%\"><div id=\"divRplyFwdMsg\" dir=\"ltr\"><font \
         face=\"Calibri, sans-serif\"><b>From:</b> Bob &lt;bob@partner.test&gt;<br><b>Sent:</b> \
         Monday, 1 June 2026 09:00<br><b>To:</b> Team &lt;team@partner.test&gt;<br><b>Subject:</b> \
         Plan</font><div>&nbsp;</div></div><div><div>Please ask @{carol_handle} about it.</div>\
         </div></body></html>"
    );
    let desktop = format!(
        "<html><body><div class=WordSection1><p class=MsoNormal>Thanks @{owner}<o:p></o:p></p>\
         <div style=\"border:none;border-top:solid #E1E1E1 1.0pt;padding:3.0pt 0in 0in 0in\">\
         <p class=MsoNormal><b><span lang=EN-US>From:</span></b><span lang=EN-US> Bob \
         &lt;bob@partner.test&gt; <br><b>Sent:</b> Monday, June 1, 2026 9:00 AM<br><b>To:</b> \
         Team<br><b>Subject:</b> Plan<o:p></o:p></span></p></div><p class=MsoNormal>Please ask \
         @{carol_handle} about it.<o:p></o:p></p></div></body></html>"
    );
    let code = format!(
        "<p>Thanks @{owner}</p><p><kbd>@{carol_handle}</kbd> <samp>@{carol_handle}</samp> \
         <tt>@{carol_handle}</tt></p>"
    );
    for (key, html) in [("owa-1", owa), ("desktop-1", desktop), ("kbd-1", code)] {
        let text = format!("Thanks @{owner}\n\n@{carol_handle}");
        let result = mail(&f, f.member, &["outlook"], key, Some(&text), Some(&html)).await;
        let (_, message) = stored(&result);
        assert_eq!(
            addressees(&f, lounge.id, message).await,
            vec![(f.owner_principal.as_uuid(), "mention".into())],
            "{key}"
        );
    }
}

/// Spans index the text the product submitted; storing strips variation selectors and joiners
/// (❤️, ⚠️, ZWJ sequences) and the spans follow the stored body.
#[tokio::test]
async fn room_addressed_write_structured_spans_survive_emoji_before_the_mention() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(
        &f,
        "emoji",
        f.root_id().await,
        &[f.member_principal, f.owner_principal],
    )
    .await;
    let owner = handle(&f, f.owner_principal).await;
    let body = format!("Thanks \u{2764}\u{FE0F} \u{1F468}\u{200D}\u{1F469} @{owner}");
    let sent = send(
        &f,
        lounge.id,
        f.member,
        &body,
        None,
        None,
        vec![span(&body, &format!("@{owner}"), f.owner_principal)],
    )
    .await
    .unwrap();
    let (_, message) = stored(&sent);
    assert_eq!(
        addressees(&f, lounge.id, message).await,
        vec![(f.owner_principal.as_uuid(), "mention".into())]
    );
}

#[path = "room_addressing_reply_tests.rs"]
mod replies;

#[path = "room_notification_tests.rs"]
mod notifications;
