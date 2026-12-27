//! Room email follows the turn (gate 09R-P05-D2 r4 D2.3/D2.4) on the production engine and
//! delivery worker: an emailed request's reply is one email to the requester alone, a product
//! post is never emailed, and a requester who may no longer receive it is refused at delivery.
use super::*;
use crate::adapters::persistence::workflow::message::receipts::{
    WorkflowDeliveryAdmission, workflow_delivery_admission_on,
};
use crate::application::ports::channel::RoomRosterChange;
use crate::entities::transport::DeliveryCancellationReason;
use crate::entities::value_objects::EmailAddress;

use super::super::room_turn_e2e::{
    agent_principal, ask_back_workflow, handle_of, open_room, open_room_in, owner_principal,
    person_intents, published,
};

/// A verified company member with a person principal, as `(user, email, principal)`.
async fn requester(d: &Deployment) -> (Uuid, String, Uuid) {
    let (user, email) = verified_member(&d.fixture).await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(user)
        .execute(d.p().pool())
        .await
        .unwrap();
    let principal = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(user)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    (user, email, principal)
}

/// `from` emails the room at `slug`, addressing `handle`.
async fn email_room(
    d: &Deployment,
    slug: &str,
    from: &str,
    key: &str,
    handle: &str,
) -> crate::use_cases::thread::InboundIngestResult {
    d.email(RawInboundPayload {
        headers: Some(format!("Message-ID: <{key}@example.test>\n")),
        to: d.address(slug),
        from: from.into(),
        subject: Some("Room by email".into()),
        text: Some(format!("@{handle} please answer")),
        ..Default::default()
    })
    .await
}

async fn room_deliveries(d: &Deployment) -> Vec<(Uuid, String, Option<String>)> {
    sqlx::query_as(
        "SELECT id, status, cancellation_reason FROM message_deliveries \
         WHERE company_id = $1 AND purpose = 'workflow_reply' ORDER BY created_at",
    )
    .bind(d.fixture.target.company.as_uuid())
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

async fn remove(d: &Deployment, room: Uuid, principal: Uuid) {
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        d.fixture.target.company.as_uuid(),
        room,
        RoomRosterChange::Remove(crate::entities::transport::PrincipalId::new(principal)),
    )
    .await
    .unwrap();
}

/// An emailed request, its reply planned and awaiting delivery: `(room, thread, delivery)`.
async fn planned_reply(d: &Deployment, slug: &str, requester: (&str, Uuid)) -> (Uuid, Uuid, Uuid) {
    let (owner, assistant) = (
        owner_principal(d).await,
        agent_principal(d, "assistant").await,
    );
    let room = open_room(d, slug, &[owner, assistant, requester.1]).await;
    let handle = handle_of(d, assistant).await;
    let asked = email_room(d, slug, requester.0, &format!("{slug}-1"), &handle).await;
    let thread = asked.inbound_message.as_ref().unwrap().thread_id;
    Box::pin(d.run_until("the reply is planned", async || {
        published(d, thread).await.len() == 1 && thread_delivery(d, thread).await.is_some()
    }))
    .await;
    (room, thread, thread_delivery(d, thread).await.unwrap())
}

/// The one reply delivery of a message in `thread`.
async fn thread_delivery(d: &Deployment, thread: Uuid) -> Option<Uuid> {
    sqlx::query_scalar(
        "SELECT delivery.id FROM message_deliveries AS delivery JOIN thread_messages AS association \
           ON association.company_id = delivery.company_id AND association.message_id = delivery.message_id \
         WHERE delivery.company_id = $1 AND association.thread_id = $2 AND delivery.purpose = 'workflow_reply'",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_optional(d.p().pool())
    .await
    .unwrap()
}

async fn admission(d: &Deployment, delivery: Uuid) -> WorkflowDeliveryAdmission {
    let mut tx = d.p().pool().begin().await.unwrap();
    let admission = workflow_delivery_admission_on(&mut tx, d.p().app_domain(), delivery)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    admission
}

/// The admission `delivery` would get after `setup` (run in replica mode, `$1` the company), all
/// rolled back.
async fn admission_after(
    d: &Deployment,
    delivery: Uuid,
    setup: &[String],
) -> WorkflowDeliveryAdmission {
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    for statement in setup {
        sqlx::query(statement)
            .bind(d.fixture.target.company.as_uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::query("SET LOCAL session_replication_role = origin")
        .execute(&mut *tx)
        .await
        .unwrap();
    let admission = workflow_delivery_admission_on(&mut tx, d.p().app_domain(), delivery)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    admission
}

const REVOKED: WorkflowDeliveryAdmission =
    WorkflowDeliveryAdmission::Refuse(DeliveryCancellationReason::RecipientRevoked);

/// Competing case (c): `rounds` times, re-add `principal`, then run a real removal and an
/// admission of `delivery` together; neither fails (no `40P01`) and the admission answers only
/// proceed or revoked.
async fn race_removals(d: &Deployment, room: Uuid, principal: Uuid, delivery: Uuid, rounds: usize) {
    let (actor, company) = (d.fixture.target.actor, d.fixture.target.company.as_uuid());
    let member = crate::entities::transport::PrincipalId::new(principal);
    for _ in 0..rounds {
        ChannelPersistence::change_room_roster(
            d.p(),
            actor,
            company,
            room,
            RoomRosterChange::Add(member),
        )
        .await
        .unwrap();
        let persistence = d.p().clone();
        let removal = tokio::spawn(async move {
            ChannelPersistence::change_room_roster(
                &persistence,
                actor,
                company,
                room,
                RoomRosterChange::Remove(member),
            )
            .await
        });
        let admitted = admission(d, delivery).await;
        removal
            .await
            .unwrap()
            .expect("no deadlock or other failure");
        assert!(
            matches!(admitted, WorkflowDeliveryAdmission::Proceed) || admitted == REVOKED,
            "{admitted:?}"
        );
    }
}

/// A unit under the root, for a room that can be archived.
async fn team_unit(d: &Deployment, slug: &str) -> Uuid {
    let company = d.fixture.target.company.as_uuid();
    let root = d.p().test_root_unit(company).await;
    sqlx::query_scalar(
        "INSERT INTO departments (id, company_id, parent_id, name, slug, kind, created_by) \
         VALUES (gen_random_uuid(), $1, $2, $3, $3, 'standing', \
         '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}') RETURNING id",
    )
    .bind(company)
    .bind(root)
    .bind(slug)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// The waiting question of `thread`, as `(question message, delivery, recipient)`.
async fn thread_question(d: &Deployment, thread: Uuid) -> Option<(Uuid, Uuid, String)> {
    sqlx::query_as(
        "SELECT question.message_id, delivery.id, delivery.external_destination \
           FROM workflow_channel_questions AS question \
           JOIN workflow_waits AS wait ON wait.company_id = question.company_id AND wait.id = question.wait_id \
           JOIN message_deliveries AS delivery ON delivery.company_id = question.company_id \
            AND delivery.message_id = question.message_id \
           JOIN thread_messages AS filed ON filed.company_id = question.company_id \
            AND filed.message_id = question.message_id \
         WHERE question.company_id = $1 AND filed.thread_id = $2 AND wait.state = 'waiting'",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_optional(d.p().pool())
    .await
    .unwrap()
}

/// `email` emails `room` at `slug` and the assistant (running [`ask_back_workflow`]) asks back:
/// `(thread, question, delivery)` once the question is planned as an email.
async fn planned_question(d: &Deployment, slug: &str, email: &str) -> (Uuid, Uuid, Uuid) {
    let handle = handle_of(d, agent_principal(d, "assistant").await).await;
    let asked = email_room(d, slug, email, &format!("{slug}-ask"), &handle).await;
    let thread = asked.inbound_message.as_ref().unwrap().thread_id;
    Box::pin(
        d.run_until("the question is planned as an email", async || {
            thread_question(d, thread).await.is_some()
        }),
    )
    .await;
    let (question, delivery, recipient) = thread_question(d, thread).await.unwrap();
    assert_eq!(recipient, email, "the question goes to the requester alone");
    (thread, question, delivery)
}

#[tokio::test]
async fn room_transport_an_emailed_request_is_answered_by_one_email_to_the_requester_alone() {
    // The reply carries an address and a member's handle: neither becomes a recipient (S1).
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "Here you go; write to someone@else.test or ask @nobody"}).to_string(),
    )]))
    .await;
    let (_, email, principal) = requester(&d).await;
    // A second verified person on the roster and earlier email parties would show any fanout.
    let (_, _, bystander) = requester(&d).await;
    let (owner, assistant) = (
        owner_principal(&d).await,
        agent_principal(&d, "assistant").await,
    );
    let room = open_room(&d, "mailroom", &[owner, assistant, principal, bystander]).await;
    let handle = handle_of(&d, assistant).await;
    let asked = email_room(&d, "mailroom", &email, "req-1", &handle).await;
    let thread = asked.inbound_message.as_ref().unwrap().thread_id;
    let delivery = Delivery::start(&d, ProviderCase::Accept);
    Box::pin(d.run_until("the reply is emailed", async || {
        published(&d, thread).await.len() == 1 && delivered(&d, 1).await
    }))
    .await;
    let provider = delivery.stop().await;
    let sent = provider.messages();
    assert_eq!(sent.len(), 1, "exactly one email");
    let mail = &sent[0].email;
    assert_eq!(
        mail.recipients_to
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec![email.clone()],
        "the requester alone"
    );
    assert!(mail.recipients_cc.is_empty());
    assert_eq!(
        mail.from.to_string(),
        d.address("mailroom"),
        "from the room"
    );
    let name = mail.from_name.clone().unwrap();
    assert!(name.ends_with(" (Room mailroom)"), "{name}");
    assert_eq!(
        mail.in_reply_to.as_ref().map(ToString::to_string),
        Some("<req-1@example.test>".to_string())
    );
    let reply = &published(&d, thread).await[0];
    assert_eq!(reply.author_principal_id, assistant);
    assert_eq!(reply.entry_kind, "conversation");
    let (audience, mapped): (String, i64) = sqlx::query_as(
        "SELECT message.audience, (SELECT count(*) FROM external_messages AS mapping \
           JOIN channel_bindings AS binding ON binding.id = mapping.binding_id \
          WHERE mapping.message_id = message.id AND binding.channel_id = $2) \
         FROM messages AS message WHERE message.id = $1",
    )
    .bind(reply.message_id)
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        (audience.as_str(), mapped),
        ("external_conversation", 1),
        "the room entry carries the email correlation under the room's binding"
    );
    let to: Vec<String> = sqlx::query_scalar(
        "SELECT identity.subject FROM message_participants AS participant \
           JOIN participant_identities AS identity ON identity.id = participant.participant_identity_id \
          WHERE participant.message_id = $1 AND participant.kind IN ('to', 'cc')",
    )
    .bind(reply.message_id)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(to, vec![email]);
}

