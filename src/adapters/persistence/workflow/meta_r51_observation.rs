use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde_json::json;
use uuid::Uuid;

use crate::{
    application::{
        app_error::{AppError, AppResult},
        workflow::{
            activation::ActivationRequest, lease::ProtectedAuthorityBoundary,
            mcp::ReviewSessionIdentity, polling::PollWork,
        },
    },
    entities::mcp::CompanyMcpConnection,
};

use super::{
    meta_financial_http::Purpose,
    meta_r49_observation::{Evidence, Lane as ObservedLane, Pin, Position, RequestTurn},
    meta_r51_route::{Kind, Lane, Route, Stage},
    meta_r56_pure::{self as pure, CapacityWait, LocalProgress},
};

#[path = "meta_r51_reservations.rs"]
mod reservations;
pub(super) use reservations::{install_reservation_proof, seal_reservations};

#[path = "meta_r51_paid_group.rs"]
mod paid_group;
use paid_group::{Group, Matches};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Discovery {
    Io(ActivationRequest, ProtectedAuthorityBoundary),
    Completion(ActivationRequest),
    Renewal(ActivationRequest),
    Guard(Uuid, Option<Uuid>),
    View(Uuid, Option<Uuid>, Purpose),
}

tokio::task_local! {
    static DISCOVERY: Discovery;
    static CONTROL: Mutex<Audit>;
}

static AUDIT: OnceLock<Mutex<Audit>> = OnceLock::new();

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub scope: ActivationRequest,
    pub work: PollWork,
    pub step: String,
    pub parent: Option<(String, i32)>,
    pub child_wait: Option<i32>,
    pub ordinal: i32,
    pub park: Option<Uuid>,
    pub financial: Uuid,
}

#[derive(serde::Serialize)]
struct PureGrant {
    company: Uuid,
    actor: Uuid,
    run: Uuid,
    execution: Uuid,
    job: Uuid,
    turn: Uuid,
    debit: Uuid,
}

struct Audit {
    profile: &'static str,
    directory: Option<PathBuf>,
    route: Route,
    stage: Stage,
    groups: Vec<Group>,
    index: usize,
    number: usize,
    position_number: usize,
    local_wait_number: usize,
    candidate: Option<Candidate>,
    funded_job: Option<ActivationRequest>,
    pure_grant: Option<PureGrant>,
    next_pure_successor: Option<(Uuid, Uuid)>,
    root: Option<Uuid>,
    financial: Option<Uuid>,
    actor: Option<Uuid>,
    view_invocation: Option<Uuid>,
    lanes: [Option<(ObservedLane, Pin)>; 4],
    known_debits: std::collections::BTreeSet<Uuid>,
    committed_worker: Vec<reservations::WorkerGrant>,
    committed_request: Vec<reservations::RequestGrant>,
    failure: Option<String>,
    read_retried: bool,
}

fn audit<T>(call: impl FnOnce(&mut Audit) -> T) -> Option<T> {
    let mut call = Some(call);
    if let Ok(result) = CONTROL.try_with(|state| call.take().unwrap()(&mut state.lock().unwrap())) {
        return Some(result);
    }
    AUDIT
        .get()
        .map(|state| call.take().unwrap()(&mut state.lock().unwrap()))
}

pub(super) fn enabled() -> bool {
    AUDIT.get().is_some() || CONTROL.try_with(|_| ()).is_ok()
}

fn audit_state(profile: &'static str, directory: Option<&Path>) -> Audit {
    let route = Route::named(profile);
    let mut state = Audit {
        profile,
        directory: directory.map(Path::to_owned),
        route,
        stage: Stage::Setup,
        groups: Vec::new(),
        index: 0,
        number: 0,
        position_number: 0,
        local_wait_number: 0,
        candidate: None,
        funded_job: None,
        pure_grant: None,
        next_pure_successor: None,
        root: None,
        financial: None,
        actor: None,
        view_invocation: None,
        lanes: Default::default(),
        known_debits: Default::default(),
        committed_worker: Vec::new(),
        committed_request: Vec::new(),
        failure: None,
        read_retried: false,
    };
    state.prepare(Stage::Setup);
    state
}

