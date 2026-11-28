//! Plan 09 p04 B2 `room_lifecycle_*` and `room_archive_competing_*` on the production engine
//! (gate 09R-P04-D2 r2 D2.2–D2.6): an archive counts a room's open discussions as open work,
//! cancel-and-archive ends every pending turn and discussion `unit.archived`, an archived room
//! takes no new agent work, restore replays nothing, and every writer of room work is ordered
//! against the archive (company row, or the room's gate and settings revision).
use super::goals::{Held, held, noted, unit_under};
use super::*;
use crate::application::ports::department::{DepartmentScope, OpenWork};
use crate::entities::department::{Department, DepartmentId};

/// A human request routed as a transport routes it: once more when the first attempt was
/// superseded by a settings change (`AppError::Superseded`, "route it again").
async fn request(
    d: &Deployment,
    room: Uuid,
    mentioned: &[(Uuid, String)],
    text: &str,
    email: &str,
) -> (bool, crate::use_cases::thread::InboundIngestResult) {
    let attempt = async || try_ask_as(d, room, None, mentioned, text, email.to_owned()).await;
    match attempt().await {
        Err(AppError::Superseded(_)) => (true, attempt().await.unwrap()),
        other => (false, other.unwrap()),
    }
}

async fn email_of(d: &Deployment, user: Uuid) -> String {
    sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
}

/// A second person in the company (not the archiving owner): their principal and email.
async fn person(d: &Deployment) -> (Uuid, String) {
    let email = format!("poster-{}@example.test", Uuid::new_v4().simple());
    d.p()
        .create_user(
            &format!("poster-{}", Uuid::new_v4().simple()),
            &email,
            "hash",
        )
        .await
        .unwrap();
    let user = d.p().get_by_email(&email).await.unwrap().unwrap().id;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(user)
        .execute(d.p().pool())
        .await
        .unwrap();
    let principal = crate::adapters::persistence::test_support::insert_root_member(
        d.p().pool(),
        d.fixture.target.company,
        user,
        crate::entities::company_member::CompanyAccessRole::Member,
        crate::entities::access_level::AccessLevel::L5,
    )
    .await;
    (principal.as_uuid(), email)
}

async fn archive(d: &Deployment, unit: Uuid, open: OpenWork) -> AppResult<Department> {
    crate::adapters::persistence::test_support::department_use_cases(d.p())
        .archive_department(
            d.fixture.target.actor.user_id(),
            d.fixture.target.company.as_uuid(),
            DepartmentId::new(unit),
            open,
        )
        .await
}

async fn restore(d: &Deployment, unit: Uuid) {
    crate::adapters::persistence::test_support::department_use_cases(d.p())
        .restore_department(
            d.fixture.target.actor.user_id(),
            d.fixture.target.company.as_uuid(),
            DepartmentId::new(unit),
        )
        .await
        .unwrap();
}

/// An archive held open: the company row (as `lock_team` takes it), then the production archive
/// write, uncommitted. The caller commits or drops it.
async fn held_archive(
    d: &Deployment,
    unit: Uuid,
    open: OpenWork,
) -> (
    sqlx::Transaction<'static, sqlx::Postgres>,
    AppResult<Department>,
) {
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query("SELECT user_id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(d.fixture.target.company.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    let result = crate::adapters::persistence::department::archive_department_on(
        &mut tx,
        DepartmentScope {
            actor: d.fixture.target.actor,
            company: d.fixture.target.company,
        },
        crate::application::ports::administration::ManagementRole::Owner,
        DepartmentId::new(unit),
        open,
    )
    .await;
    (tx, result)
}

fn open_work(result: AppResult<Department>) -> (i64, i64, bool) {
    match result {
        Err(AppError::UnitArchiveOpenWork {
            count,
            elsewhere,
            cancellable,
        }) => (count, elsewhere, cancellable),
        other => panic!("expected open work, got {other:?}"),
    }
}

/// How one turn ended.
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct TurnEnd {
    state: String,
    reason: Option<String>,
}

fn end(state: &str, reason: &str) -> TurnEnd {
    TurnEnd {
        state: state.into(),
        reason: Some(reason.into()),
    }
}