#[tokio::test]
async fn room_transport_a_product_post_is_never_emailed_even_when_it_asks() {
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "In the room only"}).to_string(),
    )]))
    .await;
    let (_, email, principal) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "postroom", &[assistant, principal]).await;
    let handle = handle_of(&d, assistant).await;
    let body = format!("@{handle} please answer");
    // The crafted equivalent of `deliver=on` on a room form (F4): the server keeps it in-app.
    let ingress = crate::use_cases::thread::CanonicalMessageIngress::new(
        d.fixture.target.company.as_uuid(),
        AddressTarget::Desk(room),
        crate::application::ports::thread::qualified_email_identity(email).unwrap(),
        body.clone(),
        crate::use_cases::thread::IngressOrigin::TrustedApplication,
    )
    .with_subject("Posted")
    .with_reply_delivery(crate::use_cases::thread::ReplyDelivery::Send)
    .with_mentions(vec![crate::entities::room_addressing::MentionSpan {
        start: 0,
        end: handle.len() + 1,
        principal: crate::entities::transport::PrincipalId::new(assistant),
    }]);
    let posted = d.threads.ingest_canonical(ingress).await.unwrap();
    assert!(posted.accepted, "{:?}", posted.rejection);
    let thread = posted.inbound_message.unwrap().thread_id;
    Box::pin(d.run_until("the reply is published", async || {
        published(&d, thread).await.len() == 1
    }))
    .await;
    assert!(
        room_deliveries(&d).await.is_empty(),
        "a product post is answered in the room"
    );
    let policy: String = sqlx::query_scalar(
        "SELECT run.delivery_policy FROM room_turns AS turn JOIN workflow_runs AS run \
           ON run.company_id = turn.company_id AND run.id = turn.run_id WHERE turn.thread_id = $1",
    )
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(policy, "in_app_only");
}

/// C004 item 4: a requester removed, or no longer verified, between planning and sending is
/// refused at delivery with `recipient_revoked` and no provider call; the room entry stays.
#[tokio::test]
async fn room_transport_a_requester_who_lost_the_room_is_refused_at_delivery() {
    let d = Box::pin(Deployment::new(vec![
        LlmTurn::text(json!({"body": "First"}).to_string()),
        LlmTurn::text(json!({"body": "Second"}).to_string()),
    ]))
    .await;
    let (_, email, principal) = requester(&d).await;
    let (room, thread, delivery) =
        Box::pin(planned_reply(&d, "revoked", (&email, principal))).await;
    assert_eq!(
        admission(&d, delivery).await,
        WorkflowDeliveryAdmission::Proceed
    );
    remove(&d, room, principal).await;
    assert_eq!(
        admission(&d, delivery).await,
        WorkflowDeliveryAdmission::Refuse(DeliveryCancellationReason::RecipientRevoked)
    );
    let worker = Delivery::start(&d, ProviderCase::Accept);
    Box::pin(d.run_until("the delivery is cancelled", async || {
        room_deliveries(&d).await[0].2.as_deref() == Some("recipient_revoked")
    }))
    .await;
    assert!(
        worker.stop().await.messages().is_empty(),
        "no provider call"
    );
    assert_eq!(published(&d, thread).await.len(), 1, "the room entry stays");

    // The same for a requester whose account email is no longer verified.
    let (user, other, member) = requester(&d).await;
    let (_, _, second) = Box::pin(planned_reply(&d, "unverified", (&other, member))).await;
    // Each later change alone refuses it, rolled back; unchanged, it would proceed.
    assert_eq!(
        admission_after(&d, second, &[]).await,
        WorkflowDeliveryAdmission::Proceed
    );
    for (change, setup) in [
        (
            "a level above the requester's",
            format!(
                "UPDATE messages SET access_level = 9 WHERE company_id = $1 \
                 AND id = (SELECT message_id FROM message_deliveries WHERE id = '{second}')"
            ),
        ),
        (
            "an identity no longer verified",
            format!(
                "UPDATE participant_identities SET status = 'observed' WHERE company_id = $1 \
                 AND principal_id = '{member}' AND transport = 'email'"
            ),
        ),
        (
            "an identity no longer the account's address",
            format!("UPDATE users SET email = 'moved-{member}@example.test' WHERE id = '{user}'"),
        ),
        (
            "a member no longer on the team",
            format!(
                "DELETE FROM department_members WHERE company_id = $1 \
                 AND principal_id = '{member}'"
            ),
        ),
    ] {
        assert_eq!(
            admission_after(&d, second, &[setup]).await,
            REVOKED,
            "{change}"
        );
    }
    sqlx::query("UPDATE users SET email_verified_at = NULL WHERE id = $1")
        .bind(user)
        .execute(d.p().pool())
        .await
        .unwrap();
    assert_eq!(
        admission(&d, second).await,
        REVOKED,
        "an account no longer verified"
    );
}

