//! Plan 09 p04 B1 `room_budget_competing_*` (gate 09R-P04-D1 r4 D1.6, verification plan): the
//! allowance's refusal is a writer of discussion and turn state beside the deadline sweep and a
//! pause, so each pair runs on two connections behind a barrier and exactly one terminal state
//! wins; and a crashed call's reservation stays charged while a retry reserves anew.
//!
//! Declared stand-in, as for the two reservers above: the reserving side is the production check
//! (`token_budget::discussion_on`) in a transaction that first takes the company row, as every
//! reserve path does, on a discussion reopened over a finished turn, rather than a live model step.
use super::*;
use crate::adapters::persistence::workflow::token_budget::{
    DiscussionTokens, discussion_on, room_tokens_left_on,
};

/// Take the company row as a reserve path does, then judge `reservation`; the caller commits.
async fn refusing(
    d: &Deployment,
    scope: crate::application::workflow::activation::ActivationRequest,
    reservation: u64,
) -> (sqlx::Transaction<'static, sqlx::Postgres>, DiscussionTokens) {
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(scope.company.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    let verdict = discussion_on(&mut tx, scope, reservation).await.unwrap();
    (tx, verdict)
}

/// Put the discussion's deadline behind it, so the sweep finds it due.
async fn overdue(d: &Deployment, discussion: Uuid) {
    sqlx::query(
        "UPDATE room_discussions SET deadline = created_at + interval '1 millisecond' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(discussion)
    .execute(d.p().pool())
    .await
    .unwrap();
}

/// The deadline sweep of one discussion in its own committed transaction.
async fn sweep(
    pool: sqlx::PgPool,
    company: crate::domain::workflow::CompanyId,
    discussion: Uuid,
) -> bool {
    let mut tx = pool.begin().await.unwrap();
    let swept = crate::adapters::persistence::workflow::room_turns::expire_discussion_on(
        &mut tx, company, discussion,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    swept
}

/// The refusal and the deadline sweep, in both orders. Refusal first: the sweep waits on the
/// company row, then finds nothing open and does nothing; the discussion stays `exhausted` with
/// `room.token_limit`. Sweep first: the refusal waits, then finds the discussion `expired` by the
/// deadline and reports it as stopped by something else (09R-P04-B1-R1-S1), never as the token
/// limit and without writing.
#[tokio::test]
async fn room_budget_competing_refusal_and_deadline_sweep_end_the_discussion_once() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let _llm = first_agent(&d, 1).await;
    let Reopened {
        company,
        thread,
        discussion,
        scope,
        ..
    } = reopened(&d, "sweep").await;
    // Refusal first.
    overdue(&d, discussion).await;
    let (tx, verdict) = refusing(&d, scope, 1_000_000).await;
    assert_eq!(verdict, DiscussionTokens::Refused);
    let swept = tokio::spawn(sweep(d.p().pool().clone(), company, discussion));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!swept.is_finished(), "the sweep waits on the company row");
    tx.commit().await.unwrap();
    assert!(
        !swept.await.unwrap(),
        "the sweep finds nothing left to expire"
    );
    assert_eq!(
        stopped(&d, thread).await,
        ("exhausted".into(), Some("room.token_limit".into()))
    );
    // Sweep first, holding its transaction while the reserver arrives.
    reopen(&d, discussion).await;
    overdue(&d, discussion).await;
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
    let pool = d.p().pool().clone();
    let reserving = tokio::spawn(async move {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
            .bind(scope.company.as_uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
        let verdict = discussion_on(&mut tx, scope, 1_000_000).await.unwrap();
        tx.commit().await.unwrap();
        verdict
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!reserving.is_finished(), "the reserver waits on the sweep");
    sweeping.commit().await.unwrap();
    assert_eq!(reserving.await.unwrap(), DiscussionTokens::Stopped);
    assert_eq!(
        stopped(&d, thread).await,
        ("expired".into(), Some("room.deadline".into()))
    );
}

/// The refusal and a pause of the thread, in both orders. Refusal first: the pause waits on the
/// company row, then commits; the discussion keeps `exhausted`/`room.token_limit` (the pause
/// cancels only open discussions) and the thread is paused. Pause first: the discussion is
/// `cancelled`/`room.paused`, and a reserver then gets `Stopped`, not the token limit.
#[tokio::test]
async fn room_budget_competing_refusal_and_pause_end_the_discussion_once() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let _llm = first_agent(&d, 1).await;
    let Reopened {
        company,
        room,
        thread,
        discussion,
        scope,
        ..
    } = reopened(&d, "pause").await;
    let actor = d.fixture.target.actor;
    let pause = |paused: bool| {
        let p = d.p().clone();
        tokio::spawn(async move {
            ChannelPersistence::set_room_thread_paused(
                &p,
                actor,
                company.as_uuid(),
                room,
                thread,
                paused,
            )
            .await
        })
    };
    let (tx, verdict) = refusing(&d, scope, 1_000_000).await;
    assert_eq!(verdict, DiscussionTokens::Refused);
    let pausing = pause(true);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!pausing.is_finished(), "the pause waits on the company row");
    tx.commit().await.unwrap();
    pausing
        .await
        .unwrap()
        .expect("the pause commits after the refusal");
    assert_eq!(
        stopped(&d, thread).await,
        ("exhausted".into(), Some("room.token_limit".into()))
    );
    // Pause first.
    pause(false).await.unwrap().expect("resume");
    reopen(&d, discussion).await;
    pause(true).await.unwrap().expect("pause");
    assert_eq!(
        stopped(&d, thread).await,
        ("cancelled".into(), Some("room.paused".into()))
    );
    let (tx, verdict) = refusing(&d, scope, 1_000_000).await;
    assert_eq!(verdict, DiscussionTokens::Stopped);
    tx.commit().await.unwrap();
    assert_eq!(
        stopped(&d, thread).await,
        ("cancelled".into(), Some("room.paused".into())),
        "a stopped discussion is never rewritten"
    );
}

/// Crash and retry accounting on an open discussion (D1.6: "an unsettled reservation stays charged
/// at its reserved amount and a retry makes a new reservation"). A call that reserved and never
/// settled (its process crashed) keeps its full reservation charged; its retry is judged against
/// what is left after it and, once admitted, is charged in addition; a call that no longer fits
/// what both leave stops the discussion.
#[tokio::test]
async fn room_budget_a_crashed_reservation_stays_charged_and_a_retry_reserves_anew() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let _llm = first_agent(&d, 1).await;
    let Reopened {
        company,
        thread,
        root,
        discussion,
        scope,
        ..
    } = reopened(&d, "crash").await;
    let left = async || {
        room_tokens_left_on(
            &mut d.p().pool().acquire().await.unwrap(),
            company,
            discussion,
        )
        .await
        .unwrap()
    };
    let before = left().await;
    assert!(before > 100_000, "{before}");
    // The crashed call: reserved, never settled.
    let mut crashed = d.p().pool().begin().await.unwrap();
    assert_eq!(
        discussion_on(&mut crashed, scope, 30_000).await.unwrap(),
        DiscussionTokens::Fits
    );
    reserve_row(&mut crashed, company.as_uuid(), root, 30_000).await;
    crashed.commit().await.unwrap();
    assert_eq!(
        left().await,
        before - 30_000,
        "the crashed call stays charged"
    );
    // Its retry is a new reservation, charged in addition.
    let mut retry = d.p().pool().begin().await.unwrap();
    assert_eq!(
        discussion_on(&mut retry, scope, 40_000).await.unwrap(),
        DiscussionTokens::Fits
    );
    reserve_row(&mut retry, company.as_uuid(), root, 40_000).await;
    retry.commit().await.unwrap();
    let after = left().await;
    assert_eq!(after, before - 70_000, "the retry is charged in addition");
    assert_eq!(
        stopped(&d, thread).await,
        ("open".into(), None),
        "both fit; the discussion stays open"
    );
    // A call one token over what both leave stops it.
    let mut over = d.p().pool().begin().await.unwrap();
    assert_eq!(
        discussion_on(&mut over, scope, after + 1).await.unwrap(),
        DiscussionTokens::Refused
    );
    over.commit().await.unwrap();
    assert_eq!(
        stopped(&d, thread).await,
        ("exhausted".into(), Some("room.token_limit".into()))
    );
    assert_eq!(left().await, after, "a refusal reserves nothing");
}