async fn turn_ends(d: &Deployment, thread: Uuid) -> Vec<TurnEnd> {
    sqlx::query_as(
        "SELECT state, reason FROM room_turns WHERE company_id = $1 AND thread_id = $2 \
         ORDER BY sequence NULLS LAST, created_at, id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// The room's open discussions and pending turns.
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct Pending {
    discussions: i64,
    turns: i64,
}

async fn pending(d: &Deployment, room: Uuid) -> Pending {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM room_discussions WHERE company_id = $1 AND channel_id = $2 \
                   AND state = 'open') AS discussions, \
                (SELECT count(*) FROM room_turns WHERE company_id = $1 AND channel_id = $2 \
                   AND state IN ('queued', 'active', 'cancelling')) AS turns",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

const NOTHING: Pending = Pending {
    discussions: 0,
    turns: 0,
};

async fn archived(d: &Deployment, unit: Uuid) -> bool {
    sqlx::query_scalar("SELECT archived_at IS NOT NULL FROM departments WHERE id = $1")
        .bind(unit)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
}

/// Stand-in for "the run succeeded and its reply is not yet published" (09R-P04-D2 D2.3, third
/// shape): no scripted hook holds a publication between the run's success and its publication job,
/// so a finished turn is put back to `active` over its succeeded run and its discussion reopened,
/// the state `cancel_room_turns` and the archive's open-work read see in that window.
async fn unpublished(d: &Deployment, thread: Uuid) {
    let company = d.fixture.target.company.as_uuid();
    // The settled-turn guard forbids exactly this rewrite, so the stand-in bypasses triggers for
    // its one statement; the discussion is reopened through the ordinary helper.
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE room_turns SET state = 'active', reason = NULL WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(company)
    .bind(thread)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    for discussion in discussions(d, thread).await {
        reopen(d, discussion.id).await;
    }
}

async fn published_count(d: &Deployment, room: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages AS association JOIN messages AS message \
           ON message.company_id = association.company_id AND message.id = association.message_id \
         WHERE association.company_id = $1 AND association.channel_id = $2 AND message.role = 'agent'",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// Turns queued on `room` after its unit was archived (refused records excluded).
async fn queued_after_archive(d: &Deployment, room: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM room_turns AS turn \
           JOIN channels AS room ON room.company_id = turn.company_id AND room.id = turn.channel_id \
           JOIN departments AS unit ON unit.company_id = room.company_id AND unit.id = room.department_id \
         WHERE turn.company_id = $1 AND turn.channel_id = $2 AND turn.state <> 'refused' \
           AND turn.created_at > unit.archived_at",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// Agent messages stored on `room` after its unit was archived.
async fn agent_messages_after_archive(d: &Deployment, room: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages AS association \
           JOIN messages AS message ON message.company_id = association.company_id \
            AND message.id = association.message_id \
           JOIN channels AS room ON room.company_id = association.company_id AND room.id = association.channel_id \
           JOIN departments AS unit ON unit.company_id = room.company_id AND unit.id = room.department_id \
         WHERE association.company_id = $1 AND association.channel_id = $2 AND message.role = 'agent' \
           AND message.created_at > unit.archived_at",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

async fn set_paused(d: &Deployment, room: Uuid, thread: Uuid, paused: bool) -> AppResult<()> {
    ChannelPersistence::set_room_thread_paused(
        d.p(),
        d.fixture.target.actor,
        d.fixture.target.company.as_uuid(),
        room,
        thread,
        paused,
    )
    .await
}

/// D2.2–D2.5 on one room, every turn shape at once. Thread `working`: the first agent's turn is in
/// its model call and the second agent's turn is queued behind it. Thread `answered`: a turn whose
/// run succeeded and whose reply is unpublished (stand-in above). Thread `quiet`: paused before
/// the archive, with no work. Archive with `Refuse` reports both open discussions and changes
/// nothing; cancel-and-archive ends all three turns and both discussions `unit.archived` and the
/// running run `cancelled`; the released model answer publishes nothing. The archived room then
/// refuses a human request, pause and resume, and roster changes; restore replays nothing, keeps
/// `quiet` paused, and the room answers a new request. Company teardown removes it all.
#[tokio::test]
async fn room_lifecycle_cancel_and_archive_ends_every_turn_shape_and_restore_replays_nothing() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let Held {
        exchange,
        arrival,
        release,
    } = held(LlmTurn::text(json!({"body": "Too late"}).to_string()));
    let first_llm =
        crate::services::test_support::scripted_scenario(vec![noted(), exchange, noted()]).await;
    let second_llm = crate::services::test_support::scripted_scenario(vec![]).await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let (first_handle, second_handle) = (handle_of(&d, first).await, handle_of(&d, second).await);
    let team = unit_under(&d, "team", None, "standing").await;
    let room = room_in(&d, "shapes", team, &[owner, first, second]).await;
    let (answered, _) = ask(&d, room, &[(first, first_handle.clone())], "earlier").await;
    Box::pin(d.run_until("the earlier turn answered", async || {
        turn_ends(&d, answered).await == vec![end("completed", "room.replied")]
    }))
    .await;
    unpublished(&d, answered).await;
    let (quiet, _) = ask(&d, room, &[], "nothing to do").await;
    set_paused(&d, room, quiet, true).await.unwrap();
    let (working, _) = ask(
        &d,
        room,
        &[
            (first, first_handle.clone()),
            (second, second_handle.clone()),
        ],
        "both of you",
    )
    .await;
    let done = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the first model call")
            .expect("barrier");
        let before = (
            turn_ends(&d, working).await,
            turn_ends(&d, answered).await,
            pending(&d, room).await,
        );
        let (count, elsewhere, cancellable) = open_work(archive(&d, team, OpenWork::Refuse).await);
        assert_eq!(
            (count, elsewhere, cancellable),
            (3, 0, true),
            "the running run and the two open discussions"
        );
        assert_eq!(
            (
                turn_ends(&d, working).await,
                turn_ends(&d, answered).await,
                pending(&d, room).await,
            ),
            before,
            "a refused archive changes nothing"
        );
        archive(&d, team, OpenWork::Cancel)
            .await
            .expect("cancel-and-archive");
        release.send(()).expect("release the model");
        done.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let ended = d.run_until("the archive settled", async || {
        done.load(std::sync::atomic::Ordering::SeqCst) && pending(&d, room).await == NOTHING
    });
    Box::pin(async { tokio::join!(ended, race) }).await;
    assert_eq!(
        turn_ends(&d, working).await,
        vec![
            end("cancelled", "unit.archived"),
            end("cancelled", "unit.archived")
        ],
        "the working turn (through cancelling) and the queued one"
    );
    assert_eq!(
        turn_ends(&d, answered).await,
        vec![end("cancelled", "unit.archived")],
        "the turn whose reply was unpublished"
    );
    for thread in [working, answered] {
        let stopped = discussions(&d, thread).await;
        assert!(
            stopped.iter().all(|row| row.state == "cancelled"
                && row.stop_reason.as_deref() == Some("unit.archived")),
            "{stopped:?}"
        );
    }
    let runs = turn_runs(&d, working).await;
    let state: String = sqlx::query_scalar("SELECT state FROM workflow_runs WHERE id = $1")
        .bind(runs[0].run_id.unwrap())
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    assert_eq!(state, "cancelled");
    assert_eq!(published_count(&d, room).await, 1, "only the earlier reply");
    // The archived room takes no new agent work.
    let refused = try_ask_in(
        &d,
        room,
        Some(working),
        &[(first, first_handle.clone())],
        "again",
    )
    .await
    .unwrap();
    assert!(!refused.accepted, "an archived room takes no message");
    assert!(matches!(
        set_paused(&d, room, working, true).await,
        Err(AppError::UnitArchived)
    ));
    assert!(matches!(
        set_paused(&d, room, quiet, false).await,
        Err(AppError::UnitArchived)
    ));
    let roster = ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        d.fixture.target.company.as_uuid(),
        room,
        crate::application::ports::channel::RoomRosterChange::Remove(
            crate::entities::transport::PrincipalId::new(second),
        ),
    )
    .await;
    assert!(
        matches!(roster, Err(AppError::UnitArchived)),
        "the roster is frozen: {roster:?}"
    );
    // Restore replays nothing and keeps the pause.
    restore(&d, team).await;
    let paused: bool = sqlx::query_scalar(
        "SELECT paused FROM room_threads WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(quiet)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert!(paused, "restore keeps the thread's pause");
    let (fresh, _) = ask(&d, room, &[(first, first_handle)], "after restore").await;
    Box::pin(d.run_until("the new request answered", async || {
        turn_ends(&d, fresh).await == vec![end("completed", "room.replied")]
    }))
    .await;
    assert_eq!(
        turn_ends(&d, working).await.len(),
        2,
        "no old turn was revived"
    );
    assert!(
        turn_ends(&d, working)
            .await
            .iter()
            .all(|turn| turn.state == "cancelled")
    );
    assert_eq!(first_llm.finish().await.unwrap(), 3);
    assert_eq!(second_llm.finish().await.unwrap(), 0);
    // Full company teardown removes rooms, discussions and turns (with goal references:
    // `room_goal_a_discussion_keeps_its_first_goal_…`).
    sqlx::query("DELETE FROM companies WHERE id = $1")
        .bind(d.fixture.target.company.as_uuid())
        .execute(d.p().pool())
        .await
        .expect("company teardown");
}

/// D2.2 `elsewhere`: a discussion serving a goal from a room outside the archived subtree belongs
/// to that room's department. The room sat in `team` under the goal `launch` when its discussion
/// froze `launch`; `team` then moved to the root. With the discussion open (reopened over its
/// finished turn, the stand-in of the B1 protocol tests), archiving `launch` reports it and is not
/// cancellable and cancels nothing; once the discussion ends, `launch` archives.
#[tokio::test]
async fn room_lifecycle_a_goal_discussion_in_another_department_is_not_cancellable() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let llm = first_agent(&d, 1).await;
    let (agent, owner) = (
        agent_principal(&d, "first").await,
        owner_principal(&d).await,
    );
    let launch = unit_under(&d, "launch", None, "goal").await;
    let team = unit_under(&d, "team", Some(launch), "standing").await;
    let room = room_in(&d, "elsewhere", team, &[owner, agent]).await;
    let (thread, _) = ask(&d, room, &[(agent, handle_of(&d, agent).await)], "go").await;
    Box::pin(d.run_until("the turn answered", async || {
        turn_ends(&d, thread).await == vec![end("completed", "room.replied")]
    }))
    .await;
    let root = d
        .p()
        .test_root_unit(d.fixture.target.company.as_uuid())
        .await;
    sqlx::query("UPDATE departments SET parent_id = $2 WHERE id = $1")
        .bind(team)
        .bind(root)
        .execute(d.p().pool())
        .await
        .unwrap();
    let discussion = discussions(&d, thread).await[0].id;
    reopen(&d, discussion).await;
    for open in [OpenWork::Refuse, OpenWork::Cancel] {
        assert_eq!(
            open_work(archive(&d, launch, open).await),
            (1, 1, false),
            "{open:?}"
        );
    }
    assert_eq!(
        pending(&d, room).await.discussions,
        1,
        "nothing was cancelled"
    );
    sqlx::query(
        "UPDATE room_discussions SET state = 'closed', closed_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(discussion)
    .execute(d.p().pool())
    .await
    .unwrap();
    archive(&d, launch, OpenWork::Refuse)
        .await
        .expect("a finished discussion blocks nothing");
    assert_eq!(llm.finish().await.unwrap(), 1);
}

/// `room_archive_competing_` with the real inbound commit (09R-P04-D2-R1-F2 item 3). Archive held
/// open after its gates: the ingest waits on the room's gate, then is refused, and nothing is
/// queued. Ingest first (engine stopped): its turn and discussion are open work, counted by a
/// refusing archive and cancelled `unit.archived` by cancel-and-archive. Then both concurrently on
/// fresh rooms: whatever the order, an archived room has nothing pending.
#[tokio::test]
async fn room_archive_competing_inbound_request_and_archive_never_leave_work_on_an_archived_room() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let llm = crate::services::test_support::scripted_scenario(vec![]).await;
    scripted_agent(&d, "first", &llm.base_url).await;
    let (agent, owner) = (
        agent_principal(&d, "first").await,
        owner_principal(&d).await,
    );
    let handle = handle_of(&d, agent).await;
    // Archive first, held open.
    let team = unit_under(&d, "held", None, "standing").await;
    let room = room_in(&d, "held-room", team, &[owner, agent]).await;
    let (tx, result) = held_archive(&d, team, OpenWork::Refuse).await;
    result.expect("nothing open yet");
    let ingest = {
        let d = &d;
        let handle = handle.clone();
        let owner_email = email_of(d, d.fixture.target.actor.user_id()).await;
        async move { request(d, room, &[(agent, handle)], "now", &owner_email).await }
    };
    let commit = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            pending(&d, room).await,
            NOTHING,
            "the ingest waits on the gate"
        );
        tx.commit().await.unwrap();
    };
    let ((superseded, ingested), ()) = tokio::join!(ingest, commit);
    assert!(
        superseded,
        "the held archive bumped the room's settings revision"
    );
    assert!(
        !ingested.accepted,
        "refused after the archive: {ingested:?}"
    );
    assert_eq!(pending(&d, room).await, NOTHING);
    let turns: i64 = d
        .count(&format!(
            "SELECT count(*) FROM room_turns WHERE company_id = $1 AND channel_id = '{room}'"
        ))
        .await;
    assert_eq!(turns, 0);
    // Ingest first.
    let team = unit_under(&d, "first-in", None, "standing").await;
    let room = room_in(&d, "first-in-room", team, &[owner, agent]).await;
    let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "queued").await;
    assert_eq!(
        pending(&d, room).await,
        Pending {
            discussions: 1,
            turns: 1
        }
    );
    assert_eq!(
        open_work(archive(&d, team, OpenWork::Refuse).await),
        (1, 0, true)
    );
    archive(&d, team, OpenWork::Cancel).await.unwrap();
    assert_eq!(
        turn_ends(&d, thread).await,
        vec![end("cancelled", "unit.archived")]
    );
    assert_eq!(pending(&d, room).await, NOTHING);
    // Both at once, on fresh rooms, the request from a second person: archive locks its own actor's
    // principal before the room's gate while a message checks its author's key after taking the
    // gate, so the archiving owner posting at the same moment is a lock inversion (both outcomes
    // fail one side whole; 09R-P04-B2-R1-F2, carried to p06), not the race under test here.
    let (poster, poster_email) = person(&d).await;
    let mut outcomes = Vec::new();
    for round in 0..6 {
        let team = unit_under(&d, &format!("race-{round}"), None, "standing").await;
        let room = room_in(
            &d,
            &format!("race-room-{round}"),
            team,
            &[owner, poster, agent],
        )
        .await;
        let barrier = tokio::sync::Barrier::new(2);
        let ingest = async {
            barrier.wait().await;
            request(&d, room, &[(agent, handle.clone())], "race", &poster_email).await
        };
        let archiving = async {
            barrier.wait().await;
            archive(&d, team, OpenWork::Cancel).await
        };
        let (ingested, archived_result) = tokio::join!(ingest, archiving);
        let (superseded, ingested) = ingested;
        archived_result.expect("cancel-and-archive");
        if let Some(message) = &ingested.inbound_message {
            let author: Option<Uuid> = sqlx::query_scalar(
                "SELECT author_principal_id FROM messages WHERE company_id = $1 AND id = $2",
            )
            .bind(d.fixture.target.company.as_uuid())
            .bind(message.canonical_id.as_uuid())
            .fetch_one(d.p().pool())
            .await
            .unwrap();
            assert_eq!(
                author,
                Some(poster),
                "round {round}: posted as the second person"
            );
        }
        outcomes.push(InboundRound {
            round,
            superseded,
            accepted: ingested.accepted,
        });
        assert!(archived(&d, team).await);
        assert_eq!(
            pending(&d, room).await,
            NOTHING,
            "round {round}: {ingested:?}"
        );
    }
    eprintln!("room archive inbound race outcomes: {outcomes:?}");
    assert_eq!(llm.finish().await.unwrap(), 0);
}