/// D2.4 locks: an admission in progress holds the company row through the run actor's authority
/// check (`authorize_company`), which a roster removal locks first (`prelock_room_owner_on`), so
/// the removal waits for it (b) — earlier than the room row r4 named, and in the same order on
/// both sides; racing removals against admissions never deadlock and answer only proceed or
/// revoked (c).
#[tokio::test]
async fn room_transport_competing_removal_and_admission_serialize_and_never_deadlock() {
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "Racing"}).to_string(),
    )]))
    .await;
    let (_, email, principal) = requester(&d).await;
    let (room, _, delivery) = Box::pin(planned_reply(&d, "racing", (&email, principal))).await;

    // (b) An admission in progress holds the removal until it commits.
    let mut held = d.p().pool().begin().await.unwrap();
    assert_eq!(
        workflow_delivery_admission_on(&mut held, d.p().app_domain(), delivery)
            .await
            .unwrap(),
        WorkflowDeliveryAdmission::Proceed
    );
    let persistence = d.p().clone();
    let (actor, company) = (d.fixture.target.actor, d.fixture.target.company.as_uuid());
    let removal = tokio::spawn(async move {
        ChannelPersistence::change_room_roster(
            &persistence,
            actor,
            company,
            room,
            RoomRosterChange::Remove(crate::entities::transport::PrincipalId::new(principal)),
        )
        .await
    });
    let waiting = async || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
               AND wait_event_type = 'Lock' AND query ILIKE '%FROM companies%FOR NO KEY UPDATE%'",
        )
        .fetch_one(d.p().pool())
        .await
        .unwrap()
            > 0
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while !waiting().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the removal waits on the company row the admission holds");
    assert!(!removal.is_finished());
    held.commit().await.unwrap();
    removal.await.unwrap().unwrap();
    assert_eq!(
        admission(&d, delivery).await,
        WorkflowDeliveryAdmission::Refuse(DeliveryCancellationReason::RecipientRevoked)
    );

    // (c) Races: re-add, then run a removal and an admission together, twenty times.
    race_removals(&d, room, principal, delivery, 20).await;
}

/// C003 item 3, the email half: on an emailed turn the agent's question is emailed to the
/// requester alone and mapped; the requester's emailed answer (`In-Reply-To` the question)
/// resumes the parked run as its explicit reply, admits no second turn, and the final reply is
/// emailed too.
#[tokio::test]
async fn room_transport_an_emailed_question_is_answered_by_email_and_resumes_the_turn() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    Box::pin(ask_back_workflow(&d, "assistant", true)).await;
    let (_, email, principal) = requester(&d).await;
    let (owner, assistant) = (
        owner_principal(&d).await,
        agent_principal(&d, "assistant").await,
    );
    let room = open_room(&d, "asking", &[owner, assistant, principal]).await;
    let handle = handle_of(&d, assistant).await;
    let asked = email_room(&d, "asking", &email, "ask-1", &handle).await;
    let thread = asked.inbound_message.as_ref().unwrap().thread_id;
    Box::pin(
        d.run_until("the question is planned as an email", async || {
            thread_question(&d, thread).await.is_some()
        }),
    )
    .await;
    let (question, delivery, recipient) = thread_question(&d, thread).await.unwrap();
    assert_eq!(recipient, email, "the question goes to the requester alone");
    assert_eq!(
        admission(&d, delivery).await,
        WorkflowDeliveryAdmission::Proceed
    );
    let rfc: String = sqlx::query_scalar(
        "SELECT email.rfc_message_id FROM email_message_metadata AS email \
           JOIN external_messages AS mapping ON mapping.message_id = email.message_id \
           JOIN channel_bindings AS binding ON binding.id = mapping.binding_id \
         WHERE email.message_id = $1 AND binding.channel_id = $2",
    )
    .bind(question)
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let answered = d
        .email(RawInboundPayload {
            headers: Some(format!(
                "Message-ID: <ask-answer@example.test>\nIn-Reply-To: {rfc}\nReferences: {rfc}\n"
            )),
            to: d.address("asking"),
            from: email.clone(),
            subject: Some("Re: Room by email".into()),
            text: Some("Ship it".into()),
            ..Default::default()
        })
        .await;
    let answer = answered.inbound_message.as_ref().unwrap();
    assert_eq!(answer.thread_id, thread, "the answer joins the thread");
    let worker = Delivery::start(&d, ProviderCase::Accept);
    Box::pin(d.run_until(
        "the resumed turn finished and replied by email",
        async || {
            d.count("SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'completed'")
                .await
                == 1
                && delivered(&d, 2).await
        },
    ))
    .await;
    let sent = worker.stop().await.messages();
    assert!(sent.iter().all(|sent| {
        sent.email
            .recipients_to
            .iter()
            .map(ToString::to_string)
            .eq([email.clone()])
    }));
    assert_eq!(
        d.count("SELECT count(*) FROM room_turns WHERE company_id = $1")
            .await,
        1,
        "the answer is the wait's reply, not a second turn"
    );
    let intents = person_intents(&d, thread).await;
    let answer_intent = intents
        .iter()
        .find(|(message, _, _)| *message == answer.canonical_id.as_uuid())
        .expect("the answer's intent");
    assert_eq!(answer_intent.1.as_deref(), Some("matched"), "{intents:?}");
    let turn_run: Option<Uuid> =
        sqlx::query_scalar("SELECT run_id FROM room_turns WHERE thread_id = $1")
            .bind(thread)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
    assert_eq!(answer_intent.2, turn_run, "it resumed the turn's own run");
    let reply_to: Option<Uuid> = sqlx::query_scalar(
        "SELECT reply_to_message_id FROM workflow_message_intents WHERE message_id = $1",
    )
    .bind(answer.canonical_id.as_uuid())
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        reply_to,
        Some(question),
        "In-Reply-To mapped to the question"
    );
}

/// The generic path (a question; a tool reply's delivery takes the same exit). Removing the
/// requester also ends the turn waiting on them (p04 retirement), so the run's own admission
/// refuses first, as `workflow_cancelled`; a removal racing the admission of a fresh question each
/// round never deadlocks and answers proceed or a refusal of one of those two.
#[tokio::test]
async fn room_transport_a_question_delivery_is_refused_after_removal_and_races_cleanly() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    Box::pin(ask_back_workflow(&d, "assistant", true)).await;
    let (_, email, principal) = requester(&d).await;
    let (owner, assistant) = (
        owner_principal(&d).await,
        agent_principal(&d, "assistant").await,
    );
    let (actor, company) = (d.fixture.target.actor, d.fixture.target.company.as_uuid());
    let member = crate::entities::transport::PrincipalId::new(principal);
    let room = open_room(&d, "questions", &[owner, assistant, principal]).await;
    let (_, _, delivery) = Box::pin(planned_question(&d, "questions", &email)).await;
    assert_eq!(
        admission(&d, delivery).await,
        WorkflowDeliveryAdmission::Proceed
    );
    remove(&d, room, principal).await;
    assert_eq!(
        admission(&d, delivery).await,
        WorkflowDeliveryAdmission::Refuse(DeliveryCancellationReason::WorkflowCancelled),
        "(a) removal committed first"
    );
    for round in 0..5 {
        ChannelPersistence::change_room_roster(
            d.p(),
            actor,
            company,
            room,
            RoomRosterChange::Add(member),
        )
        .await
        .unwrap();
        let slug = "questions";
        let handle = handle_of(&d, assistant).await;
        let asked = email_room(&d, slug, &email, &format!("race-{round}"), &handle).await;
        let thread = asked.inbound_message.as_ref().unwrap().thread_id;
        Box::pin(d.run_until("the question is planned", async || {
            thread_question(&d, thread).await.is_some()
        }))
        .await;
        let (_, delivery, _) = thread_question(&d, thread).await.unwrap();
        let persistence = d.p().clone();
        let removal = tokio::spawn(async move {
            ChannelPersistence::change_room_roster(
                &persistence,
                actor,
                company,
                room,
                RoomRosterChange::Remove(member),
            )
            .await
        });
        let admitted = admission(&d, delivery).await;
        removal
            .await
            .unwrap()
            .expect("no deadlock or other failure");
        assert!(
            matches!(
                admitted,
                WorkflowDeliveryAdmission::Proceed
                    | WorkflowDeliveryAdmission::Refuse(
                        DeliveryCancellationReason::WorkflowCancelled
                            | DeliveryCancellationReason::RecipientRevoked
                    )
            ),
            "round {round}: {admitted:?}"
        );
    }
}

