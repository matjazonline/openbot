//! `room_notification_competing_`: production projection/open of a room-mention notice racing the
//! recipient's removal from the room roster, in both company-lock orders (09R-P02-B2-R1-F2; the
//! direct-message sibling is `direct_thread_notification_competing_…`).
use super::*;
use crate::application::notification::{
    ClaimedNotificationEvent, NotificationProjectionCommit, NotificationProjectionCommitOutcome,
};
use crate::entities::notification::{NotificationId, NotificationProjection};
use crate::transport::WorkerId;
use std::{future::Future, pin::Pin, time::Duration};
use tokio::task::JoinSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum First {
    Action,
    Removal,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Project,
    Open,
}
enum Action {
    Project {
        claimed: Box<ClaimedNotificationEvent>,
        expected: Box<NotificationProjection>,
    },
    Open(NotificationId),
}
enum Outcome {
    Project(AppResult<NotificationProjectionCommitOutcome>),
    Open(AppResult<String>),
    Removal(AppResult<()>),
}

struct Case {
    f: Departments,
    _database: crate::adapters::persistence::test_support::OwnDatabase,
    user: Uuid,
    recipient: PrincipalId,
    room: Uuid,
    thread: Uuid,
}

async fn case() -> Option<Case> {
    let (database, f) = isolated().await?;
    let (user, recipient) = teammate(f.pool(), f.company, "member").await;
    let lounge = room(
        &f,
        "racing",
        f.root_id().await,
        &[f.member_principal, recipient],
    )
    .await;
    let (thread, _) = Box::pin(mention(&f, lounge.id, f.member, &[recipient], None, None)).await;
    Some(Case {
        f,
        _database: database,
        user,
        recipient,
        room: lounge.id,
        thread,
    })
}

async fn prepare(case: &Case, kind: Kind) -> Action {
    let f = &case.f;
    match kind {
        Kind::Project => {
            let mut claimed = f
                .persistence
                .claim_notification_events(WorkerId::random(), Duration::from_secs(30), 1)
                .await
                .unwrap();
            assert_eq!(claimed.len(), 1);
            let claimed = claimed.remove(0);
            let expected = f
                .persistence
                .resolve_notification_projection(&claimed.event)
                .await
                .unwrap();
            Action::Project {
                claimed: Box::new(claimed),
                expected: Box::new(expected),
            }
        }
        Kind::Open => {
            Box::pin(project(f)).await;
            let page = f
                .persistence
                .list_notifications(f.company, case.user, case.recipient, &[case.room])
                .await
                .unwrap();
            Action::Open(page.items[0].id)
        }
    }
}

fn start_action(set: &mut JoinSet<Outcome>, case: &Case, action: Action) {
    let store = case.f.persistence.clone();
    let (company, user, recipient, room) = (case.f.company, case.user, case.recipient, case.room);
    // Erase the production operation future before Tokio adds its task/drop machinery.
    let work: Pin<Box<dyn Future<Output = Outcome> + Send>> = Box::pin(async move {
        match action {
            Action::Project { claimed, expected } => Outcome::Project(
                store
                    .commit_notification_projection(NotificationProjectionCommit {
                        fence: &claimed.lease,
                        expected: &expected,
                        email: None,
                        agent_message_key: None,
                        agent_recipient: None,
                        escalation_ack_hours: Default::default(),
                    })
                    .await
                    .map(|result| result.0),
            ),
            Action::Open(id) => Outcome::Open(
                store
                    .open_notification(company, user, recipient, &[room], id)
                    .await,
            ),
        }
    });
    set.spawn(work);
}

fn start_removal(set: &mut JoinSet<Outcome>, case: &Case) {
    let use_cases = channels(&case.f);
    let (owner, company, room, recipient) =
        (case.f.owner, case.f.company, case.room, case.recipient);
    let work: Pin<Box<dyn Future<Output = Outcome> + Send>> = Box::pin(async move {
        Outcome::Removal(
            use_cases
                .change_room_roster(
                    owner,
                    company,
                    room,
                    crate::application::ports::channel::RoomRosterChange::Remove(recipient),
                )
                .await,
        )
    });
    set.spawn(work);
}

