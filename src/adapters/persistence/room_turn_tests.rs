//! Plan 09 p03 B1 against PostgreSQL: member bindings (`room_binding_`), turn admission
//! (`room_admission_`), order and fairness (`room_turn_order_`, `room_turn_enqueue_competing_`),
//! recovery (`room_turn_recovery_`), the agent slot (`room_turn_busy_`), publication and its
//! successors (`room_origin_`), and retirement (`room_retirement_`), per gate 09R-P03-D1 r1–r5;
//! B2's deadline sweep and closing (`room_discussion_limits_`) and pause/resume (`room_pause_`,
//! `room_pause_competing_`), per D1.11–D1.12.
use super::*;
use crate::application::workflow::message_admission::{MessageAdmissions, MessageIntentWorkerId};
use crate::application::workflow::room_turns::{RoomTurnPass, RoomTurns};
use crate::application::workflow::{
    RelatedAssociation, WorkflowAuthorization, WorkflowOperation, WorkflowService,
};
use crate::entities::address::AddressTarget;
use crate::entities::message::CanonicalMessageId;
use crate::entities::room_addressing::MentionSpan;
use crate::use_cases::thread::{CanonicalMessageIngress, InboundIngestResult, IngressOrigin};

/// Admission authorizes in persistence (`authorize_association_on` under the admission locks);
/// the service-level preflight is the infra's concern.
struct Preflight;
#[async_trait::async_trait]
impl WorkflowAuthorization for Preflight {
    async fn authorize(
        &self,
        _: CompanyId,
        _: WorkflowActor,
        _: RelatedAssociation,
        _: WorkflowOperation,
    ) -> AppResult<()> {
        Ok(())
    }
}

type Admission = WorkflowService<
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    Preflight,
>;

/// The room pass and the intent worker claim across companies, as production does, so each test
/// owns its database.
async fn isolated() -> Option<(
    crate::adapters::persistence::test_support::OwnDatabase,
    Departments,
)> {
    let database = own_database().await?;
    let departments = Departments::on(database.pool.clone()).await;
    Some((database, departments))
}

fn admission(f: &Departments) -> Admission {
    let p = f.persistence.clone();
    WorkflowService::new(p.clone(), p.clone(), p.clone(), p, Preflight)
}

fn rooms(f: &Departments) -> RoomTurns<PostgresPersistence, Admission> {
    RoomTurns::new(f.persistence.clone(), admission(f))
}

/// Settle every pending message intent through the real admission worker's steps.
async fn settle_intents(f: &Departments) {
    let admissions =
        MessageAdmissions::new(f.persistence.clone(), admission(f), f.persistence.clone());
    let worker = MessageIntentWorkerId(Uuid::new_v4());
    for _ in 0..8 {
        let claimed = admissions.claim(worker, 32).await.expect("claim intents");
        if claimed.is_empty() {
            return;
        }
        for intent in claimed {
            admissions.process(intent).await.expect("process an intent");
        }
    }
    panic!("message intents did not settle");
}

/// The principal's primary handle, creating one for a fixture principal that has none.
async fn handle(f: &Departments, principal: PrincipalId) -> String {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id = $1 AND principal_id = $2 AND is_primary",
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

/// A product write into a room by `user`, mentioning `mentioned` with structured spans.
async fn ask(
    f: &Departments,
    room: Uuid,
    user: Uuid,
    mentioned: &[PrincipalId],
    thread: Option<Uuid>,
) -> (Uuid, CanonicalMessageId) {
    let mut body = String::new();
    let mut spans = Vec::new();
    for principal in mentioned {
        let text = format!("@{}", handle(f, *principal).await);
        spans.push(MentionSpan {
            start: body.len(),
            end: body.len() + text.len(),
            principal: *principal,
        });
        body.push_str(&text);
        body.push(' ');
    }
    body.push_str("what do you think?");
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
    .with_subject("Room question")
    .with_mentions(spans);
    if let Some(thread) = thread {
        ingress = ingress.with_target_thread(thread);
    }
    let result: InboundIngestResult = crate::adapters::persistence::test_support::thread_use_cases(
        &f.persistence,
        "example.test",
    )
    .ingest_canonical(ingress)
    .await
    .expect("the ingest succeeds");
    assert!(result.accepted, "{:?}", result.rejection);
    let message = result.inbound_message.expect("a stored message");
    (message.thread_id, message.canonical_id)
}

#[derive(Debug, sqlx::FromRow)]
struct Turn {
    id: Uuid,
    member_principal_id: Uuid,
    sequence: Option<i64>,
    state: String,
    reason: Option<String>,
    run_id: Option<Uuid>,
    discussion_id: Option<Uuid>,
}

async fn turns(f: &Departments, thread: Uuid) -> Vec<Turn> {
    sqlx::query_as(
        "SELECT id, member_principal_id, sequence, state, reason, run_id, discussion_id FROM room_turns \
         WHERE company_id = $1 AND thread_id = $2 ORDER BY sequence NULLS LAST, created_at, id",
    )
    .bind(f.company)
    .bind(thread)
    .fetch_all(f.pool())
    .await
    .unwrap()
}

/// `(binding, run_as, active)` of the agent's member binding in the room.
async fn member_binding(
    f: &Departments,
    room: Uuid,
    agent: PrincipalId,
) -> Option<(Uuid, Uuid, bool)> {
    sqlx::query_as(
        "SELECT binding.id, configuration.run_as_user_id, binding.active FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id = binding.company_id \
           AND configuration.binding_id = binding.id AND configuration.revision = binding.configuration_revision \
         WHERE binding.company_id = $1 AND binding.channel_id = $2 AND binding.member_principal_id = $3",
    )
    .bind(f.company)
    .bind(room)
    .bind(agent.as_uuid())
    .fetch_optional(f.pool())
    .await
    .unwrap()
}

async fn second_agent(f: &Departments, slug: &str) -> PrincipalId {
    company_agent(&f.persistence, f.company, f.owner, slug).await
}

// ---- room_binding_ ----------------------------------------------------------------------------

#[tokio::test]
async fn room_binding_roster_add_provisions_a_mentioned_member_binding_and_response() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let lounge = room(
        &f,
        "binding",
        f.root_id().await,
        &[f.member_principal, f.agent_principal],
    )
    .await;
    let (binding, run_as, active) = member_binding(&f, lounge.id, f.agent_principal)
        .await
        .expect("the agent's member binding");
    assert!(active);
    assert_eq!(
        run_as, f.owner,
        "the first member binding runs as its requester"
    );
    let trigger: String = sqlx::query_scalar(
        "SELECT configuration.message_trigger FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id = binding.company_id \
           AND configuration.binding_id = binding.id AND configuration.revision = binding.configuration_revision \
         WHERE binding.id = $1",
    )
    .bind(binding)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(trigger, "mentioned");
    let selected: (Uuid, serde_json::Value) = sqlx::query_as(
        "SELECT binding_id, contract FROM channel_reply_settings \
         WHERE company_id = $1 AND channel_id = $2 AND member_principal_id = $3",
    )
    .bind(f.company)
    .bind(lounge.id)
    .bind(f.agent_principal.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(selected.0, binding);
    assert_eq!(selected.1["recipients"], json!("/input/mentions"));
    // A person member gets no binding.
    assert!(
        member_binding(&f, lounge.id, f.member_principal)
            .await
            .is_none()
    );
}

// ---- room_admission_ ---------------------------------------------------------------------------

#[tokio::test]
async fn room_admission_addressed_agent_gets_one_turn_admitted_as_the_room_actor() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let other = second_agent(&f, "second").await;
    let lounge = room(
        &f,
        "admission",
        f.root_id().await,
        &[f.member_principal, f.agent_principal, other],
    )
    .await;
    let (thread, message) = ask(&f, lounge.id, f.owner, &[f.agent_principal], None).await;
    let queued = turns(&f, thread).await;
    assert_eq!(
        queued.len(),
        1,
        "only the addressed agent gets a turn: {queued:?}"
    );
    assert_eq!(queued[0].member_principal_id, f.agent_principal.as_uuid());
    assert_eq!(
        (queued[0].state.as_str(), queued[0].sequence),
        ("queued", Some(1))
    );
    let actor: Uuid = sqlx::query_scalar(
        "SELECT actor_user_id FROM room_discussions WHERE company_id = $1 AND id = $2 AND state = 'open'",
    )
    .bind(f.company)
    .bind(queued[0].discussion_id.unwrap())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(actor, f.owner);

    // The turn waits for its message's intent, which admits nothing for a room.
    assert!(!rooms(&f).pass(MessageIntentWorkerId(Uuid::new_v4())).await);
    assert_eq!(turns(&f, thread).await[0].state, "queued");
    settle_intents(&f).await;
    rooms(&f).pass(MessageIntentWorkerId(Uuid::new_v4())).await;
    let admitted = turns(&f, thread).await;
    assert_eq!(admitted[0].state, "active", "{admitted:?}");
    let run = admitted[0].run_id.expect("the turn's run");
    let (actor, trigger, owner_kind): (Uuid, Uuid, String) = sqlx::query_as(
        "SELECT run.actor_id, run.trigger_id, owner.owner_kind FROM workflow_runs AS run \
         JOIN channel_reply_runs AS owner ON owner.company_id = run.company_id AND owner.run_id = run.id \
         WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(f.company)
    .bind(run)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!((actor, owner_kind.as_str()), (f.owner, "room_turn"));
    let intent: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_message_intents WHERE company_id = $1 AND message_id = $2",
    )
    .bind(f.company)
    .bind(message.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(trigger, intent);
    let proven: bool = sqlx::query_scalar(
        "SELECT thread_input_proven FROM workflow_agent_sessions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company)
    .bind(run)
    .fetch_optional(f.pool())
    .await
    .unwrap()
    .unwrap_or(false);
    assert!(proven, "the turn's run input is exactly the message input");
}

fn worker() -> MessageIntentWorkerId {
    MessageIntentWorkerId(Uuid::new_v4())
}

async fn remove(f: &Departments, room: Uuid, principal: PrincipalId) {
    channels(f)
        .change_room_roster(
            f.owner,
            f.company,
            room,
            RoomRosterChange::Remove(principal),
        )
        .await
        .expect("the owner removes a member");
}

async fn run_state(f: &Departments, run: Uuid) -> String {
    sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
        .bind(f.company)
        .bind(run)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

/// A room with the owner, the plain member and two agents.
async fn duo(f: &Departments, slug: &str) -> (Uuid, PrincipalId, PrincipalId) {
    let other = second_agent(f, &format!("{slug}-b")).await;
    let lounge = room(
        f,
        slug,
        f.root_id().await,
        &[f.member_principal, f.agent_principal, other],
    )
    .await;
    (lounge.id, f.agent_principal, other)
}

// ---- room_turn_order_ ---------------------------------------------------------------------------

#[tokio::test]
async fn room_turn_order_one_slot_per_thread_in_addressee_order() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "order").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first, second], None).await;
    let queued = turns(&f, thread).await;
    assert_eq!(
        queued
            .iter()
            .map(|turn| (turn.member_principal_id, turn.sequence))
            .collect::<Vec<_>>(),
        vec![(first.as_uuid(), Some(1)), (second.as_uuid(), Some(2))]
    );
    assert_eq!(queued[0].discussion_id, queued[1].discussion_id);
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    rooms(&f).pass(worker()).await;
    let admitted = turns(&f, thread).await;
    assert_eq!(
        (admitted[0].state.as_str(), admitted[1].state.as_str()),
        ("active", "queued")
    );
    // The first turn's run ending frees the slot for the second, never before.
    let first_run = admitted[0].run_id.unwrap();
    let mut tx = f.pool().begin().await.unwrap();
    crate::adapters::persistence::workflow::room_turns::cancel_for_archive_on(
        &mut tx,
        CompanyId::new(f.company),
        crate::domain::workflow::RunId::new(first_run),
        WorkflowActor::authenticated(f.owner).unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let settled = turns(&f, thread).await;
    assert_eq!(
        (settled[0].state.as_str(), settled[0].reason.as_deref()),
        ("cancelled", Some("room.run_cancelled"))
    );
    rooms(&f).pass(worker()).await;
    let next = turns(&f, thread).await;
    assert_eq!(next[1].state, "active");
    assert_ne!(next[1].run_id, Some(first_run));
}

