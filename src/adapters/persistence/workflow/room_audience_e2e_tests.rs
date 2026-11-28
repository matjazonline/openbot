//! Plan 09 p04 B1 `room_audience_*` on the production engine (gate 09R-P04-D1 r4 D1.3): a room's
//! current person members are its readers, live, for every model call and reader path.
use super::*;
use crate::application::ports::channel::RoomRosterChange;
use crate::entities::access_level::AccessLevel;
use crate::services::test_support::{ScriptedExchange, ScriptedResponse, scripted_scenario};
use crate::use_cases::thread::ThreadReadScope;

/// A person member of the company at `level`, with a unique account.
struct Reader {
    user: Uuid,
    principal: Uuid,
}

async fn reader_at(d: &Deployment, level: AccessLevel) -> Reader {
    let email = format!("reader-{}@example.test", Uuid::new_v4().simple());
    d.p()
        .create_user(
            &format!("reader-{}", Uuid::new_v4().simple()),
            &email,
            "hash",
        )
        .await
        .unwrap();
    let user = d.p().get_by_email(&email).await.unwrap().unwrap().id;
    let principal = crate::adapters::persistence::test_support::insert_root_member(
        d.p().pool(),
        d.fixture.target.company,
        user,
        crate::entities::company_member::CompanyAccessRole::Member,
        level,
    )
    .await;
    Reader {
        user,
        principal: principal.as_uuid(),
    }
}

/// Make the owner a verified account with a verified email identity, as a signed-up owner is, so
/// the owner reads at the owner's level in every reader path these tests compare against.
async fn verify_owner(d: &Deployment) {
    let owner = owner_principal(d).await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1 AND email_verified_at IS NULL")
        .bind(d.fixture.target.actor.user_id())
        .execute(d.p().pool())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE participant_identities SET status = 'verified' \
         WHERE company_id = $1 AND principal_id = $2 AND transport = 'email'",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(owner)
    .execute(d.p().pool())
    .await
    .unwrap();
}

async fn viewer_of(d: &Deployment, user: Uuid) -> crate::entities::user::Viewer {
    crate::entities::user::Viewer {
        user_id: user,
        email: sqlx::query_scalar::<_, String>("SELECT email::text FROM users WHERE id = $1")
            .bind(user)
            .fetch_one(d.p().pool())
            .await
            .unwrap()
            .into(),
        email_verified_at: None,
    }
}

/// `user`'s view of the room thread, as the product reads it.
async fn history_for(
    d: &Deployment,
    user: Uuid,
    room: Uuid,
    thread: Uuid,
) -> AppResult<Vec<crate::entities::message_view::ThreadMessageView>> {
    let scope = ThreadReadScope::new(
        crate::use_cases::thread::InboxReadScope {
            company_id: d.fixture.target.company.as_uuid(),
            target: AddressTarget::Desk(room),
        },
        thread,
    );
    d.threads
        .get_thread_history(&viewer_of(d, user).await, scope)
        .await
}

async fn change_roster(d: &Deployment, room: Uuid, change: RoomRosterChange) {
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        d.fixture.target.company.as_uuid(),
        room,
        change,
    )
    .await
    .unwrap();
}