pub(super) fn start(profile: &'static str, directory: &Path) {
    assert!(
        AUDIT
            .set(Mutex::new(audit_state(profile, Some(directory))))
            .is_ok()
    );
}

pub(super) async fn control_extra_guard<F>(work: F) -> (F::Output, Option<String>)
where
    F: Future,
{
    let mut state = audit_state("w1", None);
    state.stage = Stage::ViewsVerified;
    state.groups = vec![Group::new(Kind::Guard, 1)];
    CONTROL
        .scope(Mutex::new(state), async move {
            let result = work.await;
            let first = audit(|state| state.failure.clone()).flatten();
            (result, first)
        })
        .await
}

pub(super) async fn control_named_history<F: Future>(work: F) -> F::Output {
    let mut state = audit_state("w1", None);
    state.stage = Stage::ViewsVerified;
    state.groups = vec![Group::new(
        Kind::NamedView(Purpose::HistoryBefore, Purpose::HistoryAfter),
        1,
    )];
    CONTROL
        .scope(Mutex::new(state), async move {
            let result = work.await;
            audit(|state| {
                assert!(state.failure.is_none(), "{:?}", state.failure);
                assert_eq!(
                    state.index, 1,
                    "the exact protected history request settled"
                );
            });
            result
        })
        .await
}

pub(super) fn begin_named_view(root: Uuid, actor: Uuid, purpose: Purpose, invocation: Uuid) {
    audit(|state| {
        assert_eq!(state.stage, Stage::ViewsVerified);
        assert_eq!(state.root, Some(root));
        assert_eq!(state.actor, Some(actor));
        assert!(matches!(
            state.groups.get(state.index).map(|group| group.kind),
            Some(Kind::NamedView(before, _)) if before == purpose
        ));
        assert!(state.view_invocation.replace(invocation).is_none());
    })
    .expect("registered R53 saved-view observer");
}

pub(super) fn assert_named_view_unentered(invocation: Uuid) {
    audit(|state| {
        assert!(state.failure.is_none(), "{:?}", state.failure);
        assert_eq!(state.view_invocation, Some(invocation));
        assert!(
            state.groups[state.index].request_turn.is_none(),
            "a reserved view can retry only before receiving its grant"
        );
    })
    .expect("registered R53 saved-view observer");
}

pub(super) fn finish_named_view(purpose: Purpose, invocation: Uuid) {
    audit(|state| {
        assert!(state.failure.is_none(), "{:?}", state.failure);
        assert_eq!(state.view_invocation.take(), Some(invocation));
        state.groups[state.index]
            .verify_named_view(purpose)
            .unwrap();
        state.advance_if_settled();
    })
    .expect("registered R53 saved-view observer");
}

pub(super) fn register_lane(
    lane: Lane,
    connection: &CompanyMcpConnection,
    token: &secrecy::SecretString,
) {
    audit(|state| {
        let identity = ReviewSessionIdentity::for_bearer(connection.endpoint.clone(), token);
        let observed = ObservedLane::from_identity(&identity);
        let pin = Pin {
            company: connection.company_id,
            connection: connection.id,
            revision: connection.revision,
            credential_revision: connection.credential_revision,
        };
        assert!(
            state.lanes.iter().enumerate().all(|(index, registered)| {
                index == lane.index() || registered.as_ref().is_none_or(|(key, _)| key != &observed)
            }),
            "R51 lane labels must identify distinct endpoint and bearer pairs"
        );
        let old = &mut state.lanes[lane.index()];
        if let Some((previous, previous_pin)) = old.as_ref() {
            assert_eq!(previous, &observed);
            assert_eq!(previous_pin.connection, pin.connection);
        }
        *old = Some((observed, pin));
    });
}

pub(super) fn set_actor(actor: Uuid) {
    audit(|state| {
        assert!(state.actor.replace(actor).is_none());
    });
}

