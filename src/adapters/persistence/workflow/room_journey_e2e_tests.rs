//! Plan 09 p06 B2 (06A): complete room journeys on the production engine with scripted models.
//! Each journey composes behaviour the phase tests prove one part at a time.
use super::integration::verified_person;
use super::*;
use crate::entities::message::CanonicalMessageId;
use crate::entities::room_addressing::MentionSpan;
use crate::use_cases::thread::{CanonicalMessageIngress, IngressOrigin};

/// A scripted model that answers `answers` in order and keeps every request it was sent.
async fn recording_llm(
    answers: Vec<Value>,
) -> (
    crate::services::test_support::ScriptedLlm,
    Arc<std::sync::Mutex<Vec<Value>>>,
) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let exchanges = answers
        .into_iter()
        .enumerate()
        .map(|(index, answer)| {
            let seen = seen.clone();
            crate::services::test_support::ScriptedExchange::new(
                move |request| {
                    seen.lock().unwrap().push(request.body.clone());
                    Ok(())
                },
                crate::services::test_support::ScriptedResponse::json_body(
                    LlmTurn::text(answer.to_string()).into_body(index),
                ),
            )
        })
        .collect();
    (
        crate::services::test_support::scripted_scenario(exchanges).await,
        seen,
    )
}

/// A product post by the account with `email`, mentioning `mentioned` with structured spans and
/// optionally replying to `reply_to`.
async fn post(
    d: &Deployment,
    room: Uuid,
    thread: Option<Uuid>,
    reply_to: Option<Uuid>,
    mentioned: &[(Uuid, String)],
    text: &str,
    email: &str,
) -> (Uuid, Uuid) {
    let mut body = String::new();
    let mut spans = Vec::new();
    for (principal, handle) in mentioned {
        let token = format!("@{handle}");
        spans.push(MentionSpan {
            start: body.len(),
            end: body.len() + token.len(),
            principal: crate::entities::transport::PrincipalId::new(*principal),
        });
        body.push_str(&token);
        body.push(' ');
    }
    body.push_str(text);
    let mut ingress = CanonicalMessageIngress::new(
        d.fixture.target.company.as_uuid(),
        AddressTarget::Desk(room),
        crate::application::ports::thread::qualified_email_identity(email.to_owned()).unwrap(),
        body,
        IngressOrigin::TrustedApplication,
    )
    .with_subject("Journey")
    .with_mentions(spans);
    if let Some(thread) = thread {
        ingress = ingress.with_target_thread(thread);
    }
    if let Some(parent) = reply_to {
        ingress = ingress.with_reply_to_message(CanonicalMessageId::new(parent));
    }
    let ingested = d.threads.ingest_canonical(ingress).await.unwrap();
    assert!(ingested.accepted, "{:?}", ingested.rejection);
    let message = ingested.inbound_message.unwrap();
    (message.thread_id, message.canonical_id.as_uuid())
}