#[tokio::test]
async fn room_turn_order_a_paused_thread_and_an_unbound_agent_refuse_visibly() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "refusals").await;
    // The second agent's member binding is gone: its turn is refused at enqueue, the first queues.
    sqlx::query(
        "UPDATE workflow_bindings SET active = false, activated_at = NULL, state_revision = state_revision + 1 \
         WHERE company_id = $1 AND channel_id = $2 AND member_principal_id = $3",
    )
    .bind(f.company)
    .bind(lounge)
    .bind(second.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let (thread, _) = ask(&f, lounge, f.owner, &[first, second], None).await;
    let queued = turns(&f, thread).await;
    assert_eq!(queued.len(), 2);
    assert_eq!(
        (queued[0].state.as_str(), queued[0].sequence),
        ("queued", Some(1))
    );
    assert_eq!(
        (
            queued[1].state.as_str(),
            queued[1].reason.as_deref(),
            queued[1].sequence
        ),
        ("refused", Some("room.unavailable"), None)
    );
    // A paused thread refuses new turns as `room.paused`.
    sqlx::query(
        "UPDATE room_threads SET paused = true, paused_by = $2, paused_at = clock_timestamp(), \
           pause_revision = pause_revision + 1 WHERE company_id = $1 AND thread_id = $3",
    )
    .bind(f.company)
    .bind(f.owner)
    .bind(thread)
    .execute(f.pool())
    .await
    .unwrap();
    ask(&f, lounge, f.owner, &[first], Some(thread)).await;
    let all = turns(&f, thread).await;
    assert_eq!(all.len(), 3);
    assert!(
        all.iter()
            .any(|turn| turn.reason.as_deref() == Some("room.paused"))
    );
}

// ---- room_turn_busy_ ----------------------------------------------------------------------------

#[tokio::test]
async fn room_turn_busy_refuses_a_whole_batch_past_the_pending_cap() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "busy").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    // 62 more queued turns from one agent: 63 pending, then a batch of two would pass 64.
    for index in 0..62 {
        if index % 30 == 0 {
            // The hourly ping-pong guard counts recent messages; the cap under test is the queue's.
            sqlx::query(
                "UPDATE thread_messages SET created_at = created_at - interval '2 hours' WHERE thread_id = $1",
            )
            .bind(thread)
            .execute(f.pool())
            .await
            .unwrap();
        }
        ask(&f, lounge, f.owner, &[first], Some(thread)).await;
    }
    let before = turns(&f, thread).await;
    assert_eq!(
        before.iter().filter(|turn| turn.state == "queued").count(),
        63
    );
    ask(&f, lounge, f.owner, &[first, second], Some(thread)).await;
    let after = turns(&f, thread).await;
    let busy: Vec<_> = after
        .iter()
        .filter(|turn| turn.reason.as_deref() == Some("room.busy"))
        .collect();
    assert_eq!(busy.len(), 2, "the whole batch is refused");
    assert!(
        busy.iter()
            .all(|turn| turn.state == "refused" && turn.sequence.is_none())
    );
    // One more single turn still fits.
    ask(&f, lounge, f.owner, &[second], Some(thread)).await;
    assert_eq!(
        turns(&f, thread)
            .await
            .iter()
            .filter(|turn| turn.state == "queued")
            .count(),
        64
    );
}

// ---- room_turn_recovery_ ------------------------------------------------------------------------