pub(super) fn set_run(root: Uuid, financial: Uuid) {
    audit(|state| {
        state.root = Some(root);
        state.financial = Some(financial);
    });
}

pub(super) fn claim_read_retry() -> bool {
    audit(|state| !std::mem::replace(&mut state.read_retried, true)).unwrap_or(false)
}

pub(super) fn candidate(selected: Option<Candidate>) {
    audit(|state| {
        if let (Some((execution, job)), Some(selected)) = (state.next_pure_successor, &selected) {
            if selected.scope.execution.as_uuid() != execution || selected.scope.job.0 != job {
                state.reject("selected work does not match the committed pure successor");
            } else {
                state.next_pure_successor = None;
            }
        }
        state.candidate = selected;
    });
}

pub(super) fn winner_evidence(scope: ActivationRequest) -> bool {
    audit(|state| {
        state.candidate.as_ref().is_some_and(|candidate| {
            candidate.scope == scope && candidate.step == "winner_evidence"
        })
    })
    .unwrap_or(false)
}

pub(super) fn strict_pure(scope: ActivationRequest) -> bool {
    audit(|state| {
        state
            .candidate
            .as_ref()
            .is_some_and(|candidate| candidate.scope == scope)
            && state.expects_pure()
    })
    .unwrap_or(false)
}

pub(super) fn snapshot_result(
    mode: &str,
    scope: ActivationRequest,
    trace: &serde_json::Value,
    recovery: Option<&serde_json::Value>,
) {
    audit(|state| {
        assert_eq!(state.stage, Stage::ModelReady);
        assert!(state.candidate.as_ref().is_some_and(
            |candidate| candidate.scope == scope && candidate.step == "winner_evidence"
        ));
        state.write(
            "snapshot-result",
            &json!({
                "mode":mode, "root":state.root, "execution":scope.execution.as_uuid(),
                "job":scope.job.0, "group":state.index + 1, "failure":state.failure, "trace":trace,
                "recovery":recovery,
            }),
        );
    });
}

pub(super) fn pure_failure(scope: ActivationRequest, why: &str) {
    audit(|state| {
        if state
            .pure_grant
            .as_ref()
            .is_some_and(|grant| grant.job == scope.job.0)
        {
            state.reject(why);
        }
    });
}

pub(super) fn pure_finished(
    scope: ActivationRequest,
    proof: Result<LocalProgress, String>,
    trace: &serde_json::Value,
) {
    audit(|state| {
        if let Ok(LocalProgress::CapacityDeferred(wait)) = &proof
            && state.allows_capacity_wait(scope, *wait)
        {
            state.write(
                &format!("local-wait-{:03}", state.local_wait_number),
                &json!({
                    "profile": state.profile, "stage": format!("{:?}",state.stage),
                    "group": state.index + 1, "root": state.root,
                    "run": scope.run.as_uuid(), "execution": scope.execution.as_uuid(),
                    "job": scope.job.0, "wait": wait, "trace": trace,
                }),
            );
            state.local_wait_number += 1;
            pure::note_capacity_deferral();
            return;
        }
        state.write(
            &format!("pure-{:03}", state.number),
            &json!({
                "profile": state.profile, "stage": format!("{:?}",state.stage),
                "group": state.index + 1, "root": state.root, "job": scope.job.0, "trace": trace,
            }),
        );
        if state.failure.is_some() {
            return;
        }
        match proof {
            Ok(LocalProgress::Committed(steps)) => {
                if let Err(why) = state.pure_settle(scope, &steps) {
                    state.reject(why);
                }
            }
            Ok(LocalProgress::CapacityDeferred(_)) => {
                state.reject("pure capacity deferral differs from the unfunded selected position");
            }
            Err(why) => state.reject(&why),
        }
    });
}

pub(super) fn failure() -> Option<String> {
    audit(|state| state.failure.clone()).flatten()
}

pub(super) fn assert_healthy() {
    if let Some(failure) = failure() {
        panic!("R51 paid work proof: {failure}");
    }
}