/// The first backend, other than `except`, waiting on a lock held by one of `holders`.
async fn waiting_on(d: &Deployment, holders: &[i32], except: Option<i32>) -> i32 {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let waiter: Option<i32> = sqlx::query_scalar(
                "SELECT pid FROM pg_stat_activity WHERE wait_event_type = 'Lock' \
                   AND pg_blocking_pids(pid) && $1 AND pid IS DISTINCT FROM $2 LIMIT 1",
            )
            .bind(holders)
            .bind(except)
            .fetch_optional(d.p().pool())
            .await
            .unwrap();
            if let Some(waiter) = waiter {
                return waiter;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no backend waited on {holders:?}"))
}

/// 09R-C005 item 2, accepted rather than reordered (p06 TASK "B1 decisions" 2): the archiving
/// owner posts into the room at the moment of the archive. Archive locks its actor's principal
/// before the room's gate; the post takes the gate shared, then its author key. Either side, or
/// both, may fail, and only whole: the archive by its lock budget (`DatabaseTimeout`, nothing
/// archived), the post as the deadlock victim (nothing stored). An archived room has nothing
/// pending whatever the order.
#[tokio::test]
async fn room_archive_competing_post_by_the_archiving_owner_fails_only_whole() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let llm = crate::services::test_support::scripted_scenario(vec![]).await;
    scripted_agent(&d, "first", &llm.base_url).await;
    let (agent, owner) = (
        agent_principal(&d, "first").await,
        owner_principal(&d).await,
    );
    let handle = handle_of(&d, agent).await;
    let owner_email = email_of(&d, d.fixture.target.actor.user_id()).await;
    let mut outcomes = Vec::new();
    // Rounds 0 to 3 force the collision on observed lock waits: a third transaction holds the
    // owner's principal row; the archive queues on it first, then the post (holding the room's
    // gate) queues behind; on release the archive takes the principal and waits on the gate the
    // post holds. Rounds 0-1 release at once (observed: the archive times out), rounds 2-3 hold on
    // (observed: the post is the deadlock victim); which fails is the server's timers' choice, so
    // only "something failed, whole" is asserted. Later rounds start both at once.
    for round in 0..8 {
        let team = unit_under(&d, &format!("own-{round}"), None, "standing").await;
        let room = room_in(&d, &format!("own-room-{round}"), team, &[owner, agent]).await;
        let forced = round < 4;
        let mut blocker = d.p().pool().begin().await.unwrap();
        let blocker_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *blocker)
            .await
            .unwrap();
        if forced {
            sqlx::query("SELECT id FROM principals WHERE company_id = $1 AND id = $2 FOR UPDATE")
                .bind(d.fixture.target.company.as_uuid())
                .bind(owner)
                .execute(&mut *blocker)
                .await
                .unwrap();
        }
        let (archive_queued, post_go) = (tokio::sync::Notify::new(), tokio::sync::Notify::new());
        let release = async {
            if forced {
                let archiving = waiting_on(&d, &[blocker_pid], None).await;
                post_go.notify_one();
                waiting_on(&d, &[blocker_pid, archiving], Some(archiving)).await;
                if round >= 2 {
                    // Held on: the post's deadlock timer starts well before the archive's wait on
                    // the gate, which tends to make the post the victim.
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
            } else {
                archive_queued.notified().await;
                post_go.notify_one();
            }
            blocker.commit().await.unwrap();
        };
        let posting = async {
            post_go.notified().await;
            let attempt = async || {
                try_ask_as(
                    &d,
                    room,
                    None,
                    &[(agent, handle.clone())],
                    "mine",
                    owner_email.clone(),
                )
                .await
            };
            match attempt().await {
                Err(AppError::Superseded(_)) => attempt().await,
                other => other,
            }
        };
        let archiving = async {
            archive_queued.notify_one();
            archive(&d, team, OpenWork::Cancel).await
        };
        let (posted, archived_result, ()) = tokio::join!(posting, archiving, release);
        let stored: i64 = d
            .count(&format!(
                "SELECT count(*) FROM thread_messages WHERE company_id = $1 AND channel_id = '{room}'"
            ))
            .await;
        let is_archived = archived(&d, team).await;
        if let Err(error) = &posted {
            assert!(
                error.to_string().contains("deadlock"),
                "round {round}: the post fails only as the deadlock victim: {error:?}"
            );
            assert_eq!(stored, 0, "round {round}: a failed post stores nothing");
        }
        if let Err(error) = &archived_result {
            assert!(
                matches!(error, AppError::DatabaseTimeout(_)),
                "round {round}: the archive fails only by its lock budget: {error:?}"
            );
        }
        let outcome = match (posted.is_ok(), archived_result.is_ok()) {
            (true, true) => "neither failed",
            (true, false) => "archive timed out",
            (false, true) => "post deadlocked",
            (false, false) => "both failed",
        };
        assert_eq!(is_archived, archived_result.is_ok(), "round {round}");
        if is_archived {
            assert_eq!(pending(&d, room).await, NOTHING, "round {round}");
        }
        if forced {
            assert_ne!(
                outcome, "neither failed",
                "round {round}: the forced order collides"
            );
        }
        outcomes.push((round, outcome));
    }
    eprintln!("archiving owner's own post race outcomes: {outcomes:?}");
    assert_eq!(llm.finish().await.unwrap(), 0);
}