#[tokio::test]
async fn room_turn_recovery_lost_claims_are_reclaimed_then_fail_visibly() {
    use crate::application::workflow::room_turns::RoomTurnQueue;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "recovery").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first, second], None).await;
    settle_intents(&f).await;
    // A worker claims and dies: its lease lapses and another worker reclaims the same head.
    let claimed = f.persistence.claim_turns(worker(), 8).await.unwrap();
    assert_eq!(claimed.len(), 1, "one head per thread");
    let expire = "UPDATE room_turns SET lease_expires_at = clock_timestamp() - interval '1 second' \
                  WHERE company_id = $1 AND thread_id = $2 AND state = 'queued' AND worker_id IS NOT NULL";
    for attempt in 2..=5 {
        sqlx::query(expire)
            .bind(f.company)
            .bind(thread)
            .execute(f.pool())
            .await
            .unwrap();
        let again = f.persistence.claim_turns(worker(), 8).await.unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].claim.turn, claimed[0].claim.turn);
        assert_eq!(again[0].attempts, attempt);
        // The stale claim's fence no longer holds.
        assert!(
            !f.persistence
                .settle_turn(claimed[0].claim, false, "room.no_reply")
                .await
                .unwrap()
        );
    }
    sqlx::query(expire)
        .bind(f.company)
        .bind(thread)
        .execute(f.pool())
        .await
        .unwrap();
    // The fifth lapse ends the turn visibly and frees the thread for the next agent.
    let next = f.persistence.claim_turns(worker(), 8).await.unwrap();
    let ended = turns(&f, thread).await;
    assert_eq!(
        (ended[0].state.as_str(), ended[0].reason.as_deref()),
        ("failed", Some("room.admission_failed"))
    );
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].claim.turn, ended[1].id);
}

#[tokio::test]
async fn room_turn_recovery_failed_intent_settles_and_the_next_turn_runs() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "failed-intent").await;
    let (thread, first_message) = ask(&f, lounge, f.owner, &[first], None).await;
    ask(&f, lounge, f.owner, &[second], Some(thread)).await;
    sqlx::query(
        "UPDATE workflow_message_intents SET state = 'failed', attempts = 5 \
         WHERE company_id = $1 AND message_id = $2",
    )
    .bind(f.company)
    .bind(first_message.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    rooms(&f).pass(worker()).await;
    let settled = turns(&f, thread).await;
    assert_eq!(
        (
            settled[0].state.as_str(),
            settled[0].reason.as_deref(),
            settled[0].run_id
        ),
        ("failed", Some("room.intent_failed"), None)
    );
    assert_eq!(settled[1].state, "active");
}

// ---- room_turn_wait_ ----------------------------------------------------------------------------

#[tokio::test]
async fn room_turn_wait_a_matched_intent_admits_no_turn() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, _) = duo(&f, "matched").await;
    // Any run serves as the consuming wait's run; the turn only reads the intent's outcome.
    let (earlier, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let run = turns(&f, earlier).await[0].run_id.expect("a run");
    let (thread, message) = ask(&f, lounge, f.owner, &[first], None).await;
    sqlx::query(
        "UPDATE workflow_message_intents SET state = 'done', outcome = 'matched', matched_run_id = $3 \
         WHERE company_id = $1 AND message_id = $2",
    )
    .bind(f.company)
    .bind(message.as_uuid())
    .bind(run)
    .execute(f.pool())
    .await
    .unwrap();
    rooms(&f).pass(worker()).await;
    let settled = turns(&f, thread).await;
    assert_eq!(
        (
            settled[0].state.as_str(),
            settled[0].reason.as_deref(),
            settled[0].run_id
        ),
        ("refused", Some("room.wait_answered"), None)
    );
}

// ---- room_turn_competing_ -----------------------------------------------------------------------

#[tokio::test]
async fn room_turn_competing_workers_admit_each_turn_once() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "competing").await;
    let mut threads = Vec::new();
    for _ in 0..4 {
        threads.push(ask(&f, lounge, f.owner, &[first, second], None).await.0);
    }
    settle_intents(&f).await;
    let passes: Vec<_> = (0..4)
        .map(|_| {
            let turns = rooms(&f);
            tokio::spawn(async move { turns.pass(worker()).await })
        })
        .collect();
    for pass in passes {
        pass.await.unwrap();
    }
    for thread in threads {
        let state = turns(&f, thread).await;
        assert_eq!(
            state.iter().filter(|turn| turn.state == "active").count(),
            1,
            "one slot per thread: {state:?}"
        );
        assert_eq!(state[0].state, "active", "the head runs first");
    }
    let runs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM channel_reply_runs WHERE company_id = $1 AND owner_kind = 'room_turn'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(runs, 4, "each admitted turn owns exactly one run");
}

#[tokio::test]
async fn room_turn_enqueue_competing_messages_get_consecutive_sequences() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "enqueue").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    let f = Arc::new(f);
    let writers: Vec<_> = (0..6)
        .map(|index| {
            let f = f.clone();
            let mentioned = if index % 2 == 0 {
                vec![first, second]
            } else {
                vec![second]
            };
            tokio::spawn(async move { ask(&f, lounge, f.owner, &mentioned, Some(thread)).await })
        })
        .collect();
    for writer in writers {
        writer.await.unwrap();
    }
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_threads WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(f.company)
    .bind(thread)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(rows, 1);
    let sequences: Vec<i64> = turns(&f, thread)
        .await
        .into_iter()
        .filter_map(|turn| turn.sequence)
        .collect();
    assert_eq!(sequences, (1..=10).collect::<Vec<_>>());
}

// ---- room_retirement_ ---------------------------------------------------------------------------

#[tokio::test]
async fn room_retirement_member_removal_cancels_turns_and_disables_the_binding() {
    use crate::application::workflow::room_turns::RoomTurnQueue;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "retire").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first, second], None).await;
    ask(&f, lounge, f.owner, &[first], Some(thread)).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let active_run = turns(&f, thread).await[0].run_id.unwrap();
    // Raw roster deletion (as a demotion would): the active turn is `cancelling` and still holds
    // the slot until its run is cancelled; the queued one is cancelled outright.
    sqlx::query(
        "DELETE FROM room_members WHERE company_id = $1 AND channel_id = $2 AND principal_id = $3",
    )
    .bind(f.company)
    .bind(lounge)
    .bind(first.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let after = turns(&f, thread).await;
    let first_turns: Vec<_> = after
        .iter()
        .filter(|turn| turn.member_principal_id == first.as_uuid())
        .collect();
    assert_eq!(
        (
            first_turns[0].state.as_str(),
            first_turns[0].reason.as_deref()
        ),
        ("cancelling", Some("room.member_removed"))
    );
    assert_eq!(
        (
            first_turns[1].state.as_str(),
            first_turns[1].reason.as_deref()
        ),
        ("cancelled", Some("room.member_removed"))
    );
    assert_eq!(
        member_binding(&f, lounge, first)
            .await
            .map(|binding| binding.2),
        Some(false)
    );
    assert!(
        f.persistence
            .claim_turns(worker(), 8)
            .await
            .unwrap()
            .is_empty(),
        "cancelling holds the slot"
    );
    // The room pass cancels the run, which frees the slot for the second agent.
    rooms(&f).pass(worker()).await;
    assert_eq!(run_state(&f, active_run).await, "cancelled");
    let settled = turns(&f, thread).await;
    assert!(
        settled
            .iter()
            .filter(|turn| turn.member_principal_id == first.as_uuid())
            .all(|turn| turn.state == "cancelled")
    );
    rooms(&f).pass(worker()).await;
    assert!(
        turns(&f, thread)
            .await
            .iter()
            .any(|turn| turn.member_principal_id == second.as_uuid() && turn.state == "active")
    );
}

#[tokio::test]
async fn room_retirement_removal_use_case_reaps_the_run_and_rejoin_revives_nothing() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, _) = duo(&f, "reap").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let run = turns(&f, thread).await[0].run_id.unwrap();
    remove(&f, lounge, first).await;
    assert_eq!(
        run_state(&f, run).await,
        "cancelled",
        "the removal reaps its run at once"
    );
    assert_eq!(turns(&f, thread).await[0].state, "cancelled");
    // Rejoining reactivates the binding with a new revision; the old turn stays cancelled.
    channels(&f)
        .change_room_roster(f.owner, f.company, lounge, RoomRosterChange::Add(first))
        .await
        .unwrap();
    assert_eq!(
        member_binding(&f, lounge, first)
            .await
            .map(|binding| binding.2),
        Some(true)
    );
    assert_eq!(turns(&f, thread).await[0].state, "cancelled");
    ask(&f, lounge, f.owner, &[first], Some(thread)).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    assert!(
        turns(&f, thread)
            .await
            .iter()
            .any(|turn| turn.state == "active")
    );
}