pub(super) fn finish(expected: Stage, next: Option<Stage>) {
    assert_healthy();
    audit(|state| {
        assert_eq!(state.stage, expected);
        assert!(state.pure_grant.is_none(), "unfinished paid pure local");
        assert!(
            state.next_pure_successor.is_none(),
            "unexercised paid pure successor"
        );
        assert!(
            state.funded_job.is_none(),
            "R51 {expected:?} left a funded original unfinished"
        );
        assert_eq!(
            state.index,
            state.groups.len(),
            "R51 unfulfilled {expected:?} group {:?}",
            state.groups.get(state.index)
        );
        if let Some(next) = next {
            state.prepare(next);
        }
    });
}

pub(super) fn maybe_discovery<'a, T: Send + 'a>(
    site: Option<Discovery>,
    work: impl Future<Output = AppResult<T>> + Send + 'a,
) -> std::pin::Pin<Box<dyn Future<Output = AppResult<T>> + Send + 'a>> {
    match site {
        Some(site) => Box::pin(discovery(site, work)),
        None => Box::pin(work),
    }
}

pub(super) async fn discovery<T>(
    site: Discovery,
    work: impl Future<Output = AppResult<T>>,
) -> AppResult<T> {
    if !enabled() {
        return work.await;
    }
    let outcome = DISCOVERY.scope(site, work).await;
    if let Err(AppError::McpPreparationDeferred(_)) = outcome.as_ref() {
        audit(|state| state.deferred(site));
    }
    outcome
}

pub(super) fn record(evidence: &Evidence) {
    audit(|state| {
        if state.failure.is_some() {
            return;
        }
        let reason = DISCOVERY.try_with(|site| *site).ok();
        let assigned_group = state.index + 1;
        let expected = state.groups.get(state.index).map(|group| group.kind);
        let result = state.apply(evidence, reason);
        if matches!(
            evidence,
            Evidence::OtherCharge { .. } | Evidence::RequestCharge(..)
        ) {
            state.write(
                &format!("charge-position-{:03}", state.position_number),
                &json!({
                    "stage": format!("{:?}", state.stage), "group": assigned_group,
                    "expected": format!("{expected:?}"), "reason": format!("{reason:?}"),
                    "accepted": result.is_ok(), "evidence": evidence,
                }),
            );
            state.position_number += 1;
        }
        if let Err(why) = result {
            let description = format!(
                "{:?} group {}: {why}; evidence {evidence:?}",
                state.stage,
                state.index + 1
            );
            state.write("paid-failure", &json!({"reason": description}));
            state.failure = Some(description);
        }
    });
}

impl Audit {
    fn prepare(&mut self, stage: Stage) {
        self.stage = stage;
        self.index = 0;
        let mut burst = 1;
        let mut demand = [0; 4];
        self.groups = self
            .route
            .groups(stage)
            .into_iter()
            .map(|kind| {
                let extra = kind.demand();
                if demand
                    .iter()
                    .zip(extra)
                    .any(|(used, added)| used + added > 10)
                {
                    burst += 1;
                    demand = [0; 4];
                }
                for (used, extra) in demand.iter_mut().zip(extra) {
                    *used += extra;
                }
                Group::new(kind, burst)
            })
            .collect();
    }

    fn write(&self, name: &str, data: &serde_json::Value) {
        let Some(directory) = &self.directory else {
            return;
        };
        let path = directory.join(format!("r51-{name}.json"));
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, serde_json::to_vec(data).unwrap()).unwrap();
        std::fs::rename(temporary, path).unwrap();
    }

    fn receipt(
        &mut self,
        kind: &'static str,
        committed: Option<&[super::meta_r56_pure::CommittedStep]>,
    ) {
        let group = &self.groups[self.index];
        self.write(
            &format!("paid-{:03}", self.number),
            &json!({
                "profile": self.profile, "stage": format!("{:?}", self.stage),
                "group": self.index + 1, "kind": kind, "burst": group.burst,
                "purpose": format!("{:?}", group.kind), "root": self.root,
                "job": self.candidate.as_ref().map(|selected| selected.scope.job.0),
                "execution": self.candidate.as_ref().map(|selected| selected.scope.execution.as_uuid()),
                "local": self.pure_grant.as_ref(), "committed": committed,
            }),
        );
        self.number += 1;
    }
}

