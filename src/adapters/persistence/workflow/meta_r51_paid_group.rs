use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;
use crate::application::workflow::lease::ProtectedAuthorityBoundary as Boundary;

#[derive(Clone, Copy)]
pub(super) struct Matches<'a> {
    pub owner: Option<&'a Candidate>,
    pub root: Option<Uuid>,
    pub actor: Option<Uuid>,
}

impl<'a> Matches<'a> {
    fn candidate(self, kind: Kind) -> Result<&'a Candidate, &'static str> {
        let owner = self.owner.ok_or("unowned worker paid group")?;
        let expected = kind.step().ok_or("worker touched a non-worker slot")?;
        if !matches!(owner.work, PollWork::Job | PollWork::Wait)
            || !expected.matches(
                &owner.step,
                owner
                    .parent
                    .as_ref()
                    .map(|(name, ordinal)| (name.as_str(), *ordinal)),
                owner.child_wait,
            )
        {
            return Err("unexpected worker step or child ordinal");
        }
        Ok(owner)
    }
}

#[derive(Debug)]
pub(super) struct Group {
    pub kind: Kind,
    pub burst: usize,
    pub ready: bool,
    positions: [u8; 4],
    outstanding: BTreeMap<Uuid, ObservedLane>,
    pub(super) worker_turn: Option<Uuid>,
    pub(super) request_turn: Option<RequestTurn>,
    pub(super) request_positions: Vec<(Purpose, Uuid, Position)>,
    pub(super) request_debits: Vec<Uuid>,
    request_finished: bool,
    alternative: bool,
    after_deferred: bool,
    answered: bool,
}

pub(super) enum Change {
    Charge {
        lane: Lane,
        debit: Uuid,
        key: ObservedLane,
        turn: Option<Uuid>,
        direct: bool,
    },
    Close(Uuid),
    Open(RequestTurn, Vec<(Purpose, Uuid, Position)>),
    Finish,
    ViewAfter {
        debit: Uuid,
        key: ObservedLane,
    },
}

impl Change {
    pub(super) fn debit(&self) -> Option<Uuid> {
        match self {
            Self::Charge { debit, .. } | Self::ViewAfter { debit, .. } => Some(*debit),
            _ => None,
        }
    }
}

fn exact_result(candidate: &Candidate, boundary: Boundary) -> bool {
    boundary
        == if candidate.step == "model" {
            Boundary::ModelResult
        } else {
            Boundary::ActionResult
        }
}

impl Group {
    pub(super) fn new(kind: Kind, burst: usize) -> Self {
        Self {
            kind,
            burst,
            ready: false,
            positions: [0; 4],
            outstanding: BTreeMap::new(),
            worker_turn: None,
            request_turn: None,
            request_positions: Vec::new(),
            request_debits: Vec::new(),
            request_finished: false,
            alternative: false,
            after_deferred: false,
            answered: false,
        }
    }