/// D2.4: the generic path takes no channel lock, so a question delivery admitted while its room's
/// unit is cancelled and archived never deadlocks; it answers proceed or a refusal, and the
/// archive completes.
#[tokio::test]
async fn room_transport_a_question_delivery_racing_cancel_and_archive_never_deadlocks() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    Box::pin(ask_back_workflow(&d, "assistant", true)).await;
    let (_, email, principal) = requester(&d).await;
    let (owner, assistant) = (
        owner_principal(&d).await,
        agent_principal(&d, "assistant").await,
    );
    let (actor, company) = (d.fixture.target.actor, d.fixture.target.company.as_uuid());
    for round in 0..4 {
        let unit = team_unit(&d, &format!("archived-{round}")).await;
        let slug = format!("archived-room-{round}");
        open_room_in(&d, &slug, unit, &[owner, assistant, principal]).await;
        let (_, _, delivery) = Box::pin(planned_question(&d, &slug, &email)).await;
        let persistence = d.p().clone();
        let archive = tokio::spawn(async move {
            crate::adapters::persistence::test_support::department_use_cases(&persistence)
                .archive_department(
                    actor.user_id(),
                    company,
                    crate::entities::department::DepartmentId::new(unit),
                    crate::application::ports::department::OpenWork::Cancel,
                )
                .await
        });
        let mut tx = d.p().pool().begin().await.unwrap();
        let admitted = workflow_delivery_admission_on(&mut tx, d.p().app_domain(), delivery)
            .await
            .expect("no deadlock or other failure");
        tx.commit().await.unwrap();
        archive.await.unwrap().expect("the archive completes");
        assert!(
            matches!(
                admitted,
                WorkflowDeliveryAdmission::Proceed | WorkflowDeliveryAdmission::Refuse(_)
            ),
            "round {round}: {admitted:?}"
        );
    }
}

/// The proposal guard's verdict on `proposal` re-inserted after `setup` ran in replica mode: the
/// stored row is removed with triggers off, the proposal's own active-ownership guard (which a
/// finished run can no longer meet) is disabled, and the deferred linkage trigger is made
/// immediate, so only `require_channel_reply_proposal_links` decides. Everything rolls back.
///
/// A changed route is re-sealed first: the integrity document carries the route, so its digest
/// and the action's `reply_integrity` and origin follow (the tables' own CHECKs prove them), and a
/// refusal is the route rule's, not a broken seal's. The unchanged row takes the same path.
async fn proposal_admitted(d: &Deployment, proposal: &Value, setup: &[&str]) -> bool {
    let company = d.fixture.target.company.as_uuid();
    let mut proposal = proposal.clone();
    proposal["integrity_document"]["route_snapshot"] = proposal["route_snapshot"].clone();
    let integrity: String = sqlx::query_scalar(
        "SELECT encode(sha256(convert_to(($1->'integrity_document')::text, 'UTF8')), 'hex')",
    )
    .bind(&proposal)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    proposal["integrity"] = json!(integrity);
    let proposal = &proposal;
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    for statement in setup {
        sqlx::query(statement)
            .bind(company)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE workflow_action_intents SET reply_integrity = $2->>'integrity', \
           operation = jsonb_set(operation, '{context,origin,integrity}', $2->'integrity') \
         WHERE company_id = $1 AND reply_proposal_id = ($2->>'id')::uuid",
    )
    .bind(company)
    .bind(proposal)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "DELETE FROM channel_reply_proposals WHERE company_id = $1 AND id = ($2->>'id')::uuid",
    )
    .bind(company)
    .bind(proposal)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("SET LOCAL session_replication_role = origin")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE channel_reply_proposals DISABLE TRIGGER channel_reply_proposal_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channel_reply_proposals \
         SELECT (jsonb_populate_record(NULL::channel_reply_proposals, $1)).*",
    )
    .bind(proposal)
    .execute(&mut *tx)
    .await
    .unwrap();
    let verdict = sqlx::query("SET CONSTRAINTS channel_reply_proposal_links IMMEDIATE")
        .execute(&mut *tx)
        .await;
    tx.rollback().await.unwrap();
    match verdict {
        Ok(_) => true,
        Err(error) => {
            assert!(
                error
                    .to_string()
                    .contains("requires its exact action and approval"),
                "{error}"
            );
            false
        }
    }
}

/// D2.7: the schema admits a room email reply only as `room_reply_email`, only for this run's own
/// room turn opened by a person's received email under a delivering run, and a desk never takes
/// that kind; a published room email needs its delivery.
#[tokio::test]
async fn room_transport_the_schema_admits_a_room_email_only_for_the_runs_emailed_turn() {
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "Answered"}).to_string(),
    )]))
    .await;
    let (_, email, principal) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "guarded", &[assistant, principal]).await;
    let handle = handle_of(&d, assistant).await;
    let asked = email_room(&d, "guarded", &email, "guard-1", &handle).await;
    let thread = asked.inbound_message.as_ref().unwrap().thread_id;
    Box::pin(d.run_until("the reply is published", async || {
        published(&d, thread).await.len() == 1
    }))
    .await;
    let company = d.fixture.target.company.as_uuid();
    let (proposal, run, message, delivery): (Value, Uuid, Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT to_jsonb(proposal), final.run_id, final.message_id, final.delivery_id \
         FROM channel_reply_decisions AS final \
         JOIN channel_reply_proposals AS proposal ON proposal.company_id = final.company_id \
           AND proposal.id = final.proposal_id \
         JOIN room_turns AS turn ON turn.company_id = final.company_id AND turn.run_id = final.run_id \
         WHERE final.company_id = $1 AND turn.thread_id = $2",
    )
    .bind(company)
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        proposal["route_snapshot"]["targets"][0]["kind"],
        "room_reply_email"
    );
    assert!(
        proposal_admitted(&d, &proposal, &[]).await,
        "the stored shape is admitted"
    );

    let mut desk_kind = proposal.clone();
    desk_kind["route_snapshot"]["targets"][0]["kind"] = json!("reply_email");
    assert!(
        !proposal_admitted(&d, &desk_kind, &[]).await,
        "a room's email reply is never the desk kind"
    );
    let as_desk =
        format!("UPDATE channels SET kind = 'desk' WHERE company_id = $1 AND id = '{room}'");
    assert!(
        !proposal_admitted(&d, &proposal, &[&as_desk]).await,
        "a desk never takes the room kind"
    );
    // The owner still resolves through the turn; only the turn's run is another's.
    let not_turn = format!(
        "UPDATE room_turns SET run_id = gen_random_uuid() WHERE company_id = $1 AND run_id = '{run}'"
    );
    assert!(
        !proposal_admitted(&d, &proposal, &[&not_turn]).await,
        "the source must be this run's own room-turn message"
    );
    let not_email = format!(
        "UPDATE messages SET audience = 'internal_only' WHERE company_id = $1 \
         AND id = '{}'",
        proposal["route_snapshot"]["targets"][0]["source"]
            .as_str()
            .unwrap()
    );
    assert!(
        !proposal_admitted(&d, &proposal, &[&not_email]).await,
        "the source must be a received email"
    );
    let agent_sender = format!(
        "UPDATE messages SET role = 'agent', content_exact = false WHERE company_id = $1 \
         AND id = '{}'",
        proposal["route_snapshot"]["targets"][0]["source"]
            .as_str()
            .unwrap()
    );
    assert!(
        !proposal_admitted(&d, &proposal, &[&agent_sender]).await,
        "the source must be a person's mail"
    );
    let mut quiet = proposal.clone();
    quiet["route_snapshot"]["delivery_policy"] = json!("in_app_only");
    // The owner's source is the intent row, so it carries the policy too: only the arm's
    // `deliver` condition is left to differ (09R-P05-B2-R1-F5).
    quiet["integrity_document"]["source"]["delivery_policy"] = json!("in_app_only");
    let in_app = format!(
        "UPDATE workflow_message_intents SET delivery_policy = 'in_app_only' WHERE company_id = $1 \
         AND id = (SELECT intent_id FROM room_turns WHERE run_id = '{run}')"
    );
    assert!(
        !proposal_admitted(&d, &quiet, &[&in_app]).await,
        "an in-app run never takes the room email kind"
    );

    let matches = "SELECT channel_reply_publication_matches($1, $2, $3, $4)";
    let delivery = delivery.expect("the room email was published with its delivery");
    let with_delivery: bool = sqlx::query_scalar(matches)
        .bind(company)
        .bind(run)
        .bind(message)
        .bind(delivery)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    assert!(with_delivery, "the published shape matches");
    // Without its delivery (an internal entry, no delivery row) the room email kind is refused,
    // and the same facts under the internal conversation kind are admitted: only the kind
    // differs. Rolled back.
    let mut tx = d.p().pool().begin().await.unwrap();
    for statement in [
        "SET LOCAL session_replication_role = replica".to_string(),
        format!("UPDATE messages SET audience = 'internal_only' WHERE id = '{message}'"),
        format!("DELETE FROM message_delivery_parts WHERE delivery_id = '{delivery}'"),
        format!("DELETE FROM message_deliveries WHERE id = '{delivery}'"),
    ] {
        sqlx::query(&statement).execute(&mut *tx).await.unwrap();
    }
    let matched = async |tx: &mut sqlx::Transaction<'_, sqlx::Postgres>| -> bool {
        sqlx::query_scalar(matches)
            .bind(company)
            .bind(run)
            .bind(message)
            .bind(None::<Uuid>)
            .fetch_one(&mut **tx)
            .await
            .unwrap()
    };
    let as_room_email = matched(&mut tx).await;
    // The route is sealed in the integrity document: re-seal it and the action, as
    // `proposal_admitted` does.
    for statement in [
        "UPDATE channel_reply_proposals AS proposal SET route_snapshot = changed.route, \
           integrity_document = changed.document, \
           integrity = encode(sha256(convert_to(changed.document::text, 'UTF8')), 'hex') \
         FROM (SELECT id, route, jsonb_set(integrity_document, '{route_snapshot}', route) AS document \
               FROM (SELECT id, integrity_document, jsonb_set(jsonb_set(route_snapshot, \
                       '{targets,0,kind}', '\"reply_internal\"'), '{targets,0,conversation}', 'true') AS route \
                     FROM channel_reply_proposals WHERE company_id = $1 AND run_id = $2) AS base) AS changed \
         WHERE proposal.company_id = $1 AND proposal.id = changed.id",
        "UPDATE workflow_action_intents AS action SET reply_integrity = proposal.integrity, \
           operation = jsonb_set(action.operation, '{context,origin,integrity}', to_jsonb(proposal.integrity)) \
         FROM channel_reply_proposals AS proposal \
         WHERE action.company_id = $1 AND proposal.company_id = $1 AND proposal.run_id = $2 \
           AND action.reply_proposal_id = proposal.id",
    ] {
        sqlx::query(statement)
            .bind(company)
            .bind(run)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let as_internal = matched(&mut tx).await;
    tx.rollback().await.unwrap();
    assert_eq!(
        (as_room_email, as_internal),
        (false, true),
        "a room email publication needs its delivery"
    );
}

