use std::collections::HashSet;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_stream::{
    Stream, StreamExt,
    wrappers::{BroadcastStream, errors::BroadcastStreamRecvError},
};
use tracing::debug;
use uuid::Uuid;

use crate::infra::events::{MailboxEvent, MailboxEvents};

/// Why a live UI stream woke up.
pub(super) enum Wake {
    Event(MailboxEvent),
    Lagged,
}

/// How a live stream paces its reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RefreshTiming {
    /// How long the first wake of a batch waits for the rest of it.
    pub debounce: Duration,
    /// The least time from the end of one read to the start of the next.
    pub spacing: Duration,
    /// A read without any wake, for what no notification reports.
    pub recheck: Duration,
}

/// What made a pass due, since the previous pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Pass {
    /// A `Wake::Lagged` arrived: a broadcast lag or a listener `Resync`.
    pub resync: bool,
    /// The recheck interval fired.
    pub recheck: bool,
}

/// Completion-based throttle: a pass starts at the later of `debounce` after the first wake of a
/// batch and `spacing` after the previous read finished, so continuous wakes can neither keep a
/// stream reading back to back nor postpone an eligible read indefinitely.
pub(super) struct RefreshScheduler {
    timing: RefreshTiming,
    /// When the first wake (or recheck) of the pending batch arrived.
    pending_since: Option<Instant>,
    pass: Pass,
    eligible: Instant,
    recheck: Interval,
}

impl RefreshScheduler {
    /// A stream that has not read yet: its first pass is due at once.
    pub fn pending(timing: RefreshTiming) -> Self {
        let mut scheduler = Self::after_read(timing);
        scheduler.eligible = Instant::now();
        scheduler.pending_since = Some(scheduler.eligible);
        scheduler
    }

    /// A stream whose handler has just read: nothing is pending, and the next read starts no
    /// sooner than `spacing` from now.
    pub fn after_read(timing: RefreshTiming) -> Self {
        let now = Instant::now();
        let mut recheck = tokio::time::interval_at(now + timing.recheck, timing.recheck);
        recheck.set_missed_tick_behavior(MissedTickBehavior::Skip);
        Self {
            timing,
            pending_since: None,
            pass: Pass::default(),
            eligible: now + timing.spacing,
            recheck,
        }
    }

    pub fn finished(&mut self) {
        self.eligible = Instant::now() + self.timing.spacing;
    }

    /// The next pass, or `None` when the wake stream ends.
    pub async fn next<S: Stream<Item = Wake> + Unpin>(&mut self, changes: &mut S) -> Option<Pass> {
        loop {
            let due = self
                .pending_since
                .map(|since| (since + self.timing.debounce).max(self.eligible));
            tokio::select! {
                // An endless stream of wakes must not starve an eligible pass or the recheck.
                biased;
                _ = tokio::time::sleep_until(due.unwrap_or(self.eligible)), if due.is_some() => {
                    self.pending_since = None;
                    return Some(std::mem::take(&mut self.pass));
                }
                _ = self.recheck.tick() => {
                    self.pass.recheck = true;
                    self.mark_pending();
                }
                wake = changes.next() => match wake {
                    Some(Wake::Lagged) => {
                        self.pass.resync = true;
                        self.mark_pending();
                    }
                    Some(Wake::Event(_)) => self.mark_pending(),
                    None => return None,
                },
            }
        }
    }

    fn mark_pending(&mut self) {
        self.pending_since.get_or_insert_with(Instant::now);
    }
}

/// Wake-ups filtered after authorization, with lag converted into a database reconciliation.
fn wake_ups<Matches>(
    events: &MailboxEvents,
    label: &'static str,
    matches: Matches,
) -> impl Stream<Item = Wake> + Send + use<Matches>
where
    Matches: Fn(&MailboxEvent) -> bool + Send + 'static,
{
    BroadcastStream::new(events.subscribe()).filter_map(move |event| match event {
        // A listener reconnect may have lost notifications: reconcile in full, as on lag.
        Ok(event) if event.is_resync() => {
            debug!(
                stream = label,
                "Live stream resync after a listener reconnect"
            );
            Some(Wake::Lagged)
        }
        Ok(event) => matches(&event).then_some(Wake::Event(event)),
        Err(BroadcastStreamRecvError::Lagged(missed)) => {
            debug!(missed, stream = label, "Live stream lagged, catching up");
            Some(Wake::Lagged)
        }
    })
}

pub(super) fn thread_wake_ups(
    events: &MailboxEvents,
    label: &'static str,
    thread_id: Uuid,
) -> impl Stream<Item = Wake> + Send + use<> {
    wake_ups(events, label, move |event| {
        event.is_message_in_thread(thread_id) || event.is_activity_in_thread(thread_id)
    })
}

