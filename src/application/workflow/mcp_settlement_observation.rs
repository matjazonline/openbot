//! Monotonic observations of existing paid MCP limits in the COMMIT fault tests.
use crate::application::workflow::{activation::ActivationRequest, lease::WorkflowWorkerId};
use std::sync::{Arc, Mutex};
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Debug)]
pub(crate) enum Event {
    Coordinator {
        scope: ActivationRequest,
        worker: WorkflowWorkerId,
        ordinal: i32,
        park: Option<Uuid>,
        generation: Uuid,
        started: Instant,
        owner_deadline: Instant,
        settlement_deadline: Instant,
        cleanup_deadline: Instant,
    },
    Settled(Instant),
    Debit {
        started: Instant,
        until: Instant,
        finished: Instant,
        confirmed: bool,
    },
    Transport {
        started: Instant,
        until: Instant,
        finished: Instant,
        confirmed: bool,
    },
    Bound {
        op: &'static str,
        outcome: &'static str,
        started: Instant,
        attempt_until: Instant,
        deadline: Instant,
        commit_sent: Option<Instant>,
        dropped: Instant,
    },
}

tokio::task_local! {
    pub(crate) static EVENTS: Arc<Mutex<Vec<Event>>>;
}

pub(crate) fn record(event: Event) {
    let _ = EVENTS.try_with(|events| events.lock().unwrap().push(event));
}