/// 09R-P05-B2-R1-F3 (r4 D2.3 "the frozen route stays equal through waits"): a room member's
/// selection carries no approval policy in production (bootstrap writes none, nothing else
/// writes one), so the wait a room reply can outlast is a question's. The requester changes their
/// account email while the agent's question waits; the real change rebinds the old address to an
/// outsider. Their product answer resumes the turn, the final reply is still published in the
/// room, and every email to the old address is refused at delivery with no provider call.
#[tokio::test]
async fn room_transport_an_account_email_change_while_a_question_waits_publishes_in_the_room_only()
{
    use crate::use_cases::user::{ProfileUpdate, UserPersistence};
    let d = Box::pin(Deployment::new(Vec::new())).await;
    Box::pin(ask_back_workflow(&d, "assistant", true)).await;
    let (user, email, principal) = requester(&d).await;
    let (owner, assistant) = (
        owner_principal(&d).await,
        agent_principal(&d, "assistant").await,
    );
    let room = open_room(&d, "moving", &[owner, assistant, principal]).await;
    let (thread, question, _) = Box::pin(planned_question(&d, "moving", &email)).await;
    let username: String = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    let moved = crate::entities::value_objects::EmailAddress::from(format!(
        "moved-{}@example.test",
        Uuid::new_v4().simple()
    ));
    UserPersistence::update_profile(
        d.p(),
        user,
        ProfileUpdate {
            username: &username,
            email: &moved,
            avatar_url: None,
        },
    )
    .await
    .unwrap()
    .unwrap();
    let answer = crate::use_cases::thread::CanonicalMessageIngress::new(
        d.fixture.target.company.as_uuid(),
        AddressTarget::Desk(room),
        crate::application::ports::thread::qualified_email_identity(moved.as_str()).unwrap(),
        "Ship it".to_string(),
        crate::use_cases::thread::IngressOrigin::TrustedApplication,
    )
    .with_target_thread(thread)
    .with_reply_to_message(crate::entities::message::CanonicalMessageId::new(question));
    let answered = d.threads.ingest_canonical(answer).await.unwrap();
    assert!(answered.accepted, "{:?}", answered.rejection);
    let worker = Delivery::start(&d, ProviderCase::Accept);
    // The question's email and the final reply's: both go to the address the turn froze.
    Box::pin(d.run_until(
        "the turn completes and both emails are refused",
        async || {
            let deliveries = room_deliveries(&d).await;
            d.count("SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'completed'")
                .await
                == 1
                && deliveries.len() == 2
                && deliveries
                    .iter()
                    .all(|row| row.2.as_deref() == Some("recipient_revoked"))
        },
    ))
    .await;
    assert!(
        worker.stop().await.messages().is_empty(),
        "no provider call"
    );
    let final_reply = published(&d, thread).await;
    assert_eq!(
        final_reply.len(),
        1,
        "the final reply is published in the room"
    );
    assert_eq!(final_reply[0].author_principal_id, assistant);
}