    pub(super) fn discovery(
        &self,
        scope: Matches<'_>,
        reason: Option<Discovery>,
        lane: Lane,
        debit: Uuid,
        key: &ObservedLane,
    ) -> Result<Change, &'static str> {
        let work = |activation| {
            scope
                .candidate(self.kind)
                .is_ok_and(|candidate| candidate.scope == activation)
        };
        let matched_scope = |root, viewer| scope.root == Some(root) && scope.actor == viewer;
        let mut direct = false;
        let valid = match (self.kind, reason) {
            (Kind::Setup(expected), None) => self.positions[lane.index()] == 0 && lane == expected,
            (Kind::Returned(_), Some(Discovery::Io(owner, boundary))) => {
                work(owner)
                    && scope
                        .owner
                        .is_some_and(|candidate| exact_result(candidate, boundary))
            }
            (
                Kind::Settled(_, _),
                Some(Discovery::Io(owner, Boundary::Completion) | Discovery::Completion(owner)),
            ) => {
                direct = true;
                work(owner) && self.positions == [0; 4]
            }
            (Kind::Guard, Some(Discovery::Guard(root, viewer))) => matched_scope(root, viewer),
            (Kind::View { before, denied, .. }, Some(Discovery::View(root, viewer, purpose)))
                if purpose == before =>
            {
                let before_count = self.positions[Lane::Audience.index()];
                matched_scope(root, viewer)
                    && self.outstanding.is_empty()
                    && !self.answered
                    && (before_count == 0 || !denied && before_count < 20 && self.after_deferred)
            }
            (
                Kind::View {
                    after,
                    denied: false,
                    ..
                },
                Some(Discovery::View(root, viewer, purpose)),
            ) if purpose == after => {
                if matched_scope(root, viewer)
                    && self.positions[0] > 0
                    && self.outstanding.is_empty()
                    && !self.answered
                    && !self.after_deferred
                    && lane == Lane::Audience
                {
                    return Ok(Change::ViewAfter {
                        debit,
                        key: key.clone(),
                    });
                }
                return Err("After does not belong to the immediately preceding Before");
            }
            _ => false,
        };
        if !valid || (!matches!(self.kind, Kind::Setup(_)) && lane != Lane::Audience) {
            return Err("unexpected paid canonical discovery purpose or repeated Before");
        }
        Ok(Change::Charge {
            lane,
            debit,
            key: key.clone(),
            turn: None,
            direct,
        })
    }

    pub(super) fn worker(
        &self,
        scope: Matches<'_>,
        lane: Lane,
        debit: Uuid,
        key: &ObservedLane,
        exact: &Value,
    ) -> Result<Change, &'static str> {
        let candidate = scope.candidate(self.kind)?;
        let proof = &exact["scope"];
        let selected = candidate.scope;
        if proof["company"] != json!(selected.company.as_uuid())
            || proof["run"] != json!(selected.run.as_uuid())
            || proof["execution"] != json!(selected.execution.as_uuid())
            || proof["job"] != json!(selected.job.0)
            || exact["financial"] != json!(candidate.financial)
            || candidate.ordinal < 0
        {
            return Err("worker charge differs from the exact selected scope");
        }
        if let Kind::Joint(_, data) = self.kind {
            let order = [Lane::Audience, data, Lane::Audience];
            let index = usize::from(self.positions.iter().sum::<u8>());
            if order.get(index) != Some(&lane) {
                return Err("joint paid positions must be audience, exact data, audience");
            }
        }
        let size = i64::from(self.kind.demand()[lane.index()]);
        let purpose = i64::from(self.positions[lane.index()]);
        if purpose >= size
            || exact["purpose"].as_i64() != Some(purpose)
            || exact["size"].as_i64() != Some(size)
        {
            return Err("worker charge has excess, wrong-order or wrong-width positions");
        }
        let turn = exact["turn"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or("missing worker turn")?;
        if self.worker_turn.is_some_and(|prior| prior != turn)
            || matches!(self.kind, Kind::Settled(_, _))
                && (candidate.park.is_none() || self.alternative)
            || !matches!(
                self.kind,
                Kind::Local(_) | Kind::Joint(_, _) | Kind::Model(_) | Kind::Settled(_, _)
            )
        {
            return Err("wrong worker generation or unearned parked settlement");
        }
        Ok(Change::Charge {
            lane,
            debit,
            key: key.clone(),
            turn: Some(turn),
            direct: false,
        })
    }

    pub(super) fn opened(
        &self,
        scope: Matches<'_>,
        turn: RequestTurn,
        viewer: Uuid,
        positions: &[(Purpose, Uuid, Position)],
    ) -> Result<Change, &'static str> {
        let [
            (first, binding, first_position),
            (second, other_binding, second_position),
        ] = positions
        else {
            return Err("request has no exact two held positions");
        };
        let (purposes, owns_subject) = match self.kind {
            Kind::Request { .. } => ((Purpose::ReadBinding, Purpose::AdmitBinding), true),
            Kind::NamedView(before, after) => ((before, after), scope.root == Some(*binding)),
            _ => return Err("unregistered protected request grant"),
        };
        if self.request_turn.is_some()
            || scope.actor != Some(viewer)
            || (*first, *second) != purposes
            || !owns_subject
            || binding != other_binding
            || first_position != second_position
            || first_position.pin.company != turn.company
        {
            return Err("unexpected protected request grant or wrong position ownership");
        }
        Ok(Change::Open(turn, positions.to_vec()))
    }

    pub(super) fn request_charge(
        &self,
        paid: &super::super::meta_r49_observation::PaidUse,
    ) -> Result<Change, &'static str> {
        let allowed = match self.kind {
            Kind::Request { denied: true } => 1,
            Kind::Request { denied: false } | Kind::NamedView(..) => 2,
            _ => return Err("protected use outside registered request"),
        };
        let index = usize::from(self.positions[0]);
        if index >= allowed
            || self.request_turn != Some(paid.turn)
            || usize::from(paid.ordinal) != index
            || self.request_positions.get(index)
                != Some(&(paid.purpose, paid.subject, paid.reserved.clone()))
            || paid.actual != paid.reserved
            || !self.outstanding.is_empty()
        {
            return Err("unexpected or out-of-order protected use");
        }
        Ok(Change::Charge {
            lane: Lane::Audience,
            debit: paid.debit,
            key: paid.actual.lane.clone(),
            turn: None,
            direct: false,
        })
    }

    pub(super) fn finished(&self, turn: RequestTurn, removed: u64) -> Result<Change, &'static str> {
        if self.request_turn != Some(turn)
            || removed != 1
            || self.request_finished
            || !self.outstanding.is_empty()
            || matches!(self.kind, Kind::NamedView(..)) && self.positions[0] != 2
        {
            return Err("protected request has wrong generation or left live positions");
        }
        Ok(Change::Finish)
    }

    pub(super) fn close(
        &self,
        debit: Uuid,
        key: &ObservedLane,
        changed: u64,
    ) -> Result<Change, &'static str> {
        if changed != 1 || self.outstanding.get(&debit) != Some(key) {
            return Err("wrong-owner, repeated or uncommitted durable debit close");
        }
        Ok(Change::Close(debit))
    }

    pub(super) fn defer(
        &mut self,
        site: Discovery,
        owner: Option<&Candidate>,
        root: Option<Uuid>,
        actor: Option<Uuid>,
    ) -> bool {
        if !self.outstanding.is_empty() {
            return false;
        }
        match (self.kind, site) {
            (Kind::Returned(_), Discovery::Io(step, boundary))
                if self.positions == [0; 4]
                    && owner.is_some_and(|owner| {
                        owner.scope == step && exact_result(owner, boundary)
                    }) =>
            {
                self.alternative = true;
                true
            }
            (
                Kind::View {
                    after,
                    denied: false,
                    ..
                },
                Discovery::View(subject, viewer, purpose),
            ) if Some(subject) == root
                && viewer == actor
                && purpose == after
                && self.positions[0] > 0
                && !self.answered =>
            {
                self.after_deferred = true;
                false
            }
            _ => false,
        }
    }

    pub(super) fn update(&mut self, change: Change) {
        match change {
            Change::Charge {
                lane,
                debit,
                key,
                turn,
                direct,
            } => {
                self.positions[lane.index()] += 1;
                if matches!(self.kind, Kind::Request { .. } | Kind::NamedView(..)) {
                    self.request_debits.push(debit);
                }
                self.ready = true;
                self.worker_turn = turn.or(self.worker_turn);
                self.alternative = direct;
                self.after_deferred = false;
                self.outstanding.insert(debit, key);
            }
            Change::Close(debit) => {
                self.outstanding.remove(&debit);
            }
            Change::Open(turn, positions) => {
                self.request_turn = Some(turn);
                self.request_positions = positions;
                self.ready = matches!(self.kind, Kind::Request { .. });
            }
            Change::Finish => self.request_finished = true,
            Change::ViewAfter { debit, key } => {
                self.answered = true;
                self.outstanding.insert(debit, key);
            }
        }
    }

    pub(super) fn verify_named_view(&mut self, before: Purpose) -> Result<(), &'static str> {
        if !matches!(self.kind, Kind::NamedView(expected, _) if expected == before)
            || !self.request_finished
            || self.answered
            || self.positions[0] != 2
            || !self.outstanding.is_empty()
        {
            return Err("saved view response lacks the exact completed protected pair");
        }
        self.answered = true;
        Ok(())
    }

    pub(super) fn settled(&self) -> bool {
        if !self.outstanding.is_empty() {
            return false;
        }
        match self.kind {
            Kind::Request { denied } => {
                self.request_finished && self.positions[0] == if denied { 1 } else { 2 }
            }
            Kind::NamedView(..) => self.request_finished && self.answered,
            Kind::View { denied: true, .. } => self.positions[0] == 1,
            Kind::View { .. } => self.answered,
            Kind::Returned(_) | Kind::Settled(..) if self.alternative => true,
            _ => self.positions == self.kind.demand(),
        }
    }
}

#[cfg(test)]
#[path = "meta_r51_paid_group_controls.rs"]
mod controls;