#[tokio::test]
async fn room_retirement_initiator_removal_stops_the_discussion() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "initiator").await;
    let (thread, _) = ask(&f, lounge, f.member, &[first, second], None).await;
    remove(&f, lounge, f.member_principal).await;
    let after = turns(&f, thread).await;
    assert!(after.iter().all(|turn| turn.state == "cancelled"
        && turn.reason.as_deref() == Some("room.initiator_removed")));
    let state: (String, Option<String>) = sqlx::query_as(
        "SELECT state, stop_reason FROM room_discussions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(after[0].discussion_id.unwrap())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        state,
        ("cancelled".into(), Some("room.initiator_removed".into()))
    );
}

// ---- room_binding_actor_ (F7) -------------------------------------------------------------------

#[tokio::test]
async fn room_binding_actor_is_inherited_and_chosen_only_under_the_run_as_rule() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let lounge = room(
        &f,
        "actor",
        f.root_id().await,
        &[f.member_principal, f.agent_principal],
    )
    .await;
    // A non-owner manager adds a second agent: it inherits the owner's actor.
    let other = second_agent(&f, "actor-b").await;
    channels(&f)
        .change_room_roster(f.admin, f.company, lounge.id, RoomRosterChange::Add(other))
        .await
        .expect("a unit manager adds an agent");
    assert_eq!(
        member_binding(&f, lounge.id, other).await.map(|b| b.1),
        Some(f.owner)
    );
    // Queued work from before an actor change ends; it never runs as the new actor.
    let (thread, _) = ask(&f, lounge.id, f.owner, &[f.agent_principal], None).await;
    settle_intents(&f).await;
    // A non-owner may not name somebody else.
    let refused = channels(&f)
        .set_room_agent_actor(f.admin, f.company, lounge.id, f.member)
        .await
        .unwrap_err();
    assert!(matches!(refused, AppError::BadRequest(_)), "{refused:?}");
    let revision_before = revision(&f, lounge.id).await;
    channels(&f)
        .set_room_agent_actor(f.owner, f.company, lounge.id, f.admin)
        .await
        .expect("the owner names a manager");
    assert!(revision(&f, lounge.id).await > revision_before);
    for agent in [f.agent_principal, other] {
        let (binding, run_as, active) = member_binding(&f, lounge.id, agent).await.unwrap();
        assert_eq!((run_as, active), (f.admin, true));
        let follows: bool = sqlx::query_scalar(
            "SELECT settings.binding_revision = binding.configuration_revision FROM channel_reply_settings AS settings \
             JOIN workflow_bindings AS binding ON binding.company_id = settings.company_id AND binding.id = settings.binding_id \
             WHERE settings.company_id = $1 AND binding.id = $2",
        )
        .bind(f.company)
        .bind(binding)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert!(follows, "the response selection follows the new revision");
    }
    rooms(&f).pass(worker()).await;
    let ended = turns(&f, thread).await;
    assert_eq!(
        (
            ended[0].state.as_str(),
            ended[0].reason.as_deref(),
            ended[0].run_id
        ),
        ("refused", Some("room.stale_binding"), None)
    );
    // The actor must also use the room (D1.4): not yet a member, its turns are refused.
    let (thread, _) = ask(&f, lounge.id, f.owner, &[f.agent_principal], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let refused = turns(&f, thread).await;
    assert_eq!(
        (refused[0].state.as_str(), refused[0].reason.as_deref()),
        ("refused", Some("room.actor_unauthorized"))
    );
    // As a member, new work runs as the new actor.
    let admin_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(f.company)
            .bind(f.admin)
            .fetch_one(f.pool())
            .await
            .unwrap();
    channels(&f)
        .change_room_roster(
            f.owner,
            f.company,
            lounge.id,
            RoomRosterChange::Add(PrincipalId::new(admin_principal)),
        )
        .await
        .unwrap();
    let (thread, _) = ask(&f, lounge.id, f.owner, &[f.agent_principal], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let run = turns(&f, thread).await[0].run_id.expect("admitted");
    let actor: Uuid = sqlx::query_scalar("SELECT actor_id FROM workflow_runs WHERE id = $1")
        .bind(run)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(actor, f.admin);
    // A member actor who stops managing the room's unit loses it too (D1.4, B1-R1-F4).
    sqlx::query(
        "DELETE FROM department_roles WHERE company_id = $1 AND principal_id = $2 AND role = 'admin'",
    )
    .bind(f.company)
    .bind(admin_principal)
    .execute(f.pool())
    .await
    .unwrap();
    end_runs(&f).await;
    let (thread, _) = ask(&f, lounge.id, f.owner, &[f.agent_principal], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let refused = turns(&f, thread).await;
    assert_eq!(
        (
            refused[0].state.as_str(),
            refused[0].reason.as_deref(),
            refused[0].run_id
        ),
        ("refused", Some("room.actor_unauthorized"), None)
    );
}

/// Cancel every live run in the company, so slots and limits do not carry across steps.
async fn end_runs(f: &Departments) {
    let runs: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND state NOT IN ('succeeded', 'failed', 'cancelled')",
    )
    .bind(f.company)
    .fetch_all(f.pool())
    .await
    .unwrap();
    for run in runs {
        let mut tx = f.pool().begin().await.unwrap();
        crate::adapters::persistence::workflow::room_turns::cancel_for_archive_on(
            &mut tx,
            CompanyId::new(f.company),
            crate::domain::workflow::RunId::new(run),
            WorkflowActor::authenticated(f.owner).unwrap(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

/// B1-R1-F4: a turn whose admission comes back stale is explained only while its claim holds it.
/// A lapsed lease leaves it for reclaim (never a permanent refusal); a moved pause revision is
/// `room.paused`.
#[tokio::test]
async fn room_turn_recovery_a_lapsed_lease_is_reclaimed_and_a_moved_pause_is_explained() {
    use crate::application::workflow::room_turns::RoomTurnQueue;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, _) = duo(&f, "explain").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    let claimed = f.persistence.claim_turns(worker(), 8).await.unwrap();
    assert_eq!(claimed.len(), 1);
    sqlx::query("UPDATE room_turns SET lease_expires_at = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(claimed[0].claim.turn)
        .execute(f.pool())
        .await
        .unwrap();
    assert!(
        !f.persistence
            .settle_explained(claimed[0].claim)
            .await
            .unwrap(),
        "a lapsed lease is not refused"
    );
    let state = turns(&f, thread).await;
    assert_eq!(
        (state[0].state.as_str(), state[0].reason.as_deref()),
        ("queued", None)
    );
    // Another worker reclaims it and defers it on a transient error, leaving the turn queued with
    // no claim; the late worker's explanation is still "claim lost", not an error (B1-R2-F1).
    let reclaimed = f.persistence.claim_turns(worker(), 8).await.unwrap();
    assert_eq!(reclaimed.len(), 1);
    assert!(f.persistence.defer_turn(reclaimed[0].claim).await.unwrap());
    assert!(
        !f.persistence
            .settle_explained(claimed[0].claim)
            .await
            .expect("a lost claim on an unclaimed turn explains as nothing"),
        "a turn deferred by its reclaimer is not refused"
    );
    let state = turns(&f, thread).await;
    assert_eq!(
        (state[0].state.as_str(), state[0].reason.as_deref()),
        ("queued", None)
    );
    sqlx::query("UPDATE room_turns SET available_at = clock_timestamp() WHERE id = $1")
        .bind(claimed[0].claim.turn)
        .execute(f.pool())
        .await
        .unwrap();
    // It is reclaimed and runs.
    rooms(&f).pass(worker()).await;
    assert!(
        turns(&f, thread).await[0].run_id.is_some(),
        "the reclaimed turn ran"
    );
    // A pause revision that moved under a held claim explains as `room.paused`.
    end_runs(&f).await;
    rooms(&f).pass(worker()).await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    let claimed = f.persistence.claim_turns(worker(), 8).await.unwrap();
    assert_eq!(claimed.len(), 1);
    sqlx::query("UPDATE room_threads SET pause_revision = pause_revision + 1 WHERE thread_id = $1")
        .bind(thread)
        .execute(f.pool())
        .await
        .unwrap();
    assert!(
        f.persistence
            .settle_explained(claimed[0].claim)
            .await
            .unwrap()
    );
    let state = turns(&f, thread).await;
    assert_eq!(
        (state[0].state.as_str(), state[0].reason.as_deref()),
        ("refused", Some("room.paused"))
    );
}

// ---- room_retirement_ deletion (F8) -------------------------------------------------------------

#[tokio::test]
async fn room_retirement_agent_deletion_takes_its_member_bindings_unless_it_has_room_runs() {
    use crate::use_cases::agent::AgentPersistence;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    // `stayer` is a published product agent. The fixture's own agent is bare and never
    // published, the only kind that deletes, and still gets a member binding (B1-R1-F6).
    let stayer = second_agent(&f, "stayer").await;
    let leaver = f.agent_principal;
    let lounge = room(
        &f,
        "deletion",
        f.root_id().await,
        &[f.member_principal, leaver, stayer],
    )
    .await;
    let agent_of = |principal: PrincipalId| {
        let pool = f.pool().clone();
        async move {
            sqlx::query_scalar::<_, Uuid>("SELECT agent_id FROM principals WHERE id = $1")
                .bind(principal.as_uuid())
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert!(member_binding(&f, lounge.id, leaver).await.is_some());
    // The stayer takes thread one's slot with a run; the leaver queues behind it there.
    let (busy, _) = ask(&f, lounge.id, f.owner, &[stayer], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let stayer_run = turns(&f, busy).await[0].run_id.expect("the stayer runs");
    ask(&f, lounge.id, f.owner, &[leaver], Some(busy)).await;
    // A cancelled turn: its initiator leaves before it runs.
    let (abandoned, _) = ask(&f, lounge.id, f.member, &[leaver], None).await;
    remove(&f, lounge.id, f.member_principal).await;
    // A refused turn: its message answered a wait instead.
    let (answered, message) = ask(&f, lounge.id, f.owner, &[leaver], None).await;
    sqlx::query(
        "UPDATE workflow_message_intents SET state = 'done', outcome = 'matched', matched_run_id = $3 \
         WHERE company_id = $1 AND message_id = $2",
    )
    .bind(f.company)
    .bind(message.as_uuid())
    .bind(stayer_run)
    .execute(f.pool())
    .await
    .unwrap();
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let shape = |turn: &Turn| (turn.state.clone(), turn.reason.clone(), turn.run_id);
    let leaver_turn = |rows: Vec<Turn>| {
        rows.into_iter()
            .find(|turn| turn.member_principal_id == leaver.as_uuid())
            .expect("the leaver's turn")
    };
    let cancelled = leaver_turn(turns(&f, abandoned).await);
    let refused = leaver_turn(turns(&f, answered).await);
    assert_eq!(
        shape(&cancelled),
        (
            "cancelled".into(),
            Some("room.initiator_removed".into()),
            None
        )
    );
    assert_eq!(
        shape(&refused),
        ("refused".into(), Some("room.wait_answered".into()), None)
    );
    assert_eq!(
        shape(&leaver_turn(turns(&f, busy).await)),
        ("queued".into(), None, None)
    );
    // The leaver has no run: it deletes, and its member binding and settings go with it.
    AgentPersistence::delete(&f.persistence, agent_of(leaver).await)
        .await
        .expect("an agent with only room memberships deletes");
    // Its settings row stays, cleared: the settings guard keeps every revision while the
    // (now demoted) principal exists.
    let left: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_bindings WHERE company_id = $1 AND member_principal_id = $2), \
                (SELECT count(*) FROM channel_reply_settings WHERE company_id = $1 AND member_principal_id = $2 \
                   AND binding_id IS NOT NULL)",
    )
    .bind(f.company)
    .bind(leaver.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(left, (0, 0));
    // r3 F10: terminal turns are unchanged; the queued one ends with the roster row.
    assert_eq!(
        shape(&leaver_turn(turns(&f, abandoned).await)),
        shape(&cancelled)
    );
    assert_eq!(
        shape(&leaver_turn(turns(&f, answered).await)),
        shape(&refused)
    );
    assert_eq!(
        shape(&leaver_turn(turns(&f, busy).await)),
        ("cancelled".into(), Some("room.member_removed".into()), None)
    );
    // An agent with a room run is retained, even after leaving the room.
    remove(&f, lounge.id, stayer).await;
    let retained = AgentPersistence::delete(&f.persistence, agent_of(stayer).await)
        .await
        .unwrap_err();
    assert!(
        matches!(&retained, AppError::Conflict(message) if message.contains("room runs")),
        "{retained:?}"
    );
    assert!(member_binding(&f, lounge.id, stayer).await.is_some());
}

#[tokio::test]
async fn room_retirement_room_deletion_with_only_memberships_removes_member_bindings() {
    use crate::application::ports::channel::ChannelPersistence;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let lounge = room(
        &f,
        "empty",
        f.root_id().await,
        &[f.member_principal, f.agent_principal],
    )
    .await;
    assert!(
        member_binding(&f, lounge.id, f.agent_principal)
            .await
            .is_some()
    );
    ChannelPersistence::delete(
        &f.persistence,
        WorkflowActor::authenticated(f.owner).unwrap(),
        f.company,
        lounge.id,
    )
    .await
    .expect("a room without history deletes");
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM workflow_bindings WHERE company_id = $1 AND channel_id = $2) \
           + (SELECT count(*) FROM channel_reply_settings WHERE company_id = $1 AND channel_id = $2)",
    )
    .bind(f.company)
    .bind(lounge.id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(left, 0);
    // A room with a thread keeps its retained-history refusal.
    let kept = room(
        &f,
        "kept",
        f.root_id().await,
        &[f.member_principal, f.agent_principal],
    )
    .await;
    ask(&f, kept.id, f.owner, &[f.agent_principal], None).await;
    let refused = ChannelPersistence::delete(
        &f.persistence,
        WorkflowActor::authenticated(f.owner).unwrap(),
        f.company,
        kept.id,
    )
    .await
    .unwrap_err();
    assert!(matches!(refused, AppError::Conflict(_)), "{refused:?}");
}

// ---- 09R-C002 on a room run ---------------------------------------------------------------------

#[tokio::test]
async fn room_run_reviewer_eligibility_and_inspection_follow_the_room_read_rule() {
    use crate::application::thread_activity::ThreadActivityReader;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (outsider, outsider_principal) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "review",
        f.root_id().await,
        &[f.member_principal, f.agent_principal],
    )
    .await;
    let (thread, _) = ask(&f, lounge.id, f.member, &[f.agent_principal], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let run = turns(&f, thread).await[0].run_id.expect("a room run");
    let eligible = |principal: PrincipalId| {
        let pool = f.pool().clone();
        let company = f.company;
        async move {
            sqlx::query_scalar::<_, bool>("SELECT workflow_follow_reviewer_eligible($1, $2, $3)")
                .bind(company)
                .bind(run)
                .bind(principal.as_uuid())
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let admin_principal = PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(f.company)
            .bind(f.admin)
            .fetch_one(f.pool())
            .await
            .unwrap(),
    );
    assert!(
        eligible(f.member_principal).await,
        "a room member reviews its runs"
    );
    // Managing the unit opens the room's configuration, not its conversation (p01 read rule).
    assert!(
        !eligible(admin_principal).await,
        "a manager outside the roster does not review"
    );
    assert!(
        !eligible(outsider_principal).await,
        "a teammate outside the room does not"
    );
    let reader = |user: Uuid| {
        let persistence = f.persistence.clone();
        let company = f.company;
        async move {
            persistence
                .inspectable_runs(company, user, &[run])
                .await
                .unwrap()
        }
    };
    assert!(reader(f.owner).await.contains(&run));
    assert!(reader(f.admin).await.is_empty(), "nor inspects it");
    assert!(reader(outsider).await.is_empty());
    assert!(
        reader(f.member).await.is_empty(),
        "inspection is an administrator's"
    );
    remove(&f, lounge.id, f.member_principal).await;
    assert!(
        !eligible(f.member_principal).await,
        "a removed member no longer reviews"
    );
}

// ---- room_membership_competing_ -----------------------------------------------------------------

#[tokio::test]
async fn room_membership_competing_removal_and_admission_never_leave_a_removed_member_running() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let f = Arc::new(f);
    for round in 0..4 {
        let agent = second_agent(&f, &format!("racer-{round}")).await;
        let lounge = room(
            &f,
            &format!("race-{round}"),
            f.root_id().await,
            &[f.member_principal, agent],
        )
        .await;
        let (thread, _) = ask(&f, lounge.id, f.owner, &[agent], None).await;
        settle_intents(&f).await;
        let passing = {
            let f = f.clone();
            tokio::spawn(async move { rooms(&f).pass(worker()).await })
        };
        let removing = {
            let f = f.clone();
            tokio::spawn(async move { remove(&f, lounge.id, agent).await })
        };
        passing.await.unwrap();
        removing.await.unwrap();
        // Whichever committed first, the removal wins: no active turn, and any run it got is
        // cancelled once the reaper has run.
        rooms(&f).pass(worker()).await;
        let state = turns(&f, thread).await;
        assert_eq!(state.len(), 1);
        assert_eq!(state[0].state, "cancelled", "round {round}: {state:?}");
        if let Some(run) = state[0].run_id {
            assert_eq!(run_state(&f, run).await, "cancelled");
        }
    }
}

// ---- room_binding_ guards -----------------------------------------------------------------------

/// A copy of the binding's current revision as the next revision, with `changes` applied.
async fn next_revision(
    db: &mut sqlx::PgConnection,
    company: Uuid,
    binding: Uuid,
    changes: serde_json::Value,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO workflow_binding_revisions \
         SELECT (jsonb_populate_record(NULL::workflow_binding_revisions, \
           to_jsonb(configuration) || jsonb_build_object('revision', configuration.revision + 1) || $3)).* \
         FROM workflow_binding_revisions AS configuration JOIN workflow_bindings AS binding \
           ON binding.company_id = configuration.company_id AND binding.id = configuration.binding_id \
          AND binding.configuration_revision = configuration.revision \
         WHERE binding.company_id = $1 AND binding.id = $2",
    )
    .bind(company)
    .bind(binding)
    .bind(changes)
    .execute(db)
    .await
}

fn constraint(error: &sqlx::Error) -> Option<String> {
    error
        .as_database_error()
        .and_then(|database| database.constraint().map(str::to_owned))
}

#[tokio::test]
async fn room_binding_guards_refuse_other_triggers_foreign_workflows_and_split_actors() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let other = second_agent(&f, "guarded-b").await;
    let lounge = room(
        &f,
        "guards",
        f.root_id().await,
        &[f.member_principal, f.agent_principal, other],
    )
    .await;
    let (binding, _, _) = member_binding(&f, lounge.id, f.agent_principal)
        .await
        .unwrap();
    let (other_binding, _, _) = member_binding(&f, lounge.id, other).await.unwrap();
    // Only `mentioned`: a member binding answers only when addressed.
    let mut tx = f.pool().begin().await.unwrap();
    let refused = next_revision(
        &mut tx,
        f.company,
        binding,
        json!({"message_trigger": "any"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        constraint(&refused).as_deref(),
        Some("workflow_binding_revisions_room_member")
    );
    tx.rollback().await.unwrap();
    // Only the member's own workflow: another agent's version is refused.
    let foreign: Uuid = sqlx::query_scalar(
        "SELECT configuration.version_id FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id = binding.company_id \
           AND configuration.binding_id = binding.id AND configuration.revision = binding.configuration_revision \
         WHERE binding.id = $1",
    )
    .bind(other_binding)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let mut tx = f.pool().begin().await.unwrap();
    let refused = next_revision(&mut tx, f.company, binding, json!({"version_id": foreign}))
        .await
        .unwrap_err();
    assert_eq!(
        constraint(&refused).as_deref(),
        Some("workflow_binding_revisions_room_member")
    );
    tx.rollback().await.unwrap();
    // One actor per room: moving one active member binding to another actor fails at commit.
    let mut tx = f.pool().begin().await.unwrap();
    next_revision(
        &mut tx,
        f.company,
        binding,
        json!({"run_as_user_id": f.admin}),
    )
    .await
    .expect("the revision row itself is well formed");
    let moved = sqlx::query(
        "UPDATE workflow_bindings SET configuration_revision = configuration_revision + 1, \
           state_revision = state_revision + 1 WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(binding)
    .execute(&mut *tx)
    .await;
    let committed = match moved {
        Ok(_) => tx.commit().await.map(|_| ()),
        Err(error) => Err(error),
    };
    assert!(committed.is_err(), "split actors are refused");
    assert_eq!(
        member_binding(&f, lounge.id, f.agent_principal)
            .await
            .map(|b| b.1),
        Some(f.owner)
    );
}

// ---- room_turn_poison_ --------------------------------------------------------------------------

#[tokio::test]
async fn room_turn_poison_a_deferred_turn_is_not_reclaimed_by_immediate_polls() {
    use crate::application::workflow::room_turns::RoomTurnQueue;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, _) = duo(&f, "poison").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    let claimed = f.persistence.claim_turns(worker(), 8).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert!(f.persistence.defer_turn(claimed[0].claim).await.unwrap());
    assert!(
        f.persistence
            .claim_turns(worker(), 8)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        f.persistence
            .claim_turns(worker(), 8)
            .await
            .unwrap()
            .is_empty()
    );
    let state = turns(&f, thread).await;
    assert_eq!((state[0].state.as_str(), state[0].run_id), ("queued", None));
    let available: bool =
        sqlx::query_scalar("SELECT available_at > clock_timestamp() FROM room_turns WHERE id = $1")
            .bind(state[0].id)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(available, "the deferral backs off");
}

/// A turn that finds the company's run queue full waits without spending its attempt, and runs
/// once there is a place.
#[tokio::test]
async fn room_turn_waits_while_the_run_queue_is_full() {
    use crate::application::workflow::work_limits::OwnWorkLimits;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let limit_queue = async |queued_runs| {
        let own = OwnWorkLimits {
            queued_runs: Some(queued_runs),
            ..OwnWorkLimits::NONE
        };
        f.persistence
            .set_own_work_limits(f.owner, f.company, own)
            .await;
    };
    limit_queue(1).await;
    let (lounge, first, _) = duo(&f, "queue-full").await;
    let (running, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    assert_eq!(turns(&f, running).await[0].state, "active");

    let (waiting, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    let attempts = async || {
        sqlx::query_as::<_, (String, i16, bool)>(
            "SELECT state, attempts, available_at > clock_timestamp() FROM room_turns \
             WHERE company_id = $1 AND thread_id = $2",
        )
        .bind(f.company)
        .bind(waiting)
        .fetch_one(f.pool())
        .await
        .unwrap()
    };
    // A second pass finds it backing off.
    for _ in 0..2 {
        rooms(&f).pass(worker()).await;
        assert_eq!(attempts().await, ("queued".into(), 0, true));
    }
    limit_queue(2).await;
    sqlx::query("UPDATE room_turns SET available_at = clock_timestamp() WHERE thread_id = $1")
        .bind(waiting)
        .execute(f.pool())
        .await
        .unwrap();
    rooms(&f).pass(worker()).await;
    assert_eq!(turns(&f, waiting).await[0].state, "active");
}

/// B1-R1-F2 (`room_turn_competing_` stale completion vs reclaim): worker A's lease lapses before it
/// admits; worker B reclaims the turn and admits it. A then runs its whole admission with the stale
/// claim: it starts no second run, writes no second owner row and settles nothing.
#[tokio::test]
async fn room_turn_competing_a_late_worker_after_reclaim_changes_nothing() {
    use crate::application::workflow::room_turns::RoomTurnQueue;
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, _) = duo(&f, "late").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    let late = f.persistence.claim_turns(worker(), 8).await.unwrap();
    assert_eq!(late.len(), 1);
    let turn = late[0].claim.turn;
    sqlx::query("UPDATE room_turns SET lease_expires_at = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(turn)
        .execute(f.pool())
        .await
        .unwrap();
    rooms(&f).pass(worker()).await;
    let admitted = turns(&f, thread).await;
    let run = admitted[0]
        .run_id
        .expect("the reclaiming worker admitted it");
    assert_eq!(admitted[0].state, "active");
    // The late worker finishes its admission now.
    rooms(&f)
        .process(late.into_iter().next().unwrap())
        .await
        .unwrap();
    let after = turns(&f, thread).await;
    assert_eq!(
        (
            after[0].state.as_str(),
            after[0].reason.as_deref(),
            after[0].run_id
        ),
        ("active", None, Some(run))
    );
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_runs AS run JOIN workflow_bindings AS binding \
                   ON binding.company_id = run.company_id AND binding.id = run.binding_id \
                 WHERE run.company_id = $1 AND binding.member_principal_id = $2), \
                (SELECT count(*) FROM channel_reply_runs WHERE company_id = $1 AND room_turn_id = $3)",
    )
    .bind(f.company)
    .bind(first.as_uuid())
    .bind(turn)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(counts, (1, 1), "one run, one owner row");
}

// ---- B2: room_discussion_limits_ (D1.11) and room_pause_ (D1.12) ----------------------------------

#[derive(Debug, PartialEq, sqlx::FromRow)]
struct Discussion {
    state: String,
    stop_reason: Option<String>,
    turns_reserved: i16,
}

async fn discussion(f: &Departments, id: Uuid) -> Discussion {
    sqlx::query_as(
        "SELECT state, stop_reason, turns_reserved FROM room_discussions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(id)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

async fn pass_deadline(f: &Departments, id: Uuid) {
    sqlx::query("UPDATE room_discussions SET deadline = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(f.pool())
        .await
        .unwrap();
}

async fn live_runs(f: &Departments, thread: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM room_turns AS turn JOIN workflow_runs AS run \
           ON run.company_id = turn.company_id AND run.id = turn.run_id \
         WHERE turn.company_id = $1 AND turn.thread_id = $2 AND run.state IN ('queued', 'running', 'waiting')",
    )
    .bind(f.company)
    .bind(thread)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn room_discussion_limits_deadline_sweep_expires_the_discussion_and_holds_the_slot_until_its_run_ends()
 {
    use crate::application::workflow::room_turns::{DISCUSSION_DEADLINE, MAX_DISCUSSION_TURNS};
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "deadline").await;
    // Discussion 1: the first agent runs, the second waits behind it (not the head: R1-S1).
    let (thread, _) = ask(&f, lounge, f.owner, &[first, second], None).await;
    // Discussion 2, a fresh human request on the same thread, waits behind both.
    ask(&f, lounge, f.owner, &[first], Some(thread)).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let before = turns(&f, thread).await;
    assert_eq!(
        before
            .iter()
            .map(|turn| turn.state.as_str())
            .collect::<Vec<_>>(),
        ["active", "queued", "queued"]
    );
    let (one, two) = (
        before[0].discussion_id.unwrap(),
        before[2].discussion_id.unwrap(),
    );
    assert_ne!(one, two, "a fresh human request is a new discussion");
    assert_eq!(before[1].discussion_id, Some(one));
    // The bounds are the domain constants.
    let (span, reserved): (f64, i16) = sqlx::query_as(
        "SELECT extract(epoch FROM deadline - created_at)::float8, turns_reserved FROM room_discussions WHERE id = $1",
    )
    .bind(one)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        (span - DISCUSSION_DEADLINE.as_secs_f64()).abs() < 1.0,
        "{span}"
    );
    assert_eq!(reserved, 2);
    assert!(reserved < MAX_DISCUSSION_TURNS);
    let run = before[0].run_id.unwrap();
    // Past its deadline, the next pass expires discussion 1: both of its turns end
    // `room.deadline`, its run is cancelled in the same commit, and only then does discussion 2's
    // turn take the slot (in that same pass, after the sweep).
    pass_deadline(&f, one).await;
    rooms(&f).pass(worker()).await;
    assert_eq!(
        discussion(&f, one).await,
        Discussion {
            state: "expired".into(),
            stop_reason: Some("room.deadline".into()),
            turns_reserved: 2
        }
    );
    assert_eq!(run_state(&f, run).await, "cancelled");
    let after = turns(&f, thread).await;
    assert_eq!(
        (after[0].state.as_str(), after[0].reason.as_deref()),
        ("cancelled", Some("room.deadline"))
    );
    assert_eq!(
        (after[1].state.as_str(), after[1].reason.as_deref()),
        ("cancelled", Some("room.deadline"))
    );
    assert_eq!(
        after[2].state, "active",
        "discussion 2 runs once the slot is free"
    );
    assert_eq!(discussion(&f, two).await.state, "open");
    // A later pass leaves the expired discussion alone.
    rooms(&f).pass(worker()).await;
    assert_eq!(discussion(&f, one).await.state, "expired");
}

#[tokio::test]
async fn room_discussion_limits_a_settled_discussion_closes_and_is_never_swept() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, _) = duo(&f, "close").await;
    let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let only = turns(&f, thread).await;
    let id = only[0].discussion_id.unwrap();
    // Its last turn settles with nothing left: closed at that commit.
    end_runs(&f).await;
    assert_eq!(
        discussion(&f, id).await,
        Discussion {
            state: "closed".into(),
            stop_reason: None,
            turns_reserved: 1
        }
    );
    // A closed discussion is not swept even past its deadline.
    pass_deadline(&f, id).await;
    rooms(&f).pass(worker()).await;
    assert_eq!(discussion(&f, id).await.state, "closed");
    // A human message addressing only people needs no discussion.
    let (quiet, _) = ask(&f, lounge, f.owner, &[f.member_principal], None).await;
    assert!(turns(&f, quiet).await.is_empty());
    let discussions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_discussions WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(f.company)
    .bind(quiet)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(discussions, 0);
}

async fn pause(f: &Departments, user: Uuid, room: Uuid, thread: Uuid) -> AppResult<()> {
    channels(f)
        .pause_room_thread(user, f.company, room, thread)
        .await
}

async fn resume(f: &Departments, user: Uuid, room: Uuid, thread: Uuid) -> AppResult<()> {
    channels(f)
        .resume_room_thread(user, f.company, room, thread)
        .await
}

#[derive(Debug, PartialEq, sqlx::FromRow)]
struct Gate {
    paused: bool,
    pause_revision: i64,
    paused_by: Option<Uuid>,
}

async fn gate(f: &Departments, thread: Uuid) -> Gate {
    sqlx::query_as("SELECT paused, pause_revision, paused_by FROM room_threads WHERE company_id = $1 AND thread_id = $2")
        .bind(f.company)
        .bind(thread)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn room_pause_cancels_queued_and_running_work_and_resume_restarts_nothing() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "pause").await;
    let (thread, _) = ask(&f, lounge, f.member, &[first, second], None).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    let before = turns(&f, thread).await;
    let run = before[0].run_id.expect("the head runs");
    let revision = gate(&f, thread).await.pause_revision;
    // Who may pause: a person in the roster or the owner. The admin manages the unit but is not
    // in the room, and a stranger is outside the company: both learn nothing.
    for outsider in [f.admin, f.stranger] {
        assert!(matches!(
            pause(&f, outsider, lounge, thread).await,
            Err(AppError::NotFound(_))
        ));
    }
    // A thread of another room is not this room's.
    let (elsewhere, _, _) = duo(&f, "pause-elsewhere").await;
    assert!(matches!(
        pause(&f, f.owner, elsewhere, thread).await,
        Err(AppError::NotFound(_))
    ));
    assert_eq!(gate(&f, thread).await.pause_revision, revision);
    // The member pauses: one commit moves the fence, cancels both turns, the discussion and
    // the run.
    pause(&f, f.member, lounge, thread)
        .await
        .expect("a room member pauses");
    assert_eq!(
        gate(&f, thread).await,
        Gate {
            paused: true,
            pause_revision: revision + 1,
            paused_by: Some(f.member)
        }
    );
    assert_eq!(run_state(&f, run).await, "cancelled");
    let paused = turns(&f, thread).await;
    assert!(
        paused
            .iter()
            .all(|turn| (turn.state.as_str(), turn.reason.as_deref())
                == ("cancelled", Some("room.paused"))),
        "{paused:?}"
    );
    assert_eq!(
        discussion(&f, before[0].discussion_id.unwrap()).await,
        Discussion {
            state: "cancelled".into(),
            stop_reason: Some("room.paused".into()),
            turns_reserved: 2
        }
    );
    // Pausing again changes nothing.
    pause(&f, f.owner, lounge, thread).await.unwrap();
    assert_eq!(gate(&f, thread).await.pause_revision, revision + 1);
    // Human posts continue; new agent requests are refused visibly.
    ask(&f, lounge, f.member, &[first], Some(thread)).await;
    let refused = turns(&f, thread).await;
    assert_eq!(refused.len(), 3);
    assert_eq!(
        (refused[2].state.as_str(), refused[2].reason.as_deref()),
        ("refused", Some("room.paused"))
    );
    // The owner, outside the roster, resumes: the fence moves again; cancelled turns stay so.
    resume(&f, f.owner, lounge, thread)
        .await
        .expect("the owner resumes");
    assert_eq!(
        gate(&f, thread).await,
        Gate {
            paused: false,
            pause_revision: revision + 2,
            paused_by: None
        }
    );
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    assert!(
        turns(&f, thread).await[..3]
            .iter()
            .all(|turn| turn.run_id.is_none() || turn.run_id == Some(run)),
        "nothing old restarts"
    );
    ask(&f, lounge, f.member, &[second], Some(thread)).await;
    settle_intents(&f).await;
    rooms(&f).pass(worker()).await;
    // `turns` orders unsequenced (refused) rows last, so find the new turn by its sequence.
    let resumed = turns(&f, thread).await;
    assert_eq!(resumed.len(), 4);
    let new = resumed
        .iter()
        .find(|turn| turn.sequence == Some(3))
        .expect("the new request queues after the cancelled ones");
    assert_eq!(
        (new.state.as_str(), new.member_principal_id),
        ("active", second.as_uuid()),
        "a new request runs after resume"
    );
    // A pause on a thread with no agent work yet creates its gate.
    let (fresh, _) = ask(&f, lounge, f.member, &[], None).await;
    pause(&f, f.member, lounge, fresh).await.unwrap();
    assert!(gate(&f, fresh).await.paused);
}

#[tokio::test]
async fn room_pause_competing_pause_and_admission_never_leave_a_turn_running() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "pause-claim").await;
    for round in 0..6 {
        let (thread, _) = ask(&f, lounge, f.owner, &[first, second], None).await;
        settle_intents(&f).await;
        let pass = {
            let turns = rooms(&f);
            async move { turns.pass(worker()).await }
        };
        let paused = pause(&f, f.member, lounge, thread);
        // Both start orders.
        if round % 2 == 0 {
            let (_, paused) = tokio::join!(pass, paused);
            paused.expect("the pause commits");
        } else {
            let (paused, _) = tokio::join!(paused, pass);
            paused.expect("the pause commits");
        }
        rooms(&f).pass(worker()).await;
        let state = turns(&f, thread).await;
        assert!(
            state.iter().all(|turn| turn.state == "cancelled"),
            "round {round}: every turn ended: {state:?}"
        );
        assert_eq!(
            live_runs(&f, thread).await,
            0,
            "round {round}: no run survives the pause"
        );
    }
}

#[tokio::test]
async fn room_pause_competing_pauses_and_the_sweep_in_one_company_all_finish() {
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, second) = duo(&f, "pause-pair").await;
    for round in 0..4 {
        // Two running threads to pause, and a third whose discussion the sweep expires: all take
        // the company lock (r3 F12) and lock a run.
        let mut threads = Vec::new();
        for _ in 0..3 {
            threads.push(ask(&f, lounge, f.owner, &[first, second], None).await.0);
        }
        settle_intents(&f).await;
        rooms(&f).pass(worker()).await;
        rooms(&f).pass(worker()).await;
        rooms(&f).pass(worker()).await;
        let swept = turns(&f, threads[2]).await[0].discussion_id.unwrap();
        pass_deadline(&f, swept).await;
        let (a, b) = (
            pause(&f, f.member, lounge, threads[0]),
            pause(&f, f.owner, lounge, threads[1]),
        );
        let sweep = {
            let turns = rooms(&f);
            async move { turns.pass(worker()).await }
        };
        let (a, b, _) = if round % 2 == 0 {
            tokio::join!(a, b, sweep)
        } else {
            let (sweep, b, a) = tokio::join!(sweep, b, a);
            (a, b, sweep)
        };
        a.expect("the first pause commits");
        b.expect("the second pause commits");
        assert_eq!(
            discussion(&f, swept).await.state,
            "expired",
            "round {round}"
        );
        for thread in &threads {
            assert_eq!(live_runs(&f, *thread).await, 0, "round {round}");
        }
    }
}

/// r2 F6: pause races an operator's cancel of the same run (the ordinary control path). Both take
/// the company lock first (r3 F12), so they serialize: in both start orders the pause commits, the
/// run ends cancelled once, and the turn ends cancelled with the winner's reason.
#[tokio::test]
async fn room_pause_competing_pause_and_an_operator_cancel_of_the_same_run_both_finish() {
    use crate::application::workflow::{
        CancelCommand, CancelResult, IdempotencyKey, WorkflowInspection, WorkflowRunTransitions,
    };
    let Some((_database, f)) = isolated().await else {
        return;
    };
    let (lounge, first, _) = duo(&f, "pause-cancel").await;
    for round in 0..6 {
        let (thread, _) = ask(&f, lounge, f.owner, &[first], None).await;
        settle_intents(&f).await;
        rooms(&f).pass(worker()).await;
        let run = turns(&f, thread).await[0].run_id.expect("the turn runs");
        let company = CompanyId::new(f.company);
        let run_id = crate::domain::workflow::RunId::new(run);
        let head = f.persistence.head(company, run_id).await.unwrap().unwrap();
        let key = format!("pause-cancel-{round}");
        let cancel = f.persistence.cancel(CancelCommand {
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            command_key: IdempotencyKey::parse(&key).unwrap(),
            company_id: company,
            run_id,
            expected_revision: head.revision,
        });
        let paused = pause(&f, f.member, lounge, thread);
        let (cancelled, paused) = if round % 2 == 0 {
            tokio::join!(cancel, paused)
        } else {
            let (paused, cancelled) = tokio::join!(paused, cancel);
            (cancelled, paused)
        };
        paused.expect("the pause commits");
        // Whichever commits second finds the run already cancelled (or its revision moved).
        assert!(
            matches!(
                cancelled.expect("the cancel completes"),
                CancelResult::Applied { .. }
                    | CancelResult::AlreadyTerminalOrApplied { .. }
                    | CancelResult::RevisionConflict { .. }
            ),
            "round {round}"
        );
        assert_eq!(run_state(&f, run).await, "cancelled", "round {round}");
        let turn = &turns(&f, thread).await[0];
        assert_eq!(turn.state, "cancelled", "round {round}");
        assert!(
            matches!(
                turn.reason.as_deref(),
                Some("room.paused" | "room.run_cancelled")
            ),
            "round {round}: {:?}",
            turn.reason
        );
        assert!(gate(&f, thread).await.paused, "round {round}");
    }
}