/// Messages filed in `room`.
async fn room_entries(d: &Deployment, room: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages WHERE company_id = $1 AND channel_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// The queued rejection bounces to `to`, as their stored payload text.
async fn bounces(d: &Deployment, to: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT part.payload::text FROM message_deliveries AS delivery \
           JOIN message_delivery_parts AS part ON part.company_id = delivery.company_id \
            AND part.delivery_id = delivery.id \
         WHERE delivery.company_id = $1 AND delivery.purpose = 'notification' \
           AND delivery.external_destination = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(to)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// One more verified member than a room message may address, as `(principals, body)`: the body
/// mentions every one of them.
async fn crowd(d: &Deployment) -> (Vec<Uuid>, String) {
    let mut principals = Vec::new();
    let mut body = String::new();
    for _ in 0..=crate::entities::room_addressing::MAX_ROOM_ADDRESSEES {
        let (_, _, principal) = requester(d).await;
        body.push_str(&format!("@{} ", handle_of(d, principal).await));
        principals.push(principal);
    }
    (principals, body)
}

/// 09R-P05-B2-R1-F2, a real SMTP session with DNS-backed authentication: a member's mail to the
/// room is accepted and opens a turn; the same member's mail to the room with an open desk in
/// `Cc`, and a non-member's mail to the room, each answer 550 and file nothing in the room. SMTP
/// answers in the session and queues no bounce. Raw-MIME transports route the first envelope
/// recipient as `To` plus the header `Cc` (`parse_raw_mime_to_payload`), so `Cc` is how a second
/// destination reaches the ingest here.
#[tokio::test]
async fn room_transport_smtp_a_member_is_accepted_and_mixed_or_foreign_mail_answers_550() {
    use super::private_agent::open_desk;
    use super::private_agent::smtp::{Mail, submit};
    use crate::adapters::protocols::email::test_support::dns::LocalEmailDns;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    open_desk(&d).await;
    let (_, email, principal) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "smtproom", &[assistant, principal]).await;
    let handle = handle_of(&d, assistant).await;
    let room_address = EmailAddress::from(d.address("smtproom"));
    let dns = LocalEmailDns::start().await;
    let mail = |cc: Option<String>, sender: &str| {
        let mut mail = Mail::to(room_address.clone());
        mail.sender = sender.into();
        mail.cc = cc.map(EmailAddress::from);
        mail.body = Some(format!("@{handle} please answer"));
        mail
    };

    let opening = mail(None, &email);
    let opening_id = format!("<{}@sender.test>", opening.message);
    let answer = submit(&d, &dns, opening).await;
    assert!(answer.starts_with("250 "), "{answer}");
    assert_eq!(room_entries(&d, room).await, 1);
    let turns = "SELECT count(*) FROM room_turns WHERE company_id = $1";
    assert_eq!(
        d.count(turns).await,
        1,
        "the member's @handle opened a turn"
    );
    // A reply that quotes the opening's `@handle` line: filed, and the quoted mention addresses
    // nobody (09R-P05-B2-R2-F1).
    let mut quoting = mail(None, &email);
    quoting.in_reply_to = Some(opening_id);
    quoting.body = Some(format!(
        "Thanks, noted.\r\n\r\nOn Mon, a member wrote:\r\n> @{handle} please answer"
    ));
    let quoted = submit(&d, &dns, quoting).await;
    assert!(quoted.starts_with("250 "), "{quoted}");
    assert_eq!(room_entries(&d, room).await, 2, "the reply is filed");
    assert_eq!(d.count(turns).await, 1, "a quoted @handle opens no turn");
    let mixed = submit(&d, &dns, mail(Some(d.address("support")), &email)).await;
    assert!(
        mixed.starts_with("550 5.7.1 Message rejected (A room takes mail addressed to it alone)"),
        "{mixed}"
    );
    let foreign = submit(&d, &dns, mail(None, CUSTOMER)).await;
    assert!(foreign.starts_with("550 "), "{foreign}");
    assert!(
        !foreign.contains("room"),
        "a refused sender learns nothing of the room: {foreign}"
    );
    open_room(&d, "smtproom2", &[assistant, principal]).await;
    let two_rooms = submit(&d, &dns, mail(Some(d.address("smtproom2")), &email)).await;
    assert!(
        two_rooms.contains("A room takes mail addressed to it alone"),
        "{two_rooms}"
    );
    let mut as_agent = mail(None, &email);
    as_agent.sender = d.address("assistant").into();
    let as_agent = submit(&d, &dns, as_agent).await;
    // Mail from outside claiming an agent's platform address fails the platform domain's DMARC:
    // that, not room standing, is what refuses it (09R-P05-B2-R2-S1 item 3).
    assert_eq!(
        as_agent.trim_end(),
        "550 5.7.1 Message rejected (DMARC authentication did not pass)",
        "an agent's address as From"
    );
    assert_eq!(
        room_entries(&d, room).await,
        2,
        "nothing more is filed in the room"
    );

    let mut quiet = mail(None, &email);
    quiet.recipient = d.address("smtproom.quiet").into();
    let quiet = submit(&d, &dns, quiet).await;
    assert!(quiet.starts_with("250 "), "{quiet}");
    assert_eq!(room_entries(&d, room).await, 3, "a quiet message is filed");
    assert_eq!(
        d.count("SELECT count(*) FROM room_turns WHERE company_id = $1")
            .await,
        1,
        "and admits no turn"
    );

    let (mut crowd, body) = crowd(&d).await;
    crowd.push(principal);
    let crowded_room = open_room(&d, "smtpcrowd", &crowd).await;
    let mut crowded = Mail::to(d.address("smtpcrowd").into());
    crowded.sender = email.as_str().into();
    crowded.body = Some(body);
    let crowded = submit(&d, &dns, crowded).await;
    assert!(
        crowded.starts_with(
            "550 5.7.1 Message rejected (A room message addresses at most 16 members)"
        ),
        "{crowded}"
    );
    assert_eq!(room_entries(&d, crowded_room).await, 0);
    assert!(bounces(&d, &email).await.is_empty() && bounces(&d, CUSTOMER).await.is_empty());
    dns.stop().await;
}

/// 09R-P05-B2-R1-F2, the signed Resend webhook through the durable inbox and decoder: a member's
/// mail posted twice is one message; the member's mail to the room with an open desk in `Cc` is
/// refused with a queued bounce stating the cause; a non-member's mail to the room with the desk
/// in `Cc` files the desk copy only, with no bounce and no room entry.
#[tokio::test]
async fn room_transport_resend_webhook_accepts_a_member_once_and_bounces_mixed_mail_with_its_cause()
{
    use super::private_agent::open_desk;
    use super::private_agent::webhook::{Mail, ProviderAuth, SECRET, Webhook, key};
    use crate::{
        application::ports::sandbox::{CreateSandbox, SandboxPersistence},
        entities::{access_level::AccessLevel, company::SandboxKind},
    };
    use axum::http::StatusCode;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    open_desk(&d).await;
    let (_, email, principal) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "hookroom", &[assistant, principal]).await;
    let handle = handle_of(&d, assistant).await;
    let room_address = EmailAddress::from(d.address("hookroom"));
    let mail = |cc: Option<String>, sender: &str| {
        let mut mail = Mail::to(room_address.clone());
        mail.sender = sender.into();
        mail.cc = cc.map(EmailAddress::from);
        mail.body = Some(format!("@{handle} please answer"));
        mail
    };

    let member = Webhook::new(&d, mail(None, &email));
    assert_eq!(member.post(&key(SECRET)).await, StatusCode::OK);
    assert_eq!(
        member.post(&key(SECRET)).await,
        StatusCode::OK,
        "the same event again"
    );
    let mut retained = Vec::new();
    for kind in [SandboxKind::Interactive, SandboxKind::Attempt] {
        let (sandbox, _) = d
            .p()
            .create_sandbox(&CreateSandbox {
                source: d.fixture.target.company,
                creator: d.fixture.target.actor.user_id(),
                kind,
                label: "Retained transport event".into(),
                ttl: chrono::Duration::minutes(20),
                ceiling: AccessLevel::PUBLIC,
            })
            .await
            .unwrap();
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO inbound_events(id,company_id,transport,external_event_key,correlation_id,
                    raw_payload,content_type,content_hash,safe_header_facts,available_at,received_at)
             SELECT gen_random_uuid(),$2,transport,external_event_key,gen_random_uuid(),
                    raw_payload,content_type,content_hash,safe_header_facts,
                    clock_timestamp()-interval '1 minute',received_at
               FROM inbound_events WHERE company_id=$1
             RETURNING id",
        )
        .bind(d.fixture.target.company.as_uuid())
        .bind(sandbox.id)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
        retained.push(id);
    }
    assert_eq!(member.process().await, "completed");
    let skipped: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM inbound_events WHERE id=ANY($1) AND status='pending'
          AND attempt_count=0 AND execution_id IS NULL",
    )
    .bind(&retained)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(skipped, 2);
    assert_eq!(room_entries(&d, room).await, 1, "one message for the event");

    let mixed = Webhook::new(&d, mail(Some(d.address("support")), &email));
    assert_eq!(mixed.post(&key(SECRET)).await, StatusCode::OK);
    assert_eq!(mixed.process().await, "ignored");
    let bounced = bounces(&d, &email).await;
    assert_eq!(bounced.len(), 1, "{bounced:?}");
    assert!(
        bounced[0].contains("a room takes mail addressed to it alone")
            && bounced[0].contains("to the room's address alone")
            && !bounced[0].contains("desk address"),
        "{}",
        bounced[0]
    );

    let desks_before = d
        .count("SELECT count(*) FROM messages WHERE company_id = $1 AND direction = 'inbound'")
        .await;
    let foreign = Webhook::new(&d, mail(Some(d.address("support")), CUSTOMER));
    assert_eq!(foreign.post(&key(SECRET)).await, StatusCode::OK);
    assert_eq!(foreign.process().await, "completed");
    assert_eq!(
        d.count("SELECT count(*) FROM messages WHERE company_id = $1 AND direction = 'inbound'")
            .await,
        desks_before + 1,
        "the desk copy is filed"
    );
    assert_eq!(
        room_entries(&d, room).await,
        1,
        "no room entry for a non-member"
    );
    assert!(bounces(&d, CUSTOMER).await.is_empty(), "and no bounce");

    let (mut crowd, body) = crowd(&d).await;
    crowd.push(principal);
    let crowded_room = open_room(&d, "hookcrowd", &crowd).await;
    let mut crowded = Mail::to(d.address("hookcrowd").into());
    crowded.sender = email.as_str().into();
    crowded.body = Some(body);
    let crowded = Webhook::new(&d, crowded);
    assert_eq!(crowded.post(&key(SECRET)).await, StatusCode::OK);
    assert_eq!(crowded.process().await, "ignored");
    assert_eq!(room_entries(&d, crowded_room).await, 0);
    let bounced = bounces(&d, &email).await;
    assert_eq!(bounced.len(), 2, "{bounced:?}");
    assert!(
        bounced
            .iter()
            .any(|bounce| bounce.contains("a room message can address at most 16 members")),
        "{bounced:?}"
    );

    let mut forged = mail(None, &email);
    forged.auth = ProviderAuth::ForgedTopHeader;
    let forged = Webhook::new(&d, forged);
    assert_eq!(forged.post(&key(SECRET)).await, StatusCode::OK);
    assert_eq!(forged.process().await, "ignored");
    assert_eq!(
        room_entries(&d, room).await,
        1,
        "a member's address whose DMARC verdict is not the receiving MTA's is refused"
    );

    remove(&d, room, principal).await;
    let removed = Webhook::new(&d, mail(None, &email));
    assert_eq!(removed.post(&key(SECRET)).await, StatusCode::OK);
    assert_eq!(removed.process().await, "ignored");
    assert_eq!(
        room_entries(&d, room).await,
        1,
        "a removed member is refused"
    );
    assert_eq!(bounces(&d, &email).await.len(), 2, "with no bounce");
}

