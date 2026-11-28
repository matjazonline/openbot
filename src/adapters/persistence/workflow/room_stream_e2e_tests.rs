//! `room_stream_` (09R-P05-D1 r4 D1.5, F4, F6, R2-F2): the open thread's stream over the
//! production listener (`run_mailbox_event_listener` on the database's `thread_activity`
//! notifications): a real turn transition and a real pause each arrive as an `activity` event
//! carrying the changed room fragment, an unchanged part is not re-sent, and a reader who loses
//! the room gets one `access` event and the close.
use super::*;
use crate::adapters::http::routes::ui::stream_tests::Frames;
use crate::application::ports::channel::RoomRosterChange;
use crate::infra::events::{MailboxEvent, ThreadScope};

/// The production bridge from database notifications to the in-process mailbox events.
struct Listener {
    stop: tokio::sync::broadcast::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl Listener {
    async fn start(d: &Deployment, site: &Site) -> Self {
        let (stop, stopped) = tokio::sync::broadcast::channel(1);
        let task = tokio::spawn(crate::infra::events::run_mailbox_event_listener(
            d.p().pool().clone(),
            site.web.events.clone(),
            crate::services::inbound_event_worker::InboundEventWakeups::new(),
            stopped,
        ));
        // The listener announces itself with a resync once it listens.
        let mut events = site.web.events.subscribe();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if matches!(events.recv().await, Ok(MailboxEvent::Resync)) {
                    return;
                }
            }
        })
        .await
        .expect("the listener started");
        Self { stop, task }
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        let _ = tokio::time::timeout(Duration::from_secs(5), self.task).await;
    }
}

fn stream_path(site: &Site, inbox: &str, thread: Uuid) -> String {
    format!(
        "/ui/events?company_id={}&{inbox}&thread_id={thread}",
        site.company
    )
}

/// Activity frames until one whose data satisfies `wanted`.
async fn activity_until(frames: &mut Frames, wanted: impl Fn(&str) -> bool) -> String {
    loop {
        let frame = frames.next_named("activity").await;
        if wanted(&frame.data) {
            return frame.data;
        }
    }
}