/// The thread's messages in order: (author principal, role, body).
async fn conversation(d: &Deployment, thread: Uuid) -> Vec<(Uuid, String, String)> {
    sqlx::query_as(
        "SELECT message.author_principal_id, message.role::text, message.clean_text_body \
         FROM thread_messages AS association JOIN messages AS message \
           ON message.company_id = association.company_id AND message.id = association.message_id \
         WHERE association.company_id = $1 AND association.thread_id = $2 \
         ORDER BY message.created_at, message.id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// Messages filed outside the journey: a copy of the thread's messages anywhere but `room`, or
/// any message filed into another thread (a direct inbox, a desk) since the thread began.
async fn filed_elsewhere(d: &Deployment, thread: Uuid, room: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages AS copy JOIN messages AS message \
           ON message.company_id = copy.company_id AND message.id = copy.message_id \
         WHERE copy.company_id = $1 AND ( \
           (copy.channel_id IS DISTINCT FROM $3 AND copy.message_id IN \
              (SELECT message_id FROM thread_messages WHERE company_id = $1 AND thread_id = $2)) \
           OR (copy.thread_id <> $2 AND message.created_at >= \
              (SELECT min(first.created_at) FROM thread_messages AS filed JOIN messages AS first \
                 ON first.company_id = filed.company_id AND first.id = filed.message_id \
               WHERE filed.company_id = $1 AND filed.thread_id = $2)))",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// Turns of the thread in sequence order: (member, state, discussion).
async fn turns(d: &Deployment, thread: Uuid) -> Vec<(Uuid, String, Option<Uuid>)> {
    sqlx::query_as(
        "SELECT member_principal_id, state, discussion_id FROM room_turns \
         WHERE company_id = $1 AND thread_id = $2 ORDER BY sequence NULLS LAST, created_at",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// 06A journey 1: two people and two agents in a room. The owner mentions Researcher;
/// Researcher's findings address Writer by its label; Writer's model sees those findings and
/// answers; the second person replies to Writer's message without typing a mention, which
/// addresses Writer again, and Writer's model sees that reply. Everything stays in one room thread
/// under its authors, no message is filed in a direct inbox or anywhere else, and a third agent on
/// the roster that nobody addressed never runs.
#[tokio::test]
async fn room_journey_two_people_and_two_agents_share_one_thread() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let (researcher_llm, _) = recording_llm(vec![
        json!({"body": "Findings: churn rose 4%", "mentions": ["agent writer"]}),
    ])
    .await;
    let (writer_llm, writer_seen) = recording_llm(vec![
        json!({"body": "Draft: churn is up four percent"}),
        json!({"body": "Tightened draft"}),
    ])
    .await;
    let (bystander_llm, _) = recording_llm(Vec::new()).await;
    for (slug, llm) in [
        ("researcher", &researcher_llm),
        ("writer", &writer_llm),
        ("bystander", &bystander_llm),
    ] {
        Box::pin(scripted_agent(&d, slug, &llm.base_url)).await;
    }
    let (researcher, writer, bystander, owner) = (
        agent_principal(&d, "researcher").await,
        agent_principal(&d, "writer").await,
        agent_principal(&d, "bystander").await,
        owner_principal(&d).await,
    );
    let (_, colleague, colleague_email) = verified_person(
        &d,
        crate::entities::company_member::CompanyAccessRole::Member,
    )
    .await;
    let owner_email: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
        .bind(d.fixture.target.actor.user_id())
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    let room = open_room(
        &d,
        "journey",
        &[owner, colleague, researcher, writer, bystander],
    )
    .await;
    let researcher_handle = handle_of(&d, researcher).await;
    let (thread, _) = post(
        &d,
        room,
        None,
        None,
        &[(researcher, researcher_handle)],
        "what happened to churn?",
        &owner_email,
    )
    .await;
    Box::pin(d.run_until("Researcher and Writer answered", async || {
        published(&d, thread).await.len() == 2
    }))
    .await;
    let writer_message = published(&d, thread).await[1].message_id;
    post(
        &d,
        room,
        Some(thread),
        Some(writer_message),
        &[],
        "Please tighten it",
        &colleague_email,
    )
    .await;
    Box::pin(d.run_until("Writer answered the reply", async || {
        published(&d, thread).await.len() == 3
            && d.count(&format!(
                "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = '{thread}' \
                   AND state IN ('queued', 'active', 'cancelling')"
            ))
            .await
                == 0
    }))
    .await;

    let writer_handle = handle_of(&d, writer).await;
    let messages = conversation(&d, thread).await;
    let authors: Vec<(Uuid, &str)> = messages
        .iter()
        .map(|(author, role, _)| (*author, role.as_str()))
        .collect();
    assert_eq!(
        authors,
        [
            (owner, "human"),
            (researcher, "agent"),
            (writer, "agent"),
            (colleague, "human"),
            (writer, "agent"),
        ],
        "one thread, every entry under its author: {messages:?}"
    );
    assert_eq!(
        messages[1].2,
        format!("@{writer_handle} Findings: churn rose 4%")
    );
    assert_eq!(messages[3].2, "Please tighten it", "no mention typed");
    let reply_addressees: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT addressee.principal_id, addressee.reason FROM room_message_addressees AS addressee \
         JOIN messages AS message ON message.company_id = addressee.company_id \
           AND message.id = addressee.message_id \
         WHERE addressee.company_id = $1 AND message.clean_text_body = 'Please tighten it'",
    )
    .bind(d.fixture.target.company.as_uuid())
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        reply_addressees,
        [(writer, "reply".to_string())],
        "the reply addresses Writer"
    );
    let ran: Vec<(Uuid, String)> = turns(&d, thread)
        .await
        .into_iter()
        .map(|(member, state, _)| (member, state))
        .collect();
    assert_eq!(
        ran,
        [
            (researcher, "completed".to_string()),
            (writer, "completed".to_string()),
            (writer, "completed".to_string()),
        ]
    );
    let seen = writer_seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert!(
        seen[0].to_string().contains("Findings: churn rose 4%"),
        "Writer's first request carries Researcher's findings"
    );
    assert!(
        seen[1].to_string().contains("Please tighten it"),
        "Writer's second request carries the colleague's reply"
    );
    assert_eq!(
        filed_elsewhere(&d, thread, room).await,
        0,
        "no copy and no message in any other thread"
    );
    assert_eq!(researcher_llm.finish().await.unwrap(), 1);
    assert_eq!(writer_llm.finish().await.unwrap(), 2);
    assert_eq!(
        bystander_llm.finish().await.unwrap(),
        0,
        "the unaddressed agent never ran"
    );
}

/// 06A journey 2: one message mentions Researcher then Writer. One turn each, run in mention
/// order in one discussion; Writer's model sees Researcher's reply; the two replies address nobody,
/// so nothing further runs. (Competing workers and redelivery: `room_turn_competing_workers_admit_each_turn_once`,
/// `room_notification_redelivery_and_competing_deliveries_notify_once`; another thread running
/// while one waits: `room_reply_wait_an_explicit_answer_resumes_the_turn_and_a_competing_answer_is_ordinary`.)
#[tokio::test]
async fn room_journey_one_message_mentioning_two_agents_runs_them_in_order() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let (researcher_llm, _) =
        recording_llm(vec![json!({"body": "Researcher notes: three causes"})]).await;
    let (writer_llm, writer_seen) = recording_llm(vec![json!({"body": "Writer summary"})]).await;
    Box::pin(scripted_agent(&d, "researcher", &researcher_llm.base_url)).await;
    Box::pin(scripted_agent(&d, "writer", &writer_llm.base_url)).await;
    let (researcher, writer, owner) = (
        agent_principal(&d, "researcher").await,
        agent_principal(&d, "writer").await,
        owner_principal(&d).await,
    );
    let owner_email: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
        .bind(d.fixture.target.actor.user_id())
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    let room = open_room(&d, "pair", &[owner, researcher, writer]).await;
    let mentioned = [
        (researcher, handle_of(&d, researcher).await),
        (writer, handle_of(&d, writer).await),
    ];
    let (thread, _) = post(
        &d,
        room,
        None,
        None,
        &mentioned,
        "both of you",
        &owner_email,
    )
    .await;
    Box::pin(d.run_until("both answered and nothing is open", async || {
        published(&d, thread).await.len() == 2
            && d.count(&format!(
                "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = '{thread}' \
                   AND state IN ('queued', 'active', 'cancelling')"
            ))
            .await
                == 0
    }))
    .await;
    let ran = turns(&d, thread).await;
    assert_eq!(
        ran.iter()
            .map(|(member, state, _)| (*member, state.as_str()))
            .collect::<Vec<_>>(),
        [(researcher, "completed"), (writer, "completed")],
        "one turn each, in mention order, and no extra turn"
    );
    assert!(ran[0].2.is_some() && ran[0].2 == ran[1].2, "one discussion");
    let replies = published(&d, thread).await;
    assert_eq!(
        replies
            .iter()
            .map(|reply| reply.author_principal_id)
            .collect::<Vec<_>>(),
        [researcher, writer]
    );
    let seen = writer_seen.lock().unwrap().clone();
    assert!(
        seen[0]
            .to_string()
            .contains("Researcher notes: three causes"),
        "Writer's request carries Researcher's reply"
    );
    assert_eq!(filed_elsewhere(&d, thread, room).await, 0);
    assert_eq!(researcher_llm.finish().await.unwrap(), 1);
    assert_eq!(writer_llm.finish().await.unwrap(), 1);
}