/// 09R-P05-B2-R1-F6 item 1: the shared planner refuses a room email for an in-app run before any
/// delivery is composed, while the same reply to a desk's email is planned in-app (p08 D1.7). The
/// route is chosen only for a delivering run, so an in-app one naming it is a forged route.
#[tokio::test]
async fn room_transport_the_planner_never_plans_a_room_email_in_app() {
    use crate::application::transport::{DeliveryComposer, TransportRenderers};
    use crate::application::workflow::DeliveryPolicy;
    use crate::application::workflow::message::{
        MessageArguments, MessageKind, MessagePlanner, MessagePublicationIdentity, MessageRoutes,
        MessageSender, RouteTarget, WorkflowMessageAuthor,
    };
    use crate::domain::entities::address::AddressTarget;
    use std::sync::Arc;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let renderers = TransportRenderers::new()
        .register(Arc::new(
            crate::adapters::protocols::email::EmailRenderer::new(APP_DOMAIN),
        ))
        .unwrap();
    let planner = MessagePlanner::new(
        DeliveryComposer::new(Arc::new(renderers), Arc::new(d.p().clone())),
        Arc::new(d.p().clone()),
        APP_DOMAIN.into(),
    );
    let source = crate::entities::message::CanonicalMessageId::new(Uuid::new_v4());
    let arguments = MessageArguments::parse(
        MessageKind::Reply,
        &json!({"source_message": source.as_uuid(), "content": {"subject": "Re: a request", "body": "Answered"}}),
    )
    .unwrap();
    let sender = MessageSender {
        target: AddressTarget::Desk(Uuid::new_v4()),
        slug: crate::entities::value_objects::ChannelSlug::from("lounge"),
        name: "Lounge".into(),
    };
    let fields = (
        source,
        Uuid::new_v4(),
        sender,
        EmailAddress::from("requester@example.test"),
        crate::entities::value_objects::MessageId::from("<request@example.test>"),
    );
    let routes = |target: RouteTarget, delivery_policy| MessageRoutes {
        company_slug: crate::entities::value_objects::CompanySlug::from("workflow-tests"),
        correlation_id: crate::entities::correlation::CorrelationId::new(),
        targets: vec![target],
        author: WorkflowMessageAuthor::Agent(crate::entities::transport::PrincipalId::new(
            Uuid::new_v4(),
        )),
        delivery_policy,
    };
    let identity = MessagePublicationIdentity {
        company: d.fixture.target.company,
        invocation: crate::domain::workflow::ActionInvocationId::new(Uuid::new_v4()),
    };
    let room = RouteTarget::RoomReplyEmail {
        source: fields.0,
        thread: fields.1,
        sender: fields.2.clone(),
        recipient: fields.3.clone(),
        in_reply_to: fields.4.clone(),
        references: Vec::new(),
        relay: None,
    };
    let desk = RouteTarget::ReplyEmail {
        source: fields.0,
        thread: fields.1,
        sender: fields.2,
        recipient: fields.3,
        in_reply_to: fields.4,
        references: Vec::new(),
        relay: None,
    };
    let refused = planner
        .plan(
            identity,
            &arguments,
            &routes(room, DeliveryPolicy::InAppOnly),
        )
        .await;
    assert!(
        matches!(refused, Err(crate::app_error::AppError::BadRequest(_))),
        "{refused:?}"
    );
    let in_app = planner
        .plan(
            identity,
            &arguments,
            &routes(desk, DeliveryPolicy::InAppOnly),
        )
        .await
        .unwrap();
    let [destination] = in_app.destinations.as_slice() else {
        panic!("one destination");
    };
    assert!(destination.delivery.is_none() && destination.recipient.is_none());
}

/// 09R-P05-B2-R1-F6 item 4: the requester's plain email reply to the emailed answer, with no
/// `@handle`, continues the thread and opens one new turn, answered by email again to the
/// requester alone; adding a member afterwards sends nothing.
#[tokio::test]
async fn room_transport_a_requesters_email_reply_to_the_answer_is_answered_by_email_again() {
    let d = Box::pin(Deployment::new(vec![
        LlmTurn::text(json!({"body": "First answer"}).to_string()),
        LlmTurn::text(json!({"body": "Second answer"}).to_string()),
    ]))
    .await;
    let (_, email, principal) = requester(&d).await;
    let (_, _, late) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "againroom", &[assistant, principal]).await;
    let handle = handle_of(&d, assistant).await;
    let asked = email_room(&d, "againroom", &email, "again-1", &handle).await;
    let thread = asked.inbound_message.as_ref().unwrap().thread_id;
    let delivery = Delivery::start(&d, ProviderCase::Accept);
    Box::pin(d.run_until("the first answer is emailed", async || {
        published(&d, thread).await.len() == 1 && delivered(&d, 1).await
    }))
    .await;
    let answer = delivery.provider.messages()[0].email.message_id.clone();

    let replied = d
        .email(RawInboundPayload {
            headers: Some(format!(
                "Message-ID: <again-2@example.test>\nIn-Reply-To: {answer}\nReferences: <again-1@example.test> {answer}\n"
            )),
            to: d.address("againroom"),
            from: email.clone(),
            subject: Some("Re: Room by email".into()),
            text: Some("Thanks, and one more thing".into()),
            ..Default::default()
        })
        .await;
    assert!(replied.accepted, "{:?}", replied.rejection);
    assert_eq!(
        replied.inbound_message.as_ref().unwrap().thread_id,
        thread,
        "the reply continues the thread"
    );
    Box::pin(d.run_until("the second answer is emailed", async || {
        published(&d, thread).await.len() == 2 && delivered(&d, 2).await
    }))
    .await;
    assert_eq!(
        d.count("SELECT count(*) FROM room_turns WHERE company_id = $1")
            .await,
        2,
        "one new turn"
    );

    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        d.fixture.target.company.as_uuid(),
        room,
        RoomRosterChange::Add(crate::entities::transport::PrincipalId::new(late)),
    )
    .await
    .unwrap();
    let provider = delivery.stop().await;
    let sent = provider.messages();
    assert_eq!(sent.len(), 2, "two answers, nothing for the roster change");
    let second = &sent[1].email;
    assert_eq!(
        second
            .recipients_to
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec![email]
    );
    assert!(second.recipients_cc.is_empty());
    assert_eq!(
        second.in_reply_to.as_ref().map(ToString::to_string),
        Some("<again-2@example.test>".to_string())
    );
    assert_eq!(room_deliveries(&d).await.len(), 2);
    // The room pane's `To:` line is built from the entry's room addressees alone
    // (`pages::room_timeline::room_entry`); an emailed answer addresses nobody, so the requester its
    // email went to is never shown as addressed in the room (09R-C007 item 2, R2-F1).
    for reply in published(&d, thread).await {
        let addressed: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM room_message_addressees WHERE company_id = $1 AND message_id = $2",
        )
        .bind(d.fixture.target.company.as_uuid())
        .bind(reply.message_id)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
        assert_eq!(
            addressed, 0,
            "an emailed answer addresses nobody in the room"
        );
    }
}