/// One concurrent inbound round's outcome.
#[derive(Debug)]
#[expect(dead_code, reason = "read only through `Debug`, printed per round")]
struct InboundRound {
    round: usize,
    superseded: bool,
    accepted: bool,
}

/// One publication round's outcome.
#[derive(Debug)]
#[expect(dead_code, reason = "read only through `Debug`, printed per round")]
struct PublicationRound {
    round: usize,
    replies: i64,
    turn: TurnEnd,
    decision: Option<(String, Option<String>)>,
    successors: Vec<TurnEnd>,
}

/// `room_archive_competing_` against publication and admission (09R-P04-B2-R1-F1). Publication: the
/// first agent's answer addresses the second; once it is released, cancel-and-archive commits at a
/// milestone of the reply's path, as the p03 pause race does: the proposal staged, the decision
/// written with no message, the reply published, the successor queued. A reply exists exactly when
/// the turn completed with it before the archive; otherwise the turn ends `unit.archived`, any
/// decision ends `failed`/`authority_revoked` (the room fence), and no successor exists; a
/// successor that was queued ends `cancelled`/`unit.archived`, or completed if it answered first.
/// Admission: a queued turn is admitted by the engine while the archive arrives at staggered
/// offsets. Every round: the archive commits, nothing is pending, and no turn was queued and no
/// agent message stored after the archive.
#[tokio::test]
async fn room_archive_competing_admission_and_publication_never_queue_work_on_an_archived_room() {
    const MILESTONES: [&str; 4] = [
        "SELECT count(*) FROM channel_reply_proposals WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2 \
           AND message_id IS NOT NULL",
        "SELECT count(*) FROM room_turns AS successor JOIN room_turns AS mine \
           ON mine.company_id = successor.company_id AND mine.thread_id = successor.thread_id \
         WHERE mine.company_id = $1 AND mine.run_id = $2 AND successor.id <> mine.id",
    ];
    const ADMISSIONS: usize = 4;
    let d = Box::pin(Deployment::new(vec![])).await;
    let company = d.fixture.target.company.as_uuid();
    let mut exchanges = Vec::new();
    let mut helds = Vec::new();
    for _ in MILESTONES {
        let Held {
            exchange,
            arrival,
            release,
        } = held(LlmTurn::text(
            json!({"body": "Over to you", "mentions": ["agent SECOND"]}).to_string(),
        ));
        exchanges.push(exchange);
        helds.push((arrival, release));
    }
    // Admission rounds answer at once, if admitted before the archive.
    for _ in 0..ADMISSIONS {
        exchanges.push(noted());
    }
    let first_llm = crate::services::test_support::scripted_scenario(exchanges).await;
    // A successor admitted before the archive answers; it is cancelled or finishes, either way.
    let second_llm = crate::services::test_support::scripted_scenario(
        MILESTONES.iter().map(|_| noted()).collect(),
    )
    .await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let handle = handle_of(&d, first).await;
    let mut outcomes = Vec::new();
    for (round, (milestone, (arrival, release))) in MILESTONES.into_iter().zip(helds).enumerate() {
        let team = unit_under(&d, &format!("pub-{round}"), None, "standing").await;
        let room = room_in(
            &d,
            &format!("pub-room-{round}"),
            team,
            &[owner, first, second],
        )
        .await;
        let (thread, _) = ask(&d, room, &[(first, handle.clone())], "go").await;
        let done = std::sync::atomic::AtomicBool::new(false);
        let race = async {
            tokio::time::timeout(Duration::from_secs(20), arrival)
                .await
                .expect("the model call")
                .expect("barrier");
            let run: Uuid = sqlx::query_scalar(
                "SELECT run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2 \
                   AND run_id IS NOT NULL",
            )
            .bind(company)
            .bind(thread)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
            release.send(()).expect("release");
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
            archive(&d, team, OpenWork::Cancel)
                .await
                .expect("cancel-and-archive");
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let ended = d.run_until("the round settled", async || {
            done.load(std::sync::atomic::Ordering::SeqCst)
                && pending(&d, room).await == NOTHING
                && d.count(&format!(
                    "SELECT count(*) FROM channel_reply_decisions AS decision JOIN room_turns AS turn \
                       ON turn.company_id = decision.company_id AND turn.run_id = decision.run_id \
                     WHERE decision.company_id = $1 AND turn.thread_id = '{thread}' \
                       AND decision.state IN ('pending', 'claimed')"
                ))
                .await
                    == 0
        });
        Box::pin(async { tokio::join!(ended, race) }).await;
        let ends = turn_ends(&d, thread).await;
        let run = turn_runs(&d, thread).await[0].run_id.unwrap();
        let replies: i64 = d
            .count(&format!(
                "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 \
                   AND run_id = '{run}' AND message_id IS NOT NULL"
            ))
            .await;
        let decision: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT state, diagnostic_code FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2",
        )
        .bind(company)
        .bind(run)
        .fetch_optional(d.p().pool())
        .await
        .unwrap();
        let mut ends = ends.into_iter();
        let turn = ends.next().expect("the first agent's turn");
        let successors: Vec<TurnEnd> = ends.collect();
        if replies == 1 {
            assert_eq!(turn, end("completed", "room.replied"), "round {round}");
            assert!(
                successors
                    .iter()
                    .all(|successor| *successor == end("cancelled", "unit.archived")
                        || *successor == end("completed", "room.replied")),
                "round {round}: {successors:?}"
            );
        } else {
            assert_eq!(replies, 0, "round {round}");
            assert_eq!(turn, end("cancelled", "unit.archived"), "round {round}");
            assert!(successors.is_empty(), "round {round}: {successors:?}");
            if let Some(decision) = &decision {
                assert_eq!(
                    (decision.0.as_str(), decision.1.as_deref()),
                    ("failed", Some("authority_revoked")),
                    "round {round}: the room fence refused the held reply"
                );
            }
        }
        assert_eq!(queued_after_archive(&d, room).await, 0, "round {round}");
        assert_eq!(
            agent_messages_after_archive(&d, room).await,
            0,
            "round {round}"
        );
        outcomes.push(PublicationRound {
            round,
            replies,
            turn,
            decision,
            successors,
        });
    }
    eprintln!("room archive publication race outcomes: {outcomes:#?}");
    // Admission of a queued turn against the archive.
    for round in 0..ADMISSIONS {
        let team = unit_under(&d, &format!("adm-{round}"), None, "standing").await;
        let room = room_in(&d, &format!("adm-room-{round}"), team, &[owner, first]).await;
        ask(&d, room, &[(first, handle.clone())], "queued").await;
        let done = std::sync::atomic::AtomicBool::new(false);
        let race = async {
            tokio::time::sleep(Duration::from_millis(20 * round as u64)).await;
            archive(&d, team, OpenWork::Cancel)
                .await
                .expect("cancel-and-archive");
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let ended = d.run_until("the round settled", async || {
            done.load(std::sync::atomic::Ordering::SeqCst) && pending(&d, room).await == NOTHING
        });
        Box::pin(async { tokio::join!(ended, race) }).await;
        assert_eq!(queued_after_archive(&d, room).await, 0, "round {round}");
        assert_eq!(
            agent_messages_after_archive(&d, room).await,
            0,
            "round {round}"
        );
    }
    drop(second_llm);
}

/// `room_archive_competing_` cancel-and-archive against the other stoppers of a discussion
/// (09R-P04-D2-R1-F2 item 2), each held open on its own connection while the other arrives. Sweep
/// first: the archive waits on the company row, then finds the discussion `expired` and archives.
/// Archive first: the sweep waits, then finds nothing open. Pause first: the discussion keeps
/// `room.paused` and the archive commits. Archive first: the pause waits, then is refused
/// `UnitArchived`. Every discussion ends with exactly one reason.
#[tokio::test]
async fn room_archive_competing_cancel_and_the_sweep_or_a_pause_end_the_discussion_once() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let llm = first_agent(&d, 4).await;
    let (agent, owner) = (
        agent_principal(&d, "first").await,
        owner_principal(&d).await,
    );
    let handle = handle_of(&d, agent).await;
    let company = d.fixture.target.company;
    // An open discussion over a finished turn, in its own unit.
    let reopened = async |slug: &str| -> (Uuid, Uuid, Uuid, Uuid) {
        let team = unit_under(&d, slug, None, "standing").await;
        let room = room_in(&d, &format!("{slug}-room"), team, &[owner, agent]).await;
        let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "go").await;
        Box::pin(d.run_until("the turn answered", async || {
            turn_ends(&d, thread).await == vec![end("completed", "room.replied")]
        }))
        .await;
        let discussion = discussions(&d, thread).await[0].id;
        reopen(&d, discussion).await;
        sqlx::query(
            "UPDATE room_discussions SET deadline = created_at + interval '1 millisecond' \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(company.as_uuid())
        .bind(discussion)
        .execute(d.p().pool())
        .await
        .unwrap();
        (team, room, thread, discussion)
    };
    // Sweep first.
    let (team, _, thread, discussion) = reopened("sweep-first").await;
    let mut sweeping = d.p().pool().begin().await.unwrap();
    assert!(
        crate::adapters::persistence::workflow::room_turns::expire_discussion_on(
            &mut sweeping,
            company,
            discussion,
        )
        .await
        .unwrap()
    );
    let (archived_result, ()) = tokio::join!(archive(&d, team, OpenWork::Cancel), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!archived(&d, team).await, "the archive waits on the sweep");
        sweeping.commit().await.unwrap();
    });
    archived_result.expect("archives after the sweep");
    assert_eq!(
        stopped(&d, thread).await,
        ("expired".into(), Some("room.deadline".into()))
    );
    // Archive first.
    let (team, _, thread, discussion) = reopened("archive-first").await;
    let (tx, result) = held_archive(&d, team, OpenWork::Cancel).await;
    result.expect("cancel-and-archive");
    let pool = d.p().pool().clone();
    let sweep = tokio::spawn(async move {
        let mut tx = pool.begin().await.unwrap();
        let swept = crate::adapters::persistence::workflow::room_turns::expire_discussion_on(
            &mut tx, company, discussion,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        swept
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!sweep.is_finished(), "the sweep waits on the archive");
    tx.commit().await.unwrap();
    assert!(!sweep.await.unwrap(), "nothing left to expire");
    assert_eq!(
        stopped(&d, thread).await,
        ("cancelled".into(), Some("unit.archived".into()))
    );
    // Pause first.
    let (team, room, thread, _) = reopened("pause-first").await;
    set_paused(&d, room, thread, true).await.unwrap();
    archive(&d, team, OpenWork::Cancel)
        .await
        .expect("archives after the pause");
    assert_eq!(
        stopped(&d, thread).await,
        ("cancelled".into(), Some("room.paused".into()))
    );
    // Archive first, the pause arriving.
    let (team, room, thread, _) = reopened("archive-then-pause").await;
    let (tx, result) = held_archive(&d, team, OpenWork::Cancel).await;
    result.expect("cancel-and-archive");
    let p = d.p().clone();
    let actor = d.fixture.target.actor;
    let pausing = tokio::spawn(async move {
        ChannelPersistence::set_room_thread_paused(&p, actor, company.as_uuid(), room, thread, true)
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!pausing.is_finished(), "the pause waits on the archive");
    tx.commit().await.unwrap();
    assert!(matches!(
        pausing.await.unwrap(),
        Err(AppError::UnitArchived)
    ));
    assert_eq!(
        stopped(&d, thread).await,
        ("cancelled".into(), Some("unit.archived".into()))
    );
    assert_eq!(llm.finish().await.unwrap(), 4);
}

/// D2.4 at the function itself (09R-P04-B2-R1-F3 item 1): `room_enqueue_turns` is reached in
/// production only past routing (inbound) and the room fence (successors), both of which an archive
/// already stops, so it is called directly here, in a transaction that is rolled back, with the
/// room's unit archived in it. A human request records its turn refused `unit.archived` and opens no
/// discussion; a successor in an open discussion is refused `unit.archived`; a successor in a
/// discussion already stopped keeps that discussion's own reason. Declared stand-in: each call's
/// earlier turn rows are deleted with triggers off for that one statement (the settled-turn guard
/// forbids it), and triggers are back on for the call.
#[tokio::test]
async fn room_lifecycle_enqueue_on_an_archived_unit_refuses_a_request_and_a_successor() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let first_llm = crate::services::test_support::scripted_scenario(vec![answering(
        crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "Over to you", "mentions": ["agent SECOND"]}).to_string()),
            0,
        ),
    )])
    .await;
    let second_llm = crate::services::test_support::scripted_scenario(vec![noted()]).await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let team = unit_under(&d, "team", None, "standing").await;
    let room = room_in(&d, "direct", team, &[owner, first, second]).await;
    let (thread, _) = ask(&d, room, &[(first, handle_of(&d, first).await)], "go").await;
    Box::pin(d.run_until("both turns answered", async || {
        turn_ends(&d, thread).await
            == vec![
                end("completed", "room.replied"),
                end("completed", "room.replied"),
            ]
    }))
    .await;
    let company = d.fixture.target.company.as_uuid();
    let intents: Vec<Uuid> = sqlx::query_scalar(
        "SELECT intent_id FROM room_turns WHERE company_id = $1 AND thread_id = $2 ORDER BY sequence",
    )
    .bind(company)
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    let (request, successor) = (intents[0], intents[1]);
    let discussion = discussions(&d, thread).await[0].id;
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query(
        "UPDATE departments SET archived_at = clock_timestamp(), \
           archived_by = '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(team)
    .execute(&mut *tx)
    .await
    .unwrap();
    let forget = async |tx: &mut sqlx::Transaction<'static, sqlx::Postgres>, intent: Uuid| {
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut **tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM room_turns WHERE company_id = $1 AND intent_id = $2")
            .bind(company)
            .bind(intent)
            .execute(&mut **tx)
            .await
            .unwrap();
        sqlx::query("SET LOCAL session_replication_role = origin")
            .execute(&mut **tx)
            .await
            .unwrap();
    };
    let enqueue = async |tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
                         intent: Uuid,
                         inherited: Option<Uuid>|
           -> Vec<TurnEnd> {
        sqlx::query("SELECT room_enqueue_turns($1, $2, $3)")
            .bind(company)
            .bind(intent)
            .bind(inherited)
            .execute(&mut **tx)
            .await
            .unwrap();
        sqlx::query_as(
            "SELECT state, reason FROM room_turns WHERE company_id = $1 AND intent_id = $2 ORDER BY id",
        )
        .bind(company)
        .bind(intent)
        .fetch_all(&mut **tx)
        .await
        .unwrap()
    };
    let discussions_in = async |tx: &mut sqlx::Transaction<'static, sqlx::Postgres>| -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM room_discussions WHERE company_id = $1 AND thread_id = $2",
        )
        .bind(company)
        .bind(thread)
        .fetch_one(&mut **tx)
        .await
        .unwrap()
    };
    // A human request.
    forget(&mut tx, request).await;
    assert_eq!(
        enqueue(&mut tx, request, None).await,
        vec![end("refused", "unit.archived")]
    );
    assert_eq!(discussions_in(&mut tx).await, 1, "no discussion opened");
    // A successor in an open discussion.
    sqlx::query(
        "UPDATE room_discussions SET state = 'open', stop_reason = NULL, closed_at = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(discussion)
    .execute(&mut *tx)
    .await
    .unwrap();
    forget(&mut tx, successor).await;
    assert_eq!(
        enqueue(&mut tx, successor, Some(discussion)).await,
        vec![end("refused", "unit.archived")]
    );
    // A successor in a discussion already stopped keeps its reason.
    sqlx::query(
        "UPDATE room_discussions SET state = 'exhausted', stop_reason = 'room.token_limit', \
           closed_at = clock_timestamp() WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(discussion)
    .execute(&mut *tx)
    .await
    .unwrap();
    forget(&mut tx, successor).await;
    assert_eq!(
        enqueue(&mut tx, successor, Some(discussion)).await,
        vec![end("refused", "room.token_limit")]
    );
    tx.rollback().await.unwrap();
    assert_eq!(first_llm.finish().await.unwrap(), 1);
    assert_eq!(second_llm.finish().await.unwrap(), 1);
}

/// A goal recorded only by a discussion cannot be deleted (09R-P04-B2-R1-F3 item 2): the delete
/// guard names `room_discussions`, so the refusal is the guard's message, not the foreign key.
/// Declared stand-in: the discussion's goal is set by SQL (through its live-goal trigger), so no
/// run records the goal.
#[tokio::test]
async fn room_lifecycle_a_goal_recorded_by_a_discussion_cannot_be_deleted() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let llm = first_agent(&d, 1).await;
    let (agent, owner) = (
        agent_principal(&d, "first").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "guarded", &[owner, agent]).await;
    let (thread, _) = ask(&d, room, &[(agent, handle_of(&d, agent).await)], "go").await;
    Box::pin(d.run_until("the turn answered", async || {
        turn_ends(&d, thread).await == vec![end("completed", "room.replied")]
    }))
    .await;
    let goal = unit_under(&d, "later", None, "goal").await;
    sqlx::query(
        "UPDATE room_discussions SET goal_unit_id = $3 WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .bind(goal)
    .execute(d.p().pool())
    .await
    .unwrap();
    let runs: i64 = d
        .count(&format!(
            "SELECT count(*) FROM workflow_runs WHERE company_id = $1 AND goal_unit_id = '{goal}'"
        ))
        .await;
    assert_eq!(runs, 0, "only the discussion records the goal");
    let refused = crate::adapters::persistence::test_support::department_use_cases(d.p())
        .delete_department(
            d.fixture.target.actor.user_id(),
            d.fixture.target.company.as_uuid(),
            DepartmentId::new(goal),
        )
        .await;
    assert!(
        matches!(&refused, Err(AppError::Conflict(message)) if message.contains("recorded for it as a goal")),
        "{refused:?}"
    );
    assert_eq!(llm.finish().await.unwrap(), 1);
}