impl Audit {
    fn position(&self, lane: &ObservedLane, pin: Pin) -> Result<Lane, &'static str> {
        [Lane::Audience, Lane::Shop, Lane::Marketing, Lane::Profit]
            .into_iter()
            .find(|kind| {
                self.lanes[kind.index()]
                    .as_ref()
                    .is_some_and(|(key, known_pin)| key == lane && *known_pin == pin)
            })
            .ok_or("unexpected canonical lane, connection or credential pin")
    }

    fn require_request(&self, position: &Position) -> Result<(), &'static str> {
        if self.position(&position.lane, position.pin)? != Lane::Audience
            || self.financial.is_some_and(|scope| scope != position.scope)
        {
            return Err("protected request has wrong audience or enrolled scope");
        }
        Ok(())
    }

    fn apply(
        &mut self,
        evidence: &Evidence,
        reason: Option<Discovery>,
    ) -> Result<(), &'static str> {
        // Closures belong to an exact debit even if a later group is already in scope.
        if let Evidence::DebitClosed {
            lane,
            debit,
            changed,
            ..
        } = evidence
        {
            if !self.known_debits.contains(debit) {
                return Err("unassigned debit closure");
            }
            return self.close(debit, lane, *changed);
        }
        let owner = self.candidate.as_ref();
        let position = |lane, pin| self.position(lane, pin);
        let ownership = Matches {
            owner,
            root: self.root,
            actor: self.actor,
        };
        let group = self.groups.get(self.index);
        if matches!(evidence, Evidence::OtherCharge { .. })
            && matches!(
                group.map(|group| group.kind),
                Some(Kind::Returned(_) | Kind::Settled(..))
            )
            && self.funded_job != owner.map(|candidate| candidate.scope)
        {
            return Err("result and completion must retain the exact funded job owner");
        }
        let change = match evidence {
            Evidence::OtherCharge {
                owner: "discovery",
                lane,
                debit,
                exact,
            } => {
                let pin = pin_from_exact(exact)?;
                let kind = position(lane, pin)?;
                group
                    .ok_or("unassigned paid discovery group")?
                    .discovery(ownership, reason, kind, *debit, lane)?
            }
            Evidence::OtherCharge {
                owner: "worker_authority",
                lane,
                debit,
                exact,
            } => {
                let pin = pin_from_exact(exact)?;
                let kind = position(lane, pin)?;
                group
                    .ok_or("unassigned paid worker group")?
                    .worker(ownership, kind, *debit, lane, exact)?
            }
            Evidence::OtherCharge { .. } => {
                return Err("ordinary fenced data used outside a protected joint group");
            }
            Evidence::Opened {
                turn,
                viewer,
                named_positions,
                invocation,
                ..
            } => {
                if matches!(group.map(|group| group.kind), Some(Kind::NamedView(..)))
                    && (self.view_invocation.is_none() || self.view_invocation != *invocation)
                {
                    return Err("protected saved-view grant escaped its exact request");
                }
                for (_, _, position) in named_positions {
                    self.require_request(position)?;
                }
                group.ok_or("unassigned protected request grant")?.opened(
                    ownership,
                    *turn,
                    *viewer,
                    named_positions,
                )?
            }
            Evidence::RequestCharge(paid) => {
                if matches!(group.map(|group| group.kind), Some(Kind::NamedView(..)))
                    && (self.view_invocation.is_none() || self.view_invocation != paid.invocation)
                {
                    return Err("protected saved-view charge escaped its exact request");
                }
                self.require_request(&paid.actual)?;
                group
                    .ok_or("unassigned paid protected request group")?
                    .request_charge(paid)?
            }
            Evidence::Finished { turn, removed } => group
                .ok_or("unassigned protected request finish")?
                .finished(*turn, *removed)?,
            Evidence::Bound { .. } | Evidence::Marker { .. } => return Ok(()),
            Evidence::DebitClosed { .. } => unreachable!(),
        };
        self.update(change)
    }

    fn close(
        &mut self,
        debit: &Uuid,
        lane: &ObservedLane,
        changed: u64,
    ) -> Result<(), &'static str> {
        let group = self
            .groups
            .get(self.index)
            .ok_or("extra exact debit closure")?;
        let change = group.close(*debit, lane, changed)?;
        self.update(change)
    }

    fn deferred(&mut self, site: Discovery) {
        if self.failure.is_some() {
            return;
        }
        let Some(group) = self.groups.get_mut(self.index) else {
            return;
        };
        if matches!(group.kind, Kind::Returned(_))
            && self.funded_job != self.candidate.as_ref().map(|candidate| candidate.scope)
        {
            self.failure = Some("deferred result changed its funded job owner".to_owned());
            return;
        }
        if group.defer(site, self.candidate.as_ref(), self.root, self.actor) {
            self.advance_if_settled();
        }
    }

    fn update(&mut self, change: paid_group::Change) -> Result<(), &'static str> {
        let new_debit = change.debit();
        if self.expects_pure() && new_debit.is_some() && self.pure_grant.is_some() {
            return Err("paid local bought another debit before committed settlement");
        }
        if let Some(debit) = new_debit
            && !self.known_debits.insert(debit)
        {
            return Err("duplicate durable debit identity");
        }
        let group = &mut self.groups[self.index];
        let was_ready = group.ready;
        group.update(change);
        if !was_ready && group.ready {
            if self.expects_pure() {
                let owner = self
                    .candidate
                    .as_ref()
                    .ok_or("pure local has no exact owner")?
                    .scope;
                self.pure_grant = Some(PureGrant {
                    company: owner.company.as_uuid(),
                    actor: self.actor.ok_or("pure local has no actor")?,
                    run: owner.run.as_uuid(),
                    execution: owner.execution.as_uuid(),
                    job: owner.job.0,
                    turn: self.groups[self.index]
                        .worker_turn
                        .ok_or("pure local has no turn")?,
                    debit: new_debit.ok_or("pure local has no debit")?,
                });
            }
            self.receipt("ready", None);
        }
        self.advance_if_settled();
        Ok(())
    }

    fn expects_pure(&self) -> bool {
        matches!(
            self.groups.get(self.index).map(|group| group.kind),
            Some(Kind::Local(_))
        ) && self.candidate.as_ref().is_some_and(|candidate| {
            candidate.work == PollWork::Job
                && !matches!(candidate.step.as_str(), "scan" | "existing")
        })
    }

    fn allows_capacity_wait(&self, scope: ActivationRequest, wait: CapacityWait) -> bool {
        self.failure.is_none()
            && self.expects_pure()
            && self.pure_grant.is_none()
            && self.groups[self.index].worker_turn.is_none()
            && wait.scope == scope
            && self.candidate.as_ref().is_some_and(|candidate| {
                (candidate.scope, candidate.ordinal, candidate.park)
                    == (scope, wait.ordinal, wait.park)
                    && self.groups[self.index].kind.step().is_some_and(|step| {
                        step.matches(
                            &candidate.step,
                            candidate
                                .parent
                                .as_ref()
                                .map(|(name, ordinal)| (name.as_str(), *ordinal)),
                            candidate.child_wait,
                        )
                    })
            })
    }

    fn reject(&mut self, why: &str) {
        if self.failure.is_none() {
            let reason = format!("{:?} group {}: {why}", self.stage, self.index + 1);
            self.write("paid-failure", &json!({"reason": reason}));
            self.failure = Some(reason);
        }
    }

    fn pure_settle(
        &mut self,
        scope: ActivationRequest,
        steps: &[super::meta_r56_pure::CommittedStep],
    ) -> Result<(), &'static str> {
        let grant = self
            .pure_grant
            .as_ref()
            .ok_or("pure progression has no funded local")?;
        let owner = self
            .candidate
            .as_ref()
            .filter(|owner| owner.scope == scope)
            .ok_or("pure progression changed the selected scope")?;
        let [first, rest @ ..] = steps else {
            return Err("pure progression has no completion");
        };
        if !self.groups[self.index].settled()
            || grant.execution != first.execution
            || grant.job != first.job
            || owner.step != first.step
            || owner.scope.job.0 != grant.job
        {
            return Err("pure progression differs from the grant or its first close");
        }
        let start = match (self.profile, self.stage) {
            ("w1-profit", Stage::ModelReady) => Some(40),
            ("w1-profit-hooks", Stage::ModelReady) => Some(23),
            _ => None,
        };
        let head = start == Some(self.index);
        let tail = start.is_some_and(|index| self.index == index + 1);
        if head && let Ok(shape) = std::env::var("A3_R56_SHAPE") {
            let expected = match shape.as_str() {
                "grouped" => 2,
                "split" => 1,
                _ => return Err("unknown pure shape control"),
            };
            if steps.len() != expected {
                return Err("actual pure work differs from the declared shape");
            }
        }
        let last = match rest {
            [] => first,
            [second]
                if head
                    && self
                        .groups
                        .get(self.index + 1)
                        .is_some_and(|group| group.burst == self.groups[self.index].burst)
                    && first.next_execution == Some(second.execution)
                    && first.next_job == Some(second.job)
                    && first.execution != second.execution
                    && first.job != second.job
                    && first.step == "ranked_winner"
                    && first.route == "success"
                    && first.next_step.as_deref() == Some("rank_eligible") =>
            {
                second
            }
            _ => return Err("pure progression has an unregistered logical span"),
        };
        if (head
            && rest.is_empty()
            && (first.route != "success" || first.next_step.as_deref() != Some("rank_eligible")))
            || ((tail || !rest.is_empty())
                && (last.step != "rank_eligible"
                    || last.route != "choice:current"
                    || last.next_step.as_deref() != Some("performance")))
        {
            return Err("pure Profit progression differs from the verified current route");
        }
        if !healthy_pure_choice(&last.route, last.next_step.as_deref()) {
            return Err("pure progression chose an adverse authored branch");
        }
        if let Some(next) = &last.next_step {
            let planned = self
                .groups
                .get(self.index + steps.len())
                .and_then(|group| group.kind.step());
            if !planned.is_some_and(|planned| planned.matches_name(next))
                && !(last.step == "winner_evidence" && next == "model" && planned.is_none())
            {
                return Err("pure progression ended at an unexpected next step");
            }
        } else if !matches!(
            last.step.as_str(),
            "project" | "rest" | "created" | "shop_partial" | "hooks_partial"
        ) {
            return Err("pure progression ended before the planned next step");
        }
        if head || tail {
            self.next_pure_successor = last.next_execution.zip(last.next_job);
        }
        self.settle(Some(steps));
        self.pure_grant = None;
        self.index += steps.len() - 1;
        Ok(())
    }

    fn advance_if_settled(&mut self) {
        if self.groups[self.index].settled() && !self.expects_pure() {
            self.settle(None);
        }
    }

    fn settle(&mut self, committed: Option<&[super::meta_r56_pure::CommittedStep]>) {
        let group = &self.groups[self.index];
        match group.kind {
            Kind::Joint(..) | Kind::Model(_) => {
                assert!(self.funded_job.is_none());
                self.funded_job = self.candidate.as_ref().map(|candidate| candidate.scope);
            }
            Kind::Settled(..) => {
                self.funded_job = None;
            }
            _ => {}
        }
        if let Some(turn) = group.worker_turn {
            let worker = self
                .candidate
                .as_ref()
                .expect("funded group has exact candidate");
            self.committed_worker.push(reservations::WorkerGrant {
                turn,
                worker: worker.clone(),
                demand: group.kind.demand(),
            });
        }
        if let Some(turn) = group.request_turn {
            self.committed_request.push(reservations::RequestGrant {
                turn,
                positions: group.request_positions.clone(),
                debits: group.request_debits.clone(),
            });
        }
        self.receipt("settled", committed);
        self.index += 1;
    }
}

