use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::Instant,
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::application::{
    use_cases::mcp::ReviewDiscoveryPin,
    workflow::{activation::ActivationRequest, lease::WorkflowFence, mcp::ReviewSessionIdentity},
};

use super::meta_financial_http::Purpose;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(super) struct RequestTurn {
    pub company: Uuid,
    pub request: Uuid,
    pub generation: Uuid,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(super) struct Pin {
    pub company: Uuid,
    pub connection: Uuid,
    pub revision: i64,
    pub credential_revision: i64,
}

impl From<ReviewDiscoveryPin> for Pin {
    fn from(pin: ReviewDiscoveryPin) -> Self {
        Self {
            company: pin.company,
            connection: pin.connection,
            revision: pin.revision,
            credential_revision: pin.credential_revision,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct Lane {
    pub endpoint: String,
    #[serde(skip)]
    pub(crate) credential: [u8; 32],
    tag: String,
}

impl std::fmt::Debug for Lane {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Lane")
            .field("endpoint", &self.endpoint)
            .field("tag", &self.tag)
            .finish()
    }
}

impl Lane {
    pub(super) fn from_identity(identity: &ReviewSessionIdentity) -> Self {
        Self::from_parts(identity.endpoint.as_str().to_owned(), identity.credential)
    }

    pub(super) fn from_parts(endpoint: String, credential: [u8; 32]) -> Self {
        let mut digest = Sha256::new();
        if let Some(trace) = TRACE.get() {
            digest.update(trace.salt.as_bytes());
        }
        digest.update(credential);
        Self {
            endpoint,
            credential,
            tag: format!("{:x}", digest.finalize()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Position {
    pub scope: Uuid,
    pub pin: Pin,
    pub lane: Lane,
}

impl From<&super::mcp::review_permits::request::Position> for Position {
    fn from(position: &super::mcp::review_permits::request::Position) -> Self {
        Self {
            scope: position.scope,
            pin: position.pin.into(),
            lane: Lane::from_identity(&position.identity),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct PaidUse {
    pub turn: RequestTurn,
    pub invocation: Option<Uuid>,
    pub ordinal: u8,
    pub subject: Uuid,
    pub purpose: Purpose,
    pub reserved: Position,
    pub actual: Position,
    pub debit: Uuid,
    pub expires: DateTime<Utc>,
    pub charge_started: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(super) enum Evidence {
    Bound {
        turn: RequestTurn,
        invocation: Uuid,
        company: Uuid,
        viewer: Uuid,
        binding: Uuid,
        revision: u64,
        publication: Uuid,
        scope: Option<Uuid>,
    },
    Opened {
        turn: RequestTurn,
        invocation: Option<Uuid>,
        viewer: Uuid,
        expires: DateTime<Utc>,
        named_positions: Vec<(Purpose, Uuid, Position)>,
    },
    RequestCharge(Box<PaidUse>),
    Finished {
        turn: RequestTurn,
        removed: u64,
    },
    OtherCharge {
        owner: &'static str,
        lane: Lane,
        debit: Uuid,
        exact: Value,
    },
    DebitClosed {
        lane: Lane,
        debit: Uuid,
        changed: u64,
        retry_after: Option<DateTime<Utc>>,
    },
    Marker {
        name: &'static str,
        detail: Value,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Received {
    pub monotonic_ns: u64,
    pub utc: DateTime<Utc>,
    pub evidence: Evidence,
}

struct Trace {
    salt: Uuid,
    started: Instant,
    tx: SyncSender<Received>,
    rx: Mutex<Receiver<Received>>,
    overflow: AtomicBool,
    retained: Mutex<Vec<Received>>,
}

static TRACE: OnceLock<Trace> = OnceLock::new();

pub(super) struct SaveTrace(PathBuf);

impl SaveTrace {
    pub(super) fn start(directory: &Path) -> Self {
        let (tx, rx) = sync_channel(8192);
        assert!(
            TRACE
                .set(Trace {
                    salt: Uuid::new_v4(),
                    started: Instant::now(),
                    tx,
                    rx: Mutex::new(rx),
                    overflow: AtomicBool::new(false),
                    retained: Mutex::new(Vec::new()),
                })
                .is_ok()
        );
        Self(directory.join("r49-charge-trace.json"))
    }
}

impl Drop for SaveTrace {
    fn drop(&mut self) {
        let Some(trace) = TRACE.get() else {
            return;
        };
        let Ok(receiver) = trace.rx.lock() else {
            eprintln!("R49 charge trace receiver is unavailable");
            return;
        };
        let Ok(mut events) = trace.retained.lock() else {
            eprintln!("R49 retained charge trace is unavailable");
            return;
        };
        events.extend(receiver.try_iter());
        let data = json!({
            "overflow": trace.overflow.load(Ordering::Relaxed),
            "events": &*events,
        });
        if let Err(error) = std::fs::write(&self.0, data.to_string()) {
            eprintln!("R49 could not retain charge observations: {error}");
        }
    }
}

pub(super) fn enabled() -> bool {
    TRACE.get().is_some()
}

pub(super) fn record(make: impl FnOnce() -> Evidence) {
    if let Some(trace) = TRACE.get() {
        let received = Received {
            monotonic_ns: trace.started.elapsed().as_nanos().try_into().unwrap(),
            utc: Utc::now(),
            evidence: make(),
        };
        super::meta_r51_observation::record(&received.evidence);
        if trace.tx.try_send(received).is_err() {
            trace.overflow.store(true, Ordering::Relaxed);
        }
    } else if super::meta_r51_observation::enabled() {
        super::meta_r51_observation::record(&make());
    }
}

pub(super) fn marker(name: &'static str, detail: impl FnOnce() -> Value) {
    record(|| Evidence::Marker {
        name,
        detail: detail(),
    });
}

pub(super) fn healthy() -> bool {
    TRACE
        .get()
        .is_some_and(|trace| !trace.overflow.load(Ordering::Relaxed))
}

pub(super) fn snapshot() -> Vec<Received> {
    let trace = TRACE.get().unwrap();
    let receiver = trace.rx.lock().unwrap();
    let mut retained = trace.retained.lock().unwrap();
    retained.extend(receiver.try_iter());
    retained.clone()
}

tokio::task_local! {
    static INVOCATION: Uuid;
}

pub(super) async fn invoke<T>(invocation: Uuid, future: impl std::future::Future<Output = T>) -> T {
    INVOCATION.scope(invocation, future).await
}

pub(super) fn invocation() -> Option<Uuid> {
    INVOCATION.try_with(|id| *id).ok()
}

pub(super) fn discovery(
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    debit: Uuid,
    expires: DateTime<Utc>,
) {
    record(|| Evidence::OtherCharge {
        owner: "discovery",
        lane: Lane::from_identity(identity),
        debit,
        exact: json!({"pin": Pin::from(pin), "expires": expires}),
    });
}

pub(super) fn worker_data(
    identity: &ReviewSessionIdentity,
    fence: WorkflowFence,
    debit: Uuid,
    expires: DateTime<Utc>,
) {
    record(|| Evidence::OtherCharge {
        owner: "worker_data",
        lane: Lane::from_identity(identity),
        debit,
        exact: json!({
            "scope": scope(fence.scope),
            "worker": fence.worker.0,
            "execution_generation": fence.generation.0,
            "ordinal": fence.attempt.0,
            "expires": expires,
        }),
    });
}

pub(super) fn worker_authority(
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: super::mcp::review_permits::authority::Turn,
    purpose: i16,
    debit: Uuid,
    expires: DateTime<Utc>,
) {
    record(|| Evidence::OtherCharge {
        owner: "worker_authority",
        lane: Lane::from_identity(identity),
        debit,
        exact: json!({
            "scope": scope(turn.scope), "financial": turn.financial,
            "turn": turn.id, "purpose": purpose, "pin": Pin::from(pin),
            "size": turn.size,
            "expires": expires,
        }),
    });
}

fn scope(scope: ActivationRequest) -> Value {
    json!({
        "company": scope.company.as_uuid(),
        "run": scope.run.as_uuid(),
        "execution": scope.execution.as_uuid(),
        "job": scope.job.0,
    })
}