/// 09R-C007 item 1, recorded rather than changed (p06 TASK "B1 decisions" 4): inbound mail is
/// routed by its first envelope recipient plus its `Cc` header. A second `To` platform address —
/// a second `RCPT TO` over SMTP, a second `received_for` on Resend — is not delivered, and the
/// room rule is not reached through it: room first, the room takes the mail alone; desk first,
/// the desk files it and the room receives nothing. `rooms.md` and `transport_architecture.md`
/// state this limit.
#[tokio::test]
async fn room_transport_a_second_to_address_is_not_routed_over_smtp_or_resend() {
    use super::private_agent::open_desk;
    use super::private_agent::{smtp, webhook};
    use crate::adapters::protocols::email::test_support::dns::LocalEmailDns;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    open_desk(&d).await;
    let (_, email, principal) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "firstto", &[assistant, principal]).await;
    let (room_address, desk_address) = (
        EmailAddress::from(d.address("firstto")),
        EmailAddress::from(d.address("support")),
    );
    let dns = LocalEmailDns::start().await;
    // (room entries, desk entries) after each mail.
    let filed = async || {
        (
            room_entries(&d, room).await,
            room_entries(&d, d.channel).await,
        )
    };
    let before = filed().await;

    let mut room_first = smtp::Mail::to(room_address.clone());
    room_first.sender = email.as_str().into();
    room_first.also_to = vec![desk_address.clone()];
    let answer = smtp::submit(&d, &dns, room_first).await;
    assert!(answer.starts_with("250 "), "{answer}");
    assert_eq!(filed().await, (before.0 + 1, before.1), "SMTP, room first");
    let mut desk_first = smtp::Mail::to(desk_address.clone());
    desk_first.sender = email.as_str().into();
    desk_first.also_to = vec![room_address.clone()];
    let answer = smtp::submit(&d, &dns, desk_first).await;
    assert!(answer.starts_with("250 "), "{answer}");
    assert_eq!(
        filed().await,
        (before.0 + 1, before.1 + 1),
        "SMTP, desk first"
    );

    let mut room_first = webhook::Mail::to(room_address.clone());
    room_first.sender = email.as_str().into();
    room_first.also_to = vec![desk_address.clone()];
    let hook = webhook::Webhook::new(&d, room_first);
    assert_eq!(
        hook.post(&webhook::key(webhook::SECRET)).await,
        axum::http::StatusCode::OK
    );
    assert_eq!(hook.process().await, "completed");
    assert_eq!(
        filed().await,
        (before.0 + 2, before.1 + 1),
        "Resend, room first"
    );
    let mut desk_first = webhook::Mail::to(desk_address);
    desk_first.sender = email.as_str().into();
    desk_first.also_to = vec![room_address];
    let hook = webhook::Webhook::new(&d, desk_first);
    assert_eq!(
        hook.post(&webhook::key(webhook::SECRET)).await,
        axum::http::StatusCode::OK
    );
    assert_eq!(hook.process().await, "completed");
    assert_eq!(
        filed().await,
        (before.0 + 2, before.1 + 2),
        "Resend, desk first"
    );
}

/// 09R-C007 item 2 (SMTP, room + another address): the room rule counts only addresses the sender
/// may write to (`prepare_channels`' authorized candidates). An agent's direct address the member
/// may write to refuses the room mail whole; a second room the sender is not on is passed over,
/// and the first room takes the mail; an address that does not exist refuses the mail whole as
/// undeliverable, as it does for any desk.
#[tokio::test]
async fn room_transport_smtp_a_room_and_another_address_is_refused_only_when_the_sender_may_write_there()
 {
    use super::private_agent::smtp::{Mail, submit};
    use crate::adapters::protocols::email::test_support::dns::LocalEmailDns;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let (_, email, principal) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "directroom", &[assistant, principal]).await;
    let closed = open_room(&d, "closedroom", &[assistant]).await;
    let dns = LocalEmailDns::start().await;
    let send = async |cc: String| {
        let mut mail = Mail::to(EmailAddress::from(d.address("directroom")));
        mail.sender = email.as_str().into();
        mail.cc = Some(EmailAddress::from(cc));
        submit(&d, &dns, mail).await
    };
    let direct = send(d.address("assistant")).await;
    assert!(
        direct.starts_with("550 5.7.1 Message rejected (A room takes mail addressed to it alone)"),
        "{direct}"
    );
    assert_eq!(room_entries(&d, room).await, 0);
    let unknown = send(d.address("nobody-here")).await;
    assert!(
        unknown.starts_with("550 5.7.1 Message rejected (Channel address not found or misspelled)"),
        "{unknown}"
    );
    assert_eq!(room_entries(&d, room).await, 0);
    let not_on = send(d.address("closedroom")).await;
    assert!(not_on.starts_with("250 "), "{not_on}");
    assert_eq!(
        (room_entries(&d, room).await, room_entries(&d, closed).await),
        (1, 0),
        "the room the sender is not on is passed over"
    );
}

/// 06A journey 3, attachment mentions start nothing (09R-P06-B2-R1-F1): a member's email whose body
/// names nobody carries a text attachment reading `@handle please answer`. The production MIME
/// parser keeps the attachment out of the body, so the message is filed with its attachment and
/// addresses nobody, and no turn opens. The same `@handle` in the body opens one.
#[tokio::test]
async fn room_transport_an_at_handle_inside_an_attachment_opens_no_turn() {
    use crate::entities::auth::AuthVerdict;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let (_, email, principal) = requester(&d).await;
    let assistant = agent_principal(&d, "assistant").await;
    let room = open_room(&d, "attachroom", &[assistant, principal]).await;
    let handle = handle_of(&d, assistant).await;
    let raw = format!(
        "From: {email}\r\nTo: {to}\r\nSubject: Notes\r\nMessage-ID: <attach-1@example.test>\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n\
         --b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nNotes attached.\r\n\
         --b1\r\nContent-Type: text/plain; name=\"notes.txt\"\r\n\
         Content-Disposition: attachment; filename=\"notes.txt\"\r\n\r\n@{handle} please answer\r\n\
         --b1--\r\n",
        to = d.address("attachroom"),
    );
    let payload = crate::adapters::protocols::email::parse_raw_mime_to_payload(
        raw.as_bytes(),
        Some(&email),
        Some(&d.address("attachroom")),
        &[d.address("attachroom")],
        AuthVerdict::Pass,
        AuthVerdict::Pass,
        AuthVerdict::Pass,
    );
    assert_eq!(
        payload.attachments_data.len(),
        1,
        "the part is an attachment"
    );
    assert!(
        !payload
            .text
            .as_deref()
            .unwrap_or_default()
            .contains(&handle),
        "the body does not carry the attachment's text: {:?}",
        payload.text
    );
    let filed = d.email(payload).await;
    let message = filed
        .inbound_message
        .as_ref()
        .unwrap()
        .canonical_id
        .as_uuid();
    let addressed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_message_addressees WHERE company_id = $1 AND message_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(message)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(addressed, 0, "the attachment's @handle addresses nobody");
    let turns = "SELECT count(*) FROM room_turns WHERE company_id = $1";
    assert_eq!(d.count(turns).await, 0, "no turn opened");
    assert_eq!(room_entries(&d, room).await, 1, "the message is filed");
    // The control: the same @handle in the body opens one turn.
    email_room(&d, "attachroom", &email, "attach-2", &handle).await;
    assert_eq!(d.count(turns).await, 1);
}