fn pin_from_exact(exact: &serde_json::Value) -> Result<Pin, &'static str> {
    let pin = &exact["pin"];
    Ok(Pin {
        company: pin["company"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or("missing charge company")?,
        connection: pin["connection"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or("missing charge connection")?,
        revision: pin["revision"]
            .as_i64()
            .ok_or("missing connection revision")?,
        credential_revision: pin["credential_revision"]
            .as_i64()
            .ok_or("missing credential revision")?,
    })
}

fn healthy_pure_choice(route: &str, successor: Option<&str>) -> bool {
    !matches!(
        route,
        "choice:stop" | "choice:stalled" | "choice:missing" | "choice:unavailable"
    ) && !matches!(
        successor,
        Some("wrong_scope" | "no_selection" | "stalled_scan")
    )
}

#[test]
fn meta_r56_capacity_wait_cannot_hide_a_paid_or_different_position() {
    use crate::application::workflow::activation::WorkflowJobId;
    use crate::domain::workflow::{CompanyId, ExecutionId, RunId};

    let scope = ActivationRequest {
        company: CompanyId::new(Uuid::new_v4()),
        run: RunId::new(Uuid::new_v4()),
        execution: ExecutionId::new(Uuid::new_v4()),
        job: WorkflowJobId(Uuid::new_v4()),
    };
    let mut state = audit_state("w1-profit", None);
    state.prepare(Stage::ModelReady);
    state.index = state
        .groups
        .iter()
        .position(
            |group| matches!(group.kind, Kind::Local(step) if step.matches_name("winner_evidence")),
        )
        .unwrap();
    state.candidate = Some(Candidate {
        scope,
        work: PollWork::Job,
        step: "winner_evidence".into(),
        parent: None,
        child_wait: None,
        ordinal: 1,
        park: None,
        financial: Uuid::new_v4(),
    });
    let wait = CapacityWait {
        scope,
        ordinal: 1,
        park: None,
        due: chrono::Utc::now(),
    };
    assert!(state.allows_capacity_wait(scope, wait));
    assert!(!state.allows_capacity_wait(scope, CapacityWait { ordinal: 2, ..wait }));
    assert!(!state.allows_capacity_wait(
        scope,
        CapacityWait {
            park: Some(Uuid::new_v4()),
            ..wait
        }
    ));
    state.candidate.as_mut().unwrap().step = "project".into();
    assert!(!state.allows_capacity_wait(scope, wait));
    state.candidate.as_mut().unwrap().step = "winner_evidence".into();
    state.groups[state.index].worker_turn = Some(Uuid::new_v4());
    assert!(!state.allows_capacity_wait(scope, wait));
}

#[test]
fn r56_authored_adverse_pure_choices_cannot_settle_healthy() {
    for source in [
        include_str!("../../../../samples/meta-w1-idea-generation.json"),
        include_str!("../../../../samples/meta-w1-idea-generation-profit.json"),
    ] {
        let graph: serde_json::Value = serde_json::from_str(source).unwrap();
        let steps = &graph["source"]["steps"];
        for (step, choice, target) in [
            ("match_shop", "stop", "wrong_scope"),
            ("qualify", "stop", "no_selection"),
            ("qualify", "stalled", "stalled_scan"),
            ("check_listing", "stop", "stalled_scan"),
            ("hook_progress", "stop", "stalled_scan"),
            ("preview_ok", "missing", "stalled_scan"),
        ] {
            assert_eq!(steps[step]["routes"]["choices"][choice], target);
            assert!(!healthy_pure_choice(
                &format!("choice:{choice}"),
                Some(target)
            ));
        }
        if steps.get("rank_eligible").is_some() {
            assert_eq!(
                steps["rank_eligible"]["routes"]["choices"]["unavailable"],
                "model"
            );
            assert!(!healthy_pure_choice("choice:unavailable", Some("model")));
            assert!(healthy_pure_choice("choice:current", Some("performance")));
        }
    }
}