async fn waiting(f: &Departments, count: i64) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                  WHERE datname=current_database() AND wait_event_type='Lock'",
            )
            .fetch_one(f.pool())
            .await
            .unwrap();
            if waiting >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the contenders reached the company lock");
}

async fn finish(set: &mut JoinSet<Outcome>) -> Vec<Outcome> {
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        let mut results = Vec::new();
        while let Some(result) = set.join_next().await {
            results.push(result.expect("production contender did not panic"));
        }
        results
    })
    .await;
    match result {
        Ok(results) => results,
        Err(_) => {
            set.shutdown().await;
            panic!("contenders must complete without deadlock or lock-timeout victims");
        }
    }
}

fn race(first: First, kind: Kind) -> Pin<Box<dyn Future<Output = ()>>> {
    Box::pin(async move {
        let Some(case) = case().await else {
            return;
        };
        let f = &case.f;
        let action = prepare(&case, kind).await;
        let mut barrier = f.pool().begin().await.unwrap();
        sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
            .bind(f.company)
            .execute(&mut *barrier)
            .await
            .unwrap();
        let mut set = JoinSet::new();
        match first {
            First::Action => {
                start_action(&mut set, &case, action);
                waiting(f, 1).await;
                start_removal(&mut set, &case);
            }
            First::Removal => {
                start_removal(&mut set, &case);
                waiting(f, 1).await;
                start_action(&mut set, &case, action);
            }
        }
        waiting(f, 2).await;
        barrier.commit().await.unwrap();
        let href = format!(
            "/ui?company_id={}&channel_id={}&thread_id={}",
            f.company, case.room, case.thread
        );
        let results = finish(&mut set).await;
        assert_eq!(results.len(), 2);
        for result in results {
            match result {
                Outcome::Removal(result) => result.expect("removal commits in both orders"),
                Outcome::Project(result) => assert_eq!(
                    result.expect("projection must not abort"),
                    if first == First::Action {
                        NotificationProjectionCommitOutcome::Applied
                    } else {
                        NotificationProjectionCommitOutcome::Stale
                    },
                    "{first:?} {kind:?}"
                ),
                Outcome::Open(result) => {
                    if first == First::Action {
                        assert_eq!(result.unwrap(), href);
                    } else {
                        assert!(
                            matches!(result, Err(AppError::NotFound(_) | AppError::Conflict(_))),
                            "current-authority refusal: {result:?}"
                        );
                    }
                }
            }
        }
        // Whatever won, the removed member holds no active notice.
        let states: Vec<String> = sqlx::query_scalar(
            "SELECT state FROM notifications WHERE company_id=$1 AND source_kind='room_mention'",
        )
        .bind(f.company)
        .fetch_all(f.pool())
        .await
        .unwrap();
        if kind == Kind::Open || first == First::Action {
            assert_eq!(states, vec!["withdrawn".to_string()], "{first:?} {kind:?}");
        } else {
            assert!(states.is_empty(), "a stale projection writes nothing");
            sqlx::query(
                "UPDATE notification_events SET available_at=clock_timestamp() \
                  WHERE company_id=$1 AND status='pending'",
            )
            .bind(f.company)
            .execute(f.pool())
            .await
            .unwrap();
            Box::pin(project(f)).await;
            let active: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM notifications WHERE company_id=$1 AND state='active'",
            )
            .bind(f.company)
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert_eq!(active, 0);
        }
    })
}

#[tokio::test]
async fn room_notification_competing_projection_and_roster_removal_finish_in_both_lock_orders() {
    race(First::Action, Kind::Project).await;
    race(First::Removal, Kind::Project).await;
}

#[tokio::test]
async fn room_notification_competing_open_and_roster_removal_finish_in_both_lock_orders() {
    race(First::Action, Kind::Open).await;
    race(First::Removal, Kind::Open).await;
}