async fn raise_content(d: &Deployment, run: Uuid, level: AccessLevel) {
    let mut tx = d.p().pool().begin().await.unwrap();
    crate::adapters::persistence::workflow::knowledge::raise_content_level_on(
        &mut tx,
        d.fixture.target.company,
        crate::domain::workflow::RunId::new(run),
        level,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// The access level `message` is stored at.
async fn stamp_of(d: &Deployment, message: Uuid) -> i16 {
    sqlx::query_scalar(
        "SELECT access_level::smallint FROM messages WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(message)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// The run of the thread's (single) turn, once admission has started it.
async fn turn_run(d: &Deployment, thread: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2 AND run_id IS NOT NULL",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// Whether the thread's turn and its run have both ended.
async fn settled(d: &Deployment, thread: Uuid) -> bool {
    d.count(&format!(
        "SELECT count(*) FROM room_turns AS turn LEFT JOIN workflow_runs AS run \
           ON run.company_id = turn.company_id AND run.id = turn.run_id \
         WHERE turn.company_id = $1 AND turn.thread_id = '{thread}' \
           AND turn.state IN ('completed', 'cancelled', 'refused', 'failed') \
           AND (run.id IS NULL OR run.state IN ('succeeded', 'failed', 'cancelled'))"
    ))
    .await
        == 1
}

/// Whether `principal` may see the notice of each of its addressee rows on `message`; empty when
/// the message never addressed them.
async fn notice_visibility(d: &Deployment, message: Uuid, principal: Uuid) -> Vec<bool> {
    sqlx::query_scalar(
        "SELECT room_mention_notification_can_view(addressee.company_id, addressee.id, $3) \
         FROM room_message_addressees AS addressee \
         WHERE addressee.company_id = $1 AND addressee.message_id = $2 AND addressee.principal_id = $3",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(message)
    .bind(principal)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// A held scripted answer: `arrival` fires when the model is asked, `release` lets it answer.
struct Held {
    exchange: ScriptedExchange,
    arrival: tokio::sync::oneshot::Receiver<()>,
    release: tokio::sync::oneshot::Sender<()>,
}

fn held(turn: LlmTurn) -> Held {
    let (arrived, arrival) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let mut response = ScriptedResponse::json_body(turn.into_body(0));
    response.barrier = Some((arrived, released));
    Held {
        exchange: ScriptedExchange::new(|_| Ok(()), response),
        arrival,
        release,
    }
}

/// A product agent with one harmless read tool (`list_company_agents`) answering through `base_url`.
async fn listing_agent(d: &Deployment, slug: &str, base_url: &str) -> Uuid {
    let created = crate::adapters::persistence::test_support::company_agents(d.p())
        .create(
            d.fixture.target.actor,
            d.fixture.target.company,
            AgentWrite {
                name: format!("Agent {slug}"),
                slug: slug.into(),
                provider: Some(SCRIPTED_PROVIDER.into()),
                model: Some(SCRIPTED_MODEL.into()),
                system_prompt: Some("Look things up when asked.".into()),
                tool_bindings: Some(vec![
                    crate::entities::agent_capability::AgentToolBinding::builtin(
                        crate::entities::agent_capability::AgentBuiltinTool::ListCompanyAgents,
                    ),
                ]),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    register_scripted_agent_base_url(created.agent.id, base_url);
    created.agent.id
}

/// A failed attempt's code and the knowledge levels it was judged at.
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct AttemptFailure {
    code: String,
    content: Option<i16>,
    destination: Option<i16>,
}

/// The failure code and knowledge levels each finished attempt of `run` recorded.
async fn attempt_failures(d: &Deployment, run: Uuid) -> Vec<AttemptFailure> {
    sqlx::query_as(
        "SELECT attempt.workflow_failure_code AS code, attempt.knowledge_content_level::smallint AS content, \
           attempt.knowledge_destination_level::smallint AS destination \
         FROM task_attempts AS attempt JOIN background_tasks AS job ON job.id = attempt.task_id \
         JOIN workflow_executions AS execution \
           ON (execution.company_id, execution.id) = (job.company_id, job.workflow_execution_id) \
         WHERE execution.company_id = $1 AND execution.run_id = $2 \
           AND attempt.workflow_failure_code IS NOT NULL",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// D1.3 "addition of a lower-level person after preparation": the turn's first model call (a
/// tool call) is in flight when the run's content rises to L5 and an L2 person joins the room.
/// The step's next model call rechecks the room's live audience (`agent_history::audience_on` in
/// `reserve_on`, now including the roster) and is refused before the provider: the provider sees
/// one request, the attempt records `knowledge.audience_below_content` at content 5 against the
/// room's new audience 2, and nothing by the agent is published in the thread.
#[tokio::test]
async fn room_audience_a_lower_level_member_added_after_preparation_refuses_the_next_call() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let Held {
        exchange,
        arrival,
        release,
    } = held(LlmTurn::tool_call("list_company_agents", json!({})));
    let never = ScriptedExchange::new(
        |_| Ok(()),
        ScriptedResponse::turn(LlmTurn::text(json!({"body": "Leaked"}).to_string()), 1),
    );
    let mut llm = scripted_scenario(vec![exchange, never]).await;
    Box::pin(listing_agent(&d, "looker", &llm.base_url)).await;
    let (agent, owner) = (
        agent_principal(&d, "looker").await,
        owner_principal(&d).await,
    );
    let reader = reader_at(&d, AccessLevel::L2).await;
    let room = open_room(&d, "joined", &[owner, agent]).await;
    let handle = handle_of(&d, agent).await;
    let (thread, _) = ask(&d, room, &[(agent, handle)], "who works here?").await;
    let done = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the model was asked")
            .expect("barrier");
        let run = turn_run(&d, thread).await;
        raise_content(&d, run, AccessLevel::L5).await;
        change_roster(
            &d,
            room,
            RoomRosterChange::Add(crate::entities::transport::PrincipalId::new(
                reader.principal,
            )),
        )
        .await;
        release.send(()).expect("release the tool call");
        done.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let ended = d.run_until("the turn ended", async || {
        done.load(std::sync::atomic::Ordering::SeqCst) && settled(&d, thread).await
    });
    Box::pin(async { tokio::join!(ended, race) }).await;
    assert_eq!(
        llm.observed().len(),
        1,
        "the call after the join never reached the provider"
    );
    let run = turn_run(&d, thread).await;
    assert_eq!(
        attempt_failures(&d, run).await,
        vec![AttemptFailure {
            code: crate::app_error::KNOWLEDGE_AUDIENCE_BELOW_CONTENT.to_string(),
            content: Some(5),
            destination: Some(2),
        }],
        "refused by the per-call recheck against the room's new audience"
    );
    assert!(
        published(&d, thread).await.is_empty(),
        "nothing by the agent reached the thread"
    );
    let ceiling: i16 = sqlx::query_scalar(
        "SELECT knowledge_ceiling::smallint FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        ceiling,
        AccessLevel::MAX.as_i16(),
        "the admission ceiling stays frozen"
    );
}

/// D1.3 publication: a reply prepared and answered at L5 before an L2 person joined is still
/// published (an internal room entry is not a release), stamped with its content level. The
/// member who joined reads it restricted (no body, no attachments) while the owner reads it whole,
/// and the reply's mention of them, resolved against the roster at completion, gives them no
/// viewable notice.
#[tokio::test]
async fn room_audience_a_reply_prepared_before_a_lower_member_joined_is_restricted_to_them() {
    let d = Box::pin(Deployment::new(vec![])).await;
    verify_owner(&d).await;
    let reader = reader_at(&d, AccessLevel::L2).await;
    let reader_handle = handle_of(&d, reader.principal).await;
    let Held {
        exchange,
        arrival,
        release,
    } = held(LlmTurn::text(
        json!({"body": "The L5 plan", "mentions": [reader_handle]}).to_string(),
    ));
    let llm = scripted_scenario(vec![exchange]).await;
    Box::pin(scripted_agent(&d, "planner", &llm.base_url)).await;
    let (agent, owner) = (
        agent_principal(&d, "planner").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "late", &[owner, agent]).await;
    let handle = handle_of(&d, agent).await;
    let (thread, _) = ask(&d, room, &[(agent, handle)], "what is the plan?").await;
    let done = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the model was asked")
            .expect("barrier");
        let run = turn_run(&d, thread).await;
        raise_content(&d, run, AccessLevel::L5).await;
        change_roster(
            &d,
            room,
            RoomRosterChange::Add(crate::entities::transport::PrincipalId::new(
                reader.principal,
            )),
        )
        .await;
        release.send(()).expect("release the answer");
        done.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let ended = d.run_until("the reply was published", async || {
        done.load(std::sync::atomic::Ordering::SeqCst) && settled(&d, thread).await
    });
    Box::pin(async { tokio::join!(ended, race) }).await;
    let replies = published(&d, thread).await;
    assert_eq!(replies.len(), 1, "the prepared reply is published");
    let reply = replies[0].message_id;
    assert_eq!(
        stamp_of(&d, reply).await,
        5,
        "stamped with the content it was written from"
    );
    let theirs = history_for(&d, reader.user, room, thread).await.unwrap();
    let seen = theirs
        .iter()
        .find(|message| message.canonical_id.as_uuid() == reply)
        .expect("the member sees the entry exists");
    assert!(seen.restricted, "{seen:?}");
    assert!(seen.body.is_empty() && seen.attachments.is_empty() && seen.subject.is_empty());
    let owners = history_for(&d, d.fixture.target.actor.user_id(), room, thread)
        .await
        .unwrap();
    let whole = owners
        .iter()
        .find(|message| message.canonical_id.as_uuid() == reply)
        .unwrap();
    assert!(!whole.restricted);
    assert!(whole.body.contains("The L5 plan"), "{}", whole.body);
    let notices = notice_visibility(&d, reply, reader.principal).await;
    assert_eq!(
        notices,
        vec![false],
        "the member who joined mid-run is addressed (resolved at completion) but cannot view the notice"
    );
    assert_eq!(llm.finish().await.unwrap(), 1);
}

/// Control for the D1.3 publication tests, with no member change at all: an owner-only room's
/// turn whose content rose to L1 while its answer was held must publish. A reply into a room thread
/// is an internal entry, never a release to an address (`knowledge_message.sql`'s `in_room`), so
/// the completion's frozen release check (`MessageRecipients::Frozen`) clears it; readers are
/// protected by the reader paths instead. Keep it: it fails if room replies are ever evaluated as
/// email releases again (destination 0, `knowledge.audience_below_content` at the `reply` step).
#[tokio::test]
async fn room_audience_a_reply_above_public_in_an_owner_only_room_is_published() {
    let d = Box::pin(Deployment::new(vec![])).await;
    verify_owner(&d).await;
    let Held {
        exchange,
        arrival,
        release,
    } = held(LlmTurn::text(json!({"body": "Level one"}).to_string()));
    let llm = scripted_scenario(vec![exchange]).await;
    Box::pin(scripted_agent(&d, "plain", &llm.base_url)).await;
    let (agent, owner) = (
        agent_principal(&d, "plain").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "alone", &[owner, agent]).await;
    let handle = handle_of(&d, agent).await;
    let (thread, _) = ask(&d, room, &[(agent, handle)], "anything?").await;
    let done = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the model was asked")
            .expect("barrier");
        raise_content(&d, turn_run(&d, thread).await, AccessLevel::L1).await;
        release.send(()).expect("release the answer");
        done.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let ended = d.run_until("the turn ended", async || {
        done.load(std::sync::atomic::Ordering::SeqCst) && settled(&d, thread).await
    });
    Box::pin(async { tokio::join!(ended, race) }).await;
    let run = turn_run(&d, thread).await;
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT event_kind FROM workflow_run_events WHERE company_id = $1 AND run_id = $2 ORDER BY sequence",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        published(&d, thread).await.len(),
        1,
        "an owner-only room's L1 reply publishes; run events {events:?}"
    );
    assert_eq!(llm.finish().await.unwrap(), 1);
}

/// D1.3 removal after preparation: an L4 member is a reader when the turn is prepared (the
/// admission ceiling is 4). (a) Removed while the model answers: the reply's mention of them no
/// longer resolves, they cannot read the thread, and the running turn's ceiling is not widened.
/// (b) A member removed after a reply that addressed them was published loses the read and the
/// notice.
#[tokio::test]
async fn room_audience_a_member_removed_after_preparation_reads_nothing_and_their_notice_is_withdrawn()
 {
    let d = Box::pin(Deployment::new(vec![])).await;
    let reader = reader_at(&d, AccessLevel::L4).await;
    let reader_handle = handle_of(&d, reader.principal).await;
    let answer = json!({"body": "For you", "mentions": [reader_handle]}).to_string();
    let Held {
        exchange,
        arrival,
        release,
    } = held(LlmTurn::text(answer.clone()));
    let later = ScriptedExchange::new(|_| Ok(()), ScriptedResponse::turn(LlmTurn::text(answer), 0));
    let llm = scripted_scenario(vec![exchange, later]).await;
    Box::pin(scripted_agent(&d, "teller", &llm.base_url)).await;
    let (agent, owner) = (
        agent_principal(&d, "teller").await,
        owner_principal(&d).await,
    );
    let handle = handle_of(&d, agent).await;
    let member = crate::entities::transport::PrincipalId::new(reader.principal);
    // (a) Removed while the prepared turn's model call is in flight.
    let room = open_room(&d, "leaving", &[owner, reader.principal, agent]).await;
    let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "tell them").await;
    let done = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the model was asked")
            .expect("barrier");
        change_roster(&d, room, RoomRosterChange::Remove(member)).await;
        release.send(()).expect("release the answer");
        done.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let ended = d.run_until("the reply was published", async || {
        done.load(std::sync::atomic::Ordering::SeqCst) && settled(&d, thread).await
    });
    Box::pin(async { tokio::join!(ended, race) }).await;
    let run = turn_run(&d, thread).await;
    let ceiling: i16 = sqlx::query_scalar(
        "SELECT knowledge_ceiling::smallint FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(ceiling, 4, "removal never widens a running turn's ceiling");
    let replies = published(&d, thread).await;
    assert_eq!(replies.len(), 1);
    assert!(
        notice_visibility(&d, replies[0].message_id, reader.principal)
            .await
            .is_empty(),
        "a removed member is not addressed"
    );
    assert!(
        history_for(&d, reader.user, room, thread).await.is_err(),
        "a removed member reads nothing"
    );
    // (b) Removed after a reply that addressed them was published.
    let room = open_room(&d, "leaving-later", &[owner, reader.principal, agent]).await;
    let (thread, _) = ask(&d, room, &[(agent, handle)], "tell them again").await;
    Box::pin(d.run_until("the second reply was published", async || {
        settled(&d, thread).await
    }))
    .await;
    let reply = published(&d, thread).await[0].message_id;
    assert_eq!(
        notice_visibility(&d, reply, reader.principal).await,
        vec![true],
        "addressed while a member"
    );
    assert!(history_for(&d, reader.user, room, thread).await.is_ok());
    change_roster(&d, room, RoomRosterChange::Remove(member)).await;
    assert_eq!(
        notice_visibility(&d, reply, reader.principal).await,
        vec![false],
        "the notice is withdrawn with the membership"
    );
    assert!(history_for(&d, reader.user, room, thread).await.is_err());
    let grants: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_members WHERE company_id = $1 AND channel_id = $2 AND principal_id = $3",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .bind(reader.principal)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(grants, 0);
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// Insert an agent-authored room entry at `level` in `thread` carrying one attachment.
async fn over_level_entry(
    d: &Deployment,
    room: Uuid,
    thread: Uuid,
    author: Uuid,
    body: &str,
    filename: &str,
    level: i16,
) -> Uuid {
    let company = d.fixture.target.company.as_uuid();
    let message = Uuid::new_v4();
    let attachments = json!({"version": "1", "items": [{
        "filename": filename,
        "content_type": "application/pdf",
        "sha256_hash": "ab".repeat(32),
        "size_bytes": 4,
        "storage_key": format!("attachments/{}", Uuid::new_v4().simple()),
    }]});
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query(
        "INSERT INTO messages(id,company_id,author_principal_id,subject,clean_text_body,direction,role,\
             correlation_id,content_hash,audience,access_level,content_exact,attachments) \
         VALUES ($1,$2,$3,'Secret',$4,'outbound','agent',$5,decode(repeat('ef',32),'hex'),\
             'external_conversation',$6,true,$7)",
    )
    .bind(message)
    .bind(company)
    .bind(author)
    .bind(body)
    .bind(Uuid::new_v4())
    .bind(level)
    .bind(attachments)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) \
         VALUES ($1, $2, $3, $4, $5, 'conversation')",
    )
    .bind(Uuid::new_v4())
    .bind(company)
    .bind(room)
    .bind(thread)
    .bind(message)
    .execute(&mut *tx)
    .await
    .unwrap();
    crate::adapters::persistence::room_addressing::record_on(
        &mut tx,
        crate::adapters::persistence::room_addressing::AddressingKey {
            company_id: company,
            room_id: room,
            thread_id: thread,
            message_id: message,
        },
        crate::entities::room_addressing::AddressingOrigin::Agent,
        &crate::entities::room_addressing::RoomAddressing {
            source: crate::entities::room_addressing::MentionSource::None,
            addressees: vec![],
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    message
}

/// D1.3 files: an L5 agent entry with an attachment sits in a room thread whose readers include an
/// L2 member. The next turn's model request (admitted at the room's ceiling 2) carries neither the
/// entry's body nor its attachment, though it carries the thread's public question, and the L2
/// member's view of the entry is restricted with its attachments removed.
#[tokio::test]
async fn room_audience_an_over_level_attachment_is_neither_in_the_room_runs_context_nor_delivered_to_the_lower_member()
 {
    let d = Box::pin(Deployment::new(vec![])).await;
    let mut llm = scripted_scenario(vec![ScriptedExchange::new(
        |_| Ok(()),
        ScriptedResponse::turn(LlmTurn::text(json!({"body": "Noted"}).to_string()), 0),
    )])
    .await;
    Box::pin(scripted_agent(&d, "reader-agent", &llm.base_url)).await;
    let placeholder = scripted_scenario(vec![]).await;
    Box::pin(scripted_agent(&d, "scribe", &placeholder.base_url)).await;
    let (agent, scribe, owner) = (
        agent_principal(&d, "reader-agent").await,
        agent_principal(&d, "scribe").await,
        owner_principal(&d).await,
    );
    let reader = reader_at(&d, AccessLevel::L2).await;
    let room = open_room(&d, "files", &[owner, reader.principal, agent, scribe]).await;
    let (thread, _) = ask(&d, room, &[], "kickoff-question-public").await;
    let secret = format!("SECRET-BODY-{}", Uuid::new_v4().simple());
    let filename = format!("secret-plan-{}.pdf", Uuid::new_v4().simple());
    let entry = over_level_entry(&d, room, thread, scribe, &secret, &filename, 5).await;
    let handle = handle_of(&d, agent).await;
    ask_in(
        &d,
        room,
        Some(thread),
        &[(agent, handle)],
        "summarise-the-thread",
    )
    .await;
    Box::pin(d.run_until("the agent answered", async || settled(&d, thread).await)).await;
    let requests = llm.observed();
    assert_eq!(requests.len(), 1);
    let sent = requests[0].to_string();
    assert!(
        sent.contains("summarise-the-thread"),
        "the request carries the thread"
    );
    assert!(!sent.contains(&secret), "the over-level body stayed out");
    assert!(
        !sent.contains(&filename),
        "the over-level attachment stayed out"
    );
    let theirs = history_for(&d, reader.user, room, thread).await.unwrap();
    let seen = theirs
        .iter()
        .find(|message| message.canonical_id.as_uuid() == entry)
        .expect("the entry is listed");
    assert!(seen.restricted);
    assert!(seen.attachments.is_empty() && seen.body.is_empty());
    let owners = history_for(&d, d.fixture.target.actor.user_id(), room, thread)
        .await
        .unwrap();
    let whole = owners
        .iter()
        .find(|message| message.canonical_id.as_uuid() == entry)
        .unwrap();
    assert_eq!(
        whole
            .attachments
            .iter()
            .map(|attachment| attachment.filename.as_str())
            .collect::<Vec<_>>(),
        vec![filename.as_str()],
        "an owner still receives the file"
    );
}

/// How a round lowers the audience while the reply is on its way.
#[derive(Debug, Clone, Copy)]
enum AudienceChange {
    /// An L2 person joins the room.
    Join,
    /// An L5 member is lowered to L2.
    Lower,
}

/// D1.3 `room_audience_competing_`: membership and level changes racing (a) publication and (b)
/// notification creation. Each round raises the run's content to L5 while the answer is held, then
/// lowers the audience at a point of the reply's path (just after the answer, after the proposal,
/// after the decision, after the published message) on its own connection: an L2 person joins, or
/// a member addressed at L5 is lowered to L2. Whatever the interleaving, the reply is stored at L5,
/// every message in the thread above the member's level is restricted in their view, and every
/// notice addressed to them is not viewable. (c) File delivery has no producer from a room turn: no
/// workflow output carries files (the reply contract is `{body, mentions}`, and the only workflow
/// code naming attachments, `application/workflow/jev_assets.rs`, reads them as Jev input); files
/// reach a room only on human or already-stored messages, whose reader path is the one checked by
/// the attachment test above.
#[tokio::test]
async fn room_audience_competing_membership_and_publication_keep_every_message_to_its_readers() {
    const AFTER_ANSWER: &str = "SELECT 1";
    const AFTER_PUBLICATION: &str = "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2 \
           AND message_id IS NOT NULL";
    const ROUNDS: [(AudienceChange, &str); 6] = [
        (AudienceChange::Join, AFTER_ANSWER),
        (
            AudienceChange::Join,
            "SELECT count(*) FROM channel_reply_proposals WHERE company_id = $1 AND run_id = $2",
        ),
        (
            AudienceChange::Join,
            "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2",
        ),
        (AudienceChange::Join, AFTER_PUBLICATION),
        (AudienceChange::Lower, AFTER_ANSWER),
        (AudienceChange::Lower, AFTER_PUBLICATION),
    ];
    let d = Box::pin(Deployment::new(Vec::new())).await;
    verify_owner(&d).await;
    let owner = owner_principal(&d).await;
    let company = d.fixture.target.company.as_uuid();
    let mut readers = Vec::new();
    let mut handles = Vec::new();
    for (change, _) in ROUNDS {
        let level = match change {
            AudienceChange::Join => AccessLevel::L2,
            AudienceChange::Lower => AccessLevel::L5,
        };
        let reader = reader_at(&d, level).await;
        handles.push(handle_of(&d, reader.principal).await);
        readers.push(reader);
    }
    let mut helds = Vec::new();
    let mut exchanges = Vec::new();
    for handle in &handles {
        let Held {
            exchange,
            arrival,
            release,
        } = held(LlmTurn::text(
            json!({"body": "Restricted answer", "mentions": [handle]}).to_string(),
        ));
        exchanges.push(exchange);
        helds.push((arrival, release));
    }
    let llm = scripted_scenario(exchanges).await;
    Box::pin(scripted_agent(&d, "racer", &llm.base_url)).await;
    let agent = agent_principal(&d, "racer").await;
    let handle = handle_of(&d, agent).await;
    let mut outcomes = Vec::new();
    for (round, (((change, milestone), (arrival, release)), reader)) in
        ROUNDS.into_iter().zip(helds).zip(&readers).enumerate()
    {
        let members = match change {
            AudienceChange::Join => vec![owner, agent],
            AudienceChange::Lower => vec![owner, agent, reader.principal],
        };
        let room = open_room(&d, &format!("race{round}"), &members).await;
        let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "go").await;
        let changed = std::sync::atomic::AtomicBool::new(false);
        let race = async {
            tokio::time::timeout(Duration::from_secs(20), arrival)
                .await
                .expect("the model was asked")
                .expect("barrier");
            let run = turn_run(&d, thread).await;
            raise_content(&d, run, AccessLevel::L5).await;
            release.send(()).expect("release the model answer");
            let reached = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let count: i64 = sqlx::query_scalar(milestone)
                        .bind(company)
                        .bind(run)
                        .fetch_one(d.p().pool())
                        .await
                        .unwrap_or(1);
                    if count > 0 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await;
            assert!(reached.is_ok(), "round {round}: the milestone was reached");
            match change {
                AudienceChange::Join => {
                    change_roster(
                        &d,
                        room,
                        RoomRosterChange::Add(crate::entities::transport::PrincipalId::new(
                            reader.principal,
                        )),
                    )
                    .await;
                }
                AudienceChange::Lower => {
                    use crate::use_cases::company_invite::CompanyInvitePersistence;
                    d.p()
                        .set_member_access_level(
                            crate::use_cases::company_invite::MemberLevelChange {
                                actor_id: d.fixture.target.actor.user_id(),
                                company_id: company,
                                member_user_id: reader.user,
                                access_level: AccessLevel::L2,
                            },
                        )
                        .await
                        .unwrap()
                        .expect("the member was lowered");
                }
            }
            changed.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let ended = d.run_until("the round settled", async || {
            changed.load(std::sync::atomic::Ordering::SeqCst) && settled(&d, thread).await
        });
        Box::pin(async { tokio::join!(ended, race) }).await;
        // The per-message visibility rule, for every entry the member can list.
        let theirs = history_for(&d, reader.user, room, thread).await.unwrap();
        for message in &theirs {
            assert_eq!(
                message.restricted,
                message.access_level.as_i16() > 2,
                "round {round}: {message:?}"
            );
        }
        let replies = published(&d, thread).await;
        let mut addressed = Vec::new();
        for reply in &replies {
            assert_eq!(
                stamp_of(&d, reply.message_id).await,
                5,
                "round {round}: the reply keeps its content's level"
            );
            let visible = notice_visibility(&d, reply.message_id, reader.principal).await;
            assert!(
                visible.iter().all(|visible| !visible),
                "round {round}: no viewable notice"
            );
            addressed.extend(visible);
        }
        outcomes.push((round, replies.len(), addressed.len()));
    }
    eprintln!("room audience race outcomes (round, published, notices addressed): {outcomes:?}");
    assert_eq!(llm.finish().await.unwrap(), ROUNDS.len());
}

/// D1.3 removal of a member who had taken part: an L2 member who is a party to one room thread is
/// removed from the room. A later turn in that thread is still prepared for them (the thread's
/// parties stay in the audience: the union errs low), while a turn in a thread they never joined is
/// prepared for the remaining roster only. Declared stand-in: the party row is written as the
/// ingress writes it for a poster (`thread_principals`, role `participant`), not by a posting
/// member's own message.
#[tokio::test]
async fn room_audience_a_removed_member_who_took_part_keeps_lowering_that_threads_audience() {
    let d = Box::pin(Deployment::new(vec![])).await;
    verify_owner(&d).await;
    let reply = || {
        ScriptedExchange::new(
            |_| Ok(()),
            ScriptedResponse::turn(LlmTurn::text(json!({"body": "Noted"}).to_string()), 0),
        )
    };
    let llm = scripted_scenario(vec![reply(), reply(), reply(), reply()]).await;
    Box::pin(scripted_agent(&d, "keeper", &llm.base_url)).await;
    let (agent, owner) = (
        agent_principal(&d, "keeper").await,
        owner_principal(&d).await,
    );
    let handle = handle_of(&d, agent).await;
    let reader = reader_at(&d, AccessLevel::L2).await;
    let room = open_room(&d, "parties", &[owner, reader.principal, agent]).await;
    let (joined, _) = ask(&d, room, &[(agent, handle.clone())], "first").await;
    let (other, _) = ask(&d, room, &[(agent, handle.clone())], "second").await;
    Box::pin(d.run_until("both first turns settled", async || {
        settled(&d, joined).await && settled(&d, other).await
    }))
    .await;
    sqlx::query(
        "INSERT INTO thread_principals (company_id, channel_id, thread_id, principal_id, role) \
         VALUES ($1, $2, $3, $4, 'participant') ON CONFLICT DO NOTHING",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .bind(joined)
    .bind(reader.principal)
    .execute(d.p().pool())
    .await
    .unwrap();
    change_roster(
        &d,
        room,
        RoomRosterChange::Remove(crate::entities::transport::PrincipalId::new(
            reader.principal,
        )),
    )
    .await;
    ask_in(&d, room, Some(joined), &[(agent, handle.clone())], "again").await;
    ask_in(&d, room, Some(other), &[(agent, handle)], "again").await;
    let ceilings = async |thread: Uuid| -> Vec<i16> {
        sqlx::query_scalar(
            "SELECT run.knowledge_ceiling::smallint FROM room_turns AS turn \
             JOIN workflow_runs AS run ON run.company_id = turn.company_id AND run.id = turn.run_id \
             WHERE turn.company_id = $1 AND turn.thread_id = $2 ORDER BY turn.sequence",
        )
        .bind(d.fixture.target.company.as_uuid())
        .bind(thread)
        .fetch_all(d.p().pool())
        .await
        .unwrap()
    };
    Box::pin(d.run_until("both later turns settled", async || {
        d.count(&format!(
            "SELECT count(*) FROM room_turns AS turn JOIN workflow_runs AS run \
               ON run.company_id = turn.company_id AND run.id = turn.run_id \
             WHERE turn.company_id = $1 AND turn.thread_id IN ('{joined}', '{other}') \
               AND turn.state IN ('completed', 'cancelled', 'refused', 'failed') \
               AND run.state IN ('succeeded', 'failed', 'cancelled')"
        ))
        .await
            == 4
    }))
    .await;
    assert_eq!(
        ceilings(joined).await,
        vec![2, 2],
        "the removed party still lowers the thread they took part in"
    );
    let rest = ceilings(other).await;
    assert_eq!(rest[0], 2, "a member lowers every room thread");
    assert!(
        rest[1] > 2,
        "a thread they never took part in is prepared for the remaining roster: {rest:?}"
    );
    assert_eq!(llm.finish().await.unwrap(), 4);
}