/// The simulation's wake-ups (p08 D4.6): the thread's messages and activity, and any run of the
/// thread changing state. A resync arrives as `Lagged`, which re-renders the view like any wake.
pub(super) fn simulation_wake_ups(
    events: &MailboxEvents,
    label: &'static str,
    thread_id: Uuid,
) -> impl Stream<Item = Wake> + Send + use<> {
    wake_ups(events, label, move |event| {
        event.is_message_in_thread(thread_id)
            || event.is_activity_in_thread(thread_id)
            || matches!(event, MailboxEvent::WorkflowRunChanged(scope) if scope.thread_id == Some(thread_id))
    })
}

/// Wake one exact typed inbox; a desk and principal with the same UUID remain distinct.
pub(super) fn inbox_wake_ups(
    events: &MailboxEvents,
    label: &'static str,
    target: crate::entities::address::AddressTarget,
) -> impl Stream<Item = Wake> + Send + use<> {
    wake_ups(events, label, move |event| {
        event
            .thread_scope()
            .is_some_and(|scope| scope.target == target)
    })
}

/// The run counts' wake-ups: any run of the company changing state. The counts are re-read for
/// the viewer's channels, so a change elsewhere costs one unchanged, suppressed pass.
pub(super) fn run_count_wake_ups(
    events: &MailboxEvents,
    label: &'static str,
    company_id: Uuid,
) -> impl Stream<Item = Wake> + Send + use<> {
    wake_ups(events, label, move |event| {
        event.run_scope(company_id).is_some()
    })
}

/// The Building view's wake-ups (`plan/building-3d/03A.2`, `05A`): workflow run changes of
/// `company_id` whose target is a drawn inspectable desk of the open floor. `floor_desks` starts as
/// `None` until the stream's initial read fills it (so wakes arriving between subscribe and the
/// initial read are never dropped), and the stream refreshes it after every pass. Undrawn desks,
/// other floors and structure reach the stream through its recheck, not through wakes.
pub(super) fn building_floor_wake_ups(
    events: &MailboxEvents,
    label: &'static str,
    company_id: Uuid,
    floor_desks: Arc<RwLock<Option<HashSet<Uuid>>>>,
) -> impl Stream<Item = Wake> + Send + use<> {
    wake_ups(events, label, move |event| {
        let Some(scope) = event.run_scope(company_id) else {
            return false;
        };
        let Some(crate::entities::address::AddressTarget::Desk(desk_id)) = scope.target else {
            return false;
        };
        let guard = floor_desks
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().is_none_or(|desks| desks.contains(&desk_id))
    })
}

#[cfg(test)]
mod tests {
    use super::super::building_events::BUILDING_REFRESH;
    use super::*;
    use crate::infra::events::{AttentionScope, AttentionWakeSource, ThreadScope};

    /// p08 D4.4: the counts wake for a run of their company, and for a resync, and for nothing
    /// else.
    #[tokio::test]
    async fn counts_wake_for_a_run_of_their_company_and_a_resync() {
        let events = MailboxEvents::new();
        let company_id = Uuid::new_v4();
        let mut wakes = Box::pin(run_count_wake_ups(&events, "run-counts", company_id));
        let run = |company_id| {
            MailboxEvent::WorkflowRunChanged(crate::infra::events::RunScope {
                company_id,
                target: None,
                thread_id: None,
                run_id: Uuid::new_v4(),
            })
        };
        events.publish(run(Uuid::new_v4()));
        events.publish(MailboxEvent::AttentionChanged(AttentionScope {
            company_id,
            target: crate::entities::address::AddressTarget::Desk(Uuid::new_v4()),
            source_kind: AttentionWakeSource::Delivery,
            source_id: Uuid::new_v4(),
        }));
        events.publish(run(company_id));
        events.publish(MailboxEvent::Resync);
        assert!(matches!(
            wakes.next().await,
            Some(Wake::Event(MailboxEvent::WorkflowRunChanged(scope))) if scope.company_id == company_id
        ));
        assert!(matches!(wakes.next().await, Some(Wake::Lagged)));
    }

    /// p08 D4.6: the simulation wakes for a run of its own thread, and for a resync; another
    /// thread's run, or a run with no thread, is not its news.
    #[tokio::test]
    async fn the_simulation_wakes_for_its_threads_runs_and_a_resync() {
        let events = MailboxEvents::new();
        let company_id = Uuid::new_v4();
        let thread_id = Uuid::new_v4();
        let mut wakes = Box::pin(simulation_wake_ups(&events, "simulation", thread_id));
        let run = |thread_id| {
            MailboxEvent::WorkflowRunChanged(crate::infra::events::RunScope {
                company_id,
                target: Some(crate::entities::address::AddressTarget::Desk(Uuid::new_v4())),
                thread_id,
                run_id: Uuid::new_v4(),
            })
        };
        events.publish(run(Some(Uuid::new_v4())));
        events.publish(run(None));
        events.publish(run(Some(thread_id)));
        events.publish(MailboxEvent::Resync);
        assert!(matches!(
            wakes.next().await,
            Some(Wake::Event(MailboxEvent::WorkflowRunChanged(scope))) if scope.thread_id == Some(thread_id)
        ));
        assert!(matches!(wakes.next().await, Some(Wake::Lagged)));
    }