#[tokio::test]
async fn room_stream_turn_transitions_and_a_pause_arrive_and_unchanged_parts_are_not_resent() {
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "Streamed answer"}).to_string(),
    )]))
    .await;
    let site = Site::on(&d).await;
    let listener = Listener::start(&d, &site).await;
    let member = site.principal(&d, site.member).await;
    let (assistant, owner) = (
        agent_principal(&d, "assistant").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "live", &[owner, member, assistant]).await;
    let (thread, request) = ask(
        &d,
        room,
        &[(assistant, handle_of(&d, assistant).await)],
        "stream this",
    )
    .await;
    let response = site
        .get(
            site.member,
            &stream_path(&site, &format!("channel_id={room}"), thread),
            false,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut frames = Frames::of(response);
    // The connect sends every room part once.
    let first = frames.next_named("activity").await.data;
    assert!(
        first.contains(&format!(r#"id="room-turns-{request}""#))
            && first.contains(r#"data-turn-state="queued""#),
        "{first}"
    );
    assert!(first.contains(r#"id="room-pause""#) && first.contains(r#"data-paused="false""#));
    assert!(first.contains(r#"id="room-discussions""#));
    assert!(first.contains(r#"id="room-live-note""#));
    assert!(
        first.contains(r#"hx-swap-oob="#),
        "room parts swap out of band"
    );
    // A wake that changed nothing re-sends no room part.
    site.web
        .events
        .publish(MailboxEvent::ActivityChanged(ThreadScope {
            thread_id: thread,
            target: AddressTarget::Desk(room),
            company_id: site.company,
        }));
    let quiet = frames.next_named("activity").await.data;
    assert!(!quiet.contains("room-turns-"), "{quiet}");
    assert!(!quiet.contains(r#"id="room-pause""#), "{quiet}");

    // A real turn transition: the engine admits, runs and settles the turn; its state changes
    // notify `thread_activity`, and the chip arrives replied.
    Box::pin(d.run_until("the turn completed", async || {
        d.count("SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'completed'")
            .await
            == 1
    }))
    .await;
    let replied = activity_until(&mut frames, |data| {
        data.contains(&format!(r#"id="room-turns-{request}""#))
            && data.contains(r#"data-turn-state="replied""#)
    })
    .await;
    assert!(replied.contains("Replied"), "{replied}");

    // A real pause through the route notifies through `room_threads_activity`.
    let banner = page(
        site.post(
            site.owner,
            &format!("/ui/rooms/{room}/threads/{thread}/pause"),
            &[("company_id", site.company.to_string())],
        )
        .await,
    )
    .await;
    assert!(banner.contains(r#"data-paused="true""#));
    let paused = activity_until(&mut frames, |data| data.contains(r#"id="room-pause""#)).await;
    assert!(paused.contains(r#"data-paused="true""#), "{paused}");
    assert!(
        !paused.contains(&format!(r#"id="room-turns-{request}""#)),
        "the settled chip is not re-sent: {paused}"
    );

    // The member leaves the room: the next wake ends the stream with one `access` event, and a
    // reconnect is not found.
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        site.company,
        room,
        RoomRosterChange::Remove(crate::entities::transport::PrincipalId::new(member)),
    )
    .await
    .unwrap();
    site.web
        .events
        .publish(MailboxEvent::ActivityChanged(ThreadScope {
            thread_id: thread,
            target: AddressTarget::Desk(room),
            company_id: site.company,
        }));
    // Frames already buffered before the removal are drained first.
    loop {
        let frame = frames.next().await;
        if frame.event == "access" {
            assert!(
                frame
                    .data
                    .contains("You no longer have access to this room.")
            );
            assert!(
                frame
                    .data
                    .contains(r#"<div id="room-pause" hx-swap-oob="delete">"#)
            );
            break;
        }
    }
    frames.expect_closed().await;
    let reconnect = site
        .get(
            site.member,
            &stream_path(&site, &format!("channel_id={room}"), thread),
            false,
        )
        .await;
    assert_eq!(reconnect.status(), StatusCode::NOT_FOUND);
    listener.stop().await;
}

/// A reader that cannot find out (a database error), as opposed to a refusal.
struct FailingActivity;

#[async_trait::async_trait]
impl crate::application::thread_activity::ThreadActivityReader for FailingActivity {
    async fn inspectable_runs(
        &self,
        _: Uuid,
        _: Uuid,
        _: &[Uuid],
    ) -> AppResult<std::collections::HashSet<Uuid>> {
        Err(AppError::Database("stand-in failure".into()))
    }
    async fn thread_runs(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
    ) -> AppResult<crate::application::thread_activity::ThreadRuns> {
        Err(AppError::Database("stand-in failure".into()))
    }
    async fn thread_activity(
        &self,
        _: Uuid,
        _: &[Uuid],
    ) -> AppResult<
        std::collections::HashMap<Uuid, crate::entities::thread_activity::ThreadWorkSummary>,
    > {
        Err(AppError::Database("stand-in failure".into()))
    }
}

#[tokio::test]
async fn room_stream_a_failure_that_is_not_a_refusal_ends_without_an_access_event_and_a_desk_says_desk()
 {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let mut site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let owner = owner_principal(&d).await;
    let room = open_room(&d, "failing", &[owner, member]).await;
    let (thread, _) = ask(&d, room, &[], "hello").await;
    let real = site.web.activity.clone();
    site.rebuild_with_activity(Arc::new(FailingActivity));
    let mut frames = Frames::of(
        site.get(
            site.member,
            &stream_path(&site, &format!("channel_id={room}"), thread),
            false,
        )
        .await,
    );
    frames.expect_closed().await;
    site.rebuild_with_activity(real);

    // A desk thread's stream says "desk" when its reader loses the desk: the member leaves the
    // company.
    let (desk_thread, _) = ask(&d, d.channel, &[], "a desk question").await;
    let mut frames = Frames::of(
        site.get(
            site.member,
            &stream_path(&site, &format!("channel_id={}", d.channel), desk_thread),
            false,
        )
        .await,
    );
    frames.next_named("activity").await;
    site.web
        .invites
        .remove_company_team_member(site.owner, site.company, site.member)
        .await
        .unwrap();
    site.web
        .events
        .publish(MailboxEvent::ActivityChanged(ThreadScope {
            thread_id: desk_thread,
            target: AddressTarget::Desk(d.channel),
            company_id: site.company,
        }));
    loop {
        let frame = frames.next().await;
        if frame.event == "access" {
            assert!(
                frame
                    .data
                    .contains("You no longer have access to this desk."),
                "{}",
                frame.data
            );
            break;
        }
    }
    frames.expect_closed().await;
}

/// 09R-P05-B1-R1-F2: a classified read (the room parts, read after the activity) failing with a
/// database error, not a refusal, ends the stream with no `access` event, so the browser
/// reconnects; the stand-in above fails an unclassified read and does not reach the classifier.
#[tokio::test]
async fn room_stream_a_database_failure_in_the_room_read_ends_without_an_access_event() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let owner = owner_principal(&d).await;
    let room = open_room(&d, "broken", &[owner, member]).await;
    let (thread, _) = ask(&d, room, &[], "hello").await;
    let mut frames = Frames::of(
        site.get(
            site.member,
            &stream_path(&site, &format!("channel_id={room}"), thread),
            false,
        )
        .await,
    );
    let first = frames.next_named("activity").await.data;
    assert!(first.contains(r#"id="room-pause""#), "{first}");
    // The connect also sends the thread's one message; nothing is pending after it.
    frames.next_named("message").await;
    // The room's thread state can no longer be read: a database error in `room_thread_parts`
    // (a rename would not do: a cached prepared statement follows the table, not its name).
    sqlx::query("DROP TABLE room_threads CASCADE")
        .execute(d.p().pool())
        .await
        .unwrap();
    site.web
        .events
        .publish(MailboxEvent::ActivityChanged(ThreadScope {
            thread_id: thread,
            target: AddressTarget::Desk(room),
            company_id: site.company,
        }));
    frames.expect_closed().await;
}