    /// The mailbox streams wake for their own thread's and channel's messages and run activity;
    /// an attention change -- a decision opening, say -- is the attention page's news, not theirs.
    /// The message published last is what makes "did not wake" an assertion rather than a timeout.
    #[tokio::test]
    async fn the_mailbox_streams_wake_for_messages_and_activity_and_not_for_attention() {
        let events = MailboxEvents::new();
        let company_id = Uuid::new_v4();
        let channel_id = Uuid::new_v4();
        let thread_id = Uuid::new_v4();
        let scope = ThreadScope {
            thread_id,
            target: crate::entities::address::AddressTarget::Desk(channel_id),
            company_id,
        };

        let mut thread = Box::pin(thread_wake_ups(&events, "test", thread_id));
        let mut column = Box::pin(inbox_wake_ups(
            &events,
            "test",
            crate::entities::address::AddressTarget::Desk(channel_id),
        ));

        events.publish(MailboxEvent::AttentionChanged(AttentionScope {
            company_id,
            target: crate::entities::address::AddressTarget::Desk(channel_id),
            source_kind: AttentionWakeSource::Delivery,
            source_id: Uuid::new_v4(),
        }));
        events.publish(MailboxEvent::ActivityChanged(ThreadScope {
            thread_id: Uuid::new_v4(),
            target: crate::entities::address::AddressTarget::Desk(Uuid::new_v4()),
            company_id,
        }));
        events.publish(MailboxEvent::ActivityChanged(scope));
        events.publish(MailboxEvent::MessageCommitted(scope));

        for woken in [thread.next().await, column.next().await] {
            assert!(
                matches!(woken, Some(Wake::Event(MailboxEvent::ActivityChanged(woken))) if woken == scope),
                "the first wake-up is this thread's run activity"
            );
        }
        for woken in [thread.next().await, column.next().await] {
            assert!(matches!(
                woken,
                Some(Wake::Event(MailboxEvent::MessageCommitted(_)))
            ));
        }
    }

    /// `plan/building-3d/03A`: the Building stream wakes only for a run on a desk of its open
    /// floor in its company, plus `Resync`. Runs on another floor, on an inbox, without a target,
    /// or in another company do not wake it.
    #[tokio::test]
    async fn building_floor_wakes_only_for_open_floor_desks_of_its_company_and_resync() {
        let events = MailboxEvents::new();
        let company_id = Uuid::new_v4();
        let open_desk = Uuid::new_v4();
        let other_floor_desk = Uuid::new_v4();
        let floor_desks = Arc::new(RwLock::new(Some(HashSet::from([open_desk]))));
        let mut wakes = Box::pin(building_floor_wake_ups(
            &events,
            "building",
            company_id,
            Arc::clone(&floor_desks),
        ));
        let run = |company, target| {
            MailboxEvent::WorkflowRunChanged(crate::infra::events::RunScope {
                company_id: company,
                target,
                thread_id: None,
                run_id: Uuid::new_v4(),
            })
        };
        use crate::entities::address::AddressTarget;
        // Ignored: other company, other floor desk, principal inbox, company-wide run, attention.
        events.publish(run(Uuid::new_v4(), Some(AddressTarget::Desk(open_desk))));
        events.publish(run(company_id, Some(AddressTarget::Desk(other_floor_desk))));
        events.publish(run(
            company_id,
            Some(AddressTarget::Principal(
                crate::entities::transport::PrincipalId::new(Uuid::new_v4()),
            )),
        ));
        events.publish(run(company_id, None));
        events.publish(MailboxEvent::AttentionChanged(AttentionScope {
            company_id,
            target: AddressTarget::Desk(open_desk),
            source_kind: AttentionWakeSource::Delivery,
            source_id: Uuid::new_v4(),
        }));
        // Wakes: open floor desk, then Resync.
        events.publish(run(company_id, Some(AddressTarget::Desk(open_desk))));
        events.publish(MailboxEvent::Resync);

        assert!(matches!(
            wakes.next().await,
            Some(Wake::Event(MailboxEvent::WorkflowRunChanged(scope)))
                if scope.target == Some(AddressTarget::Desk(open_desk))
        ));
        assert!(matches!(wakes.next().await, Some(Wake::Lagged)));

        // Emptying `floor_desks` (e.g. non-inspector or after access revocation) suppresses desk
        // wakes while still waking on Resync.
        *floor_desks.write().unwrap() = Some(HashSet::new());
        events.publish(run(company_id, Some(AddressTarget::Desk(open_desk))));
        events.publish(MailboxEvent::Resync);
        assert!(matches!(wakes.next().await, Some(Wake::Lagged)));
    }

    fn desk_wake() -> Wake {
        Wake::Event(MailboxEvent::WorkflowRunChanged(
            crate::infra::events::RunScope {
                company_id: Uuid::new_v4(),
                target: Some(crate::entities::address::AddressTarget::Desk(Uuid::new_v4())),
                thread_id: None,
                run_id: Uuid::new_v4(),
            },
        ))
    }

    /// The building stream's timing is what `plan/building-3d/04` Limits lists: changing it fails
    /// here, and the table and this test change together.
    #[test]
    fn the_building_stream_timing_is_the_one_its_limits_list() {
        assert_eq!(
            BUILDING_REFRESH,
            RefreshTiming {
                debounce: Duration::from_millis(250),
                spacing: Duration::from_millis(250),
                recheck: Duration::from_secs(30),
            }
        );
    }

    /// `plan/building-3d/05A.2`: the debounce holds a burst together in one pass, and the pass
    /// says whether a lag or a recheck made it due. Runs on the building stream's own timing.
    #[tokio::test(start_paused = true)]
    async fn the_debounce_holds_a_burst_in_one_pass_and_records_lag_and_recheck() {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut wakes = tokio_stream::wrappers::UnboundedReceiverStream::new(receiver);
        let constructed = Instant::now();
        let mut scheduler = RefreshScheduler::after_read(BUILDING_REFRESH);
        tokio::time::advance(Duration::from_secs(1)).await;

        let first = Instant::now();
        sender.send(desk_wake()).unwrap();
        let burst = {
            let sender = sender.clone();
            tokio::spawn(async move {
                for _ in 0..4 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    sender.send(desk_wake()).unwrap();
                }
            })
        };
        let pass = scheduler.next(&mut wakes).await.unwrap();
        assert_eq!(Instant::now() - first, Duration::from_millis(250));
        assert_eq!(
            pass,
            Pass::default(),
            "plain wakes neither resync nor recheck"
        );
        burst.await.unwrap();
        scheduler.finished();

        sender.send(desk_wake()).unwrap();
        sender.send(Wake::Lagged).unwrap();
        let pass = scheduler.next(&mut wakes).await.unwrap();
        assert!(pass.resync && !pass.recheck, "{pass:?}");
        scheduler.finished();

        // No wake at all: the recheck alone makes a pass due. Its tick comes 30 s after
        // construction and the debounce holds it 250 ms more.
        let pass = scheduler.next(&mut wakes).await.unwrap();
        assert!(pass.recheck && !pass.resync, "{pass:?}");
        assert_eq!(
            Instant::now() - constructed,
            Duration::from_secs(30) + Duration::from_millis(250)
        );
        drop(sender);
    }

    /// Continuous wakes never start reads closer together than `spacing` after the previous read
    /// finished, however long each read takes. The scheduler sees a wake that arrives during a read
    /// only when the read ends, so the debounce would hold that read back too; a spacing longer
    /// than the building stream's debounce is what tells the two apart.
    #[tokio::test(start_paused = true)]
    async fn continuous_wakes_never_start_reads_closer_than_spacing() {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut wakes = tokio_stream::wrappers::UnboundedReceiverStream::new(receiver);
        let timing = RefreshTiming {
            spacing: Duration::from_secs(1),
            ..BUILDING_REFRESH
        };
        let mut scheduler = RefreshScheduler::after_read(timing);
        let producer = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(10)).await;
                if sender.send(desk_wake()).is_err() {
                    break;
                }
            }
        });
        let mut finished = Instant::now();
        for _ in 0..5 {
            scheduler.next(&mut wakes).await.unwrap();
            assert_eq!(Instant::now() - finished, timing.spacing);
            // A read that takes 300 ms.
            tokio::time::sleep(Duration::from_millis(300)).await;
            scheduler.finished();
            finished = Instant::now();
        }
        producer.abort();
        let _ = producer.await;
    }

    /// The wake stream ending ends the scheduler.
    #[tokio::test(start_paused = true)]
    async fn the_scheduler_ends_with_its_wakes() {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel::<Wake>();
        let mut wakes = tokio_stream::wrappers::UnboundedReceiverStream::new(receiver);
        let mut scheduler = RefreshScheduler::after_read(BUILDING_REFRESH);
        drop(sender);
        assert_eq!(scheduler.next(&mut wakes).await, None);
    }
}
