use super::*;

#[test]
fn meta_r51_view_requires_actual_current_after_deferral_before_repeating_a_paid_before() {
    let (run, actor) = (Uuid::new_v4(), Uuid::new_v4());
    let scope = Matches {
        owner: None,
        root: Some(run),
        actor: Some(actor),
    };
    let mut group = Group::new(
        Kind::View {
            before: Purpose::StepBefore,
            after: Purpose::StepAfter,
            denied: false,
        },
        1,
    );
    let before = Discovery::View(run, Some(actor), Purpose::StepBefore);
    let after = Discovery::View(run, Some(actor), Purpose::StepAfter);
    let key = ObservedLane::from_parts("http://127.0.0.1:19876/authority".to_owned(), [1; 32]);
    let charge = |group: &Group, side, debit| {
        group.discovery(scope, Some(side), Lane::Audience, debit, &key)
    };
    assert!(charge(&group, after, Uuid::new_v4()).is_err());
    let first = Uuid::new_v4();
    group.update(charge(&group, before, first).unwrap());
    group.update(group.close(first, &key, 1).unwrap());
    assert!(charge(&group, before, Uuid::new_v4()).is_err());
    assert!(!group.defer(
        Discovery::View(Uuid::new_v4(), Some(actor), Purpose::StepAfter),
        None,
        Some(run),
        Some(actor)
    ));
    assert!(charge(&group, before, Uuid::new_v4()).is_err());
    assert!(!group.defer(after, None, Some(run), Some(actor)));
    let next = Uuid::new_v4();
    group.update(charge(&group, before, next).unwrap());
    group.update(group.close(next, &key, 1).unwrap());
    let different_lane = group.discovery(scope, Some(after), Lane::Shop, Uuid::new_v4(), &key);
    assert!(different_lane.is_err());
    let final_debit = Uuid::new_v4();
    group.update(charge(&group, after, final_debit).unwrap());
    assert!(charge(&group, after, Uuid::new_v4()).is_err());
    group.update(group.close(final_debit, &key, 1).unwrap());
    assert!(group.settled());
}

#[test]
fn meta_r51_settlement_uses_one_direct_or_one_parked_group_and_never_renewal() {
    use crate::{
        application::workflow::activation::WorkflowJobId,
        domain::workflow::{CompanyId, ExecutionId, RunId},
    };
    let step =
        super::super::super::meta_r51_route::Route::named("w1").groups(Stage::PreviewReady)[2];
    let owner = Candidate {
        scope: ActivationRequest {
            company: CompanyId::new(Uuid::new_v4()),
            run: RunId::new(Uuid::new_v4()),
            execution: ExecutionId::new(Uuid::new_v4()),
            job: WorkflowJobId(Uuid::new_v4()),
        },
        work: PollWork::Job,
        step: "model".into(),
        parent: None,
        child_wait: None,
        ordinal: 1,
        park: Some(Uuid::new_v4()),
        financial: Uuid::new_v4(),
    };
    let scope = Matches {
        owner: Some(&owner),
        root: Some(owner.scope.run.as_uuid()),
        actor: None,
    };
    let key = ObservedLane::from_parts("http://127.0.0.1:19876/authority".to_owned(), [1; 32]);
    let request = |group: &Group, reason, debit| {
        group.discovery(scope, Some(reason), Lane::Audience, debit, &key)
    };
    let exact = |turn, purpose| {
        json!({
            "scope": {"company": owner.scope.company.as_uuid(), "run": owner.scope.run.as_uuid(),
                "execution": owner.scope.execution.as_uuid(), "job": owner.scope.job.0},
            "financial": owner.financial, "turn": turn, "purpose": purpose, "size": 4,
        })
    };
    let direct = Uuid::new_v4();
    let mut group = Group::new(step, 1);
    assert!(request(&group, Discovery::Renewal(owner.scope), direct).is_err());
    group.update(request(&group, Discovery::Completion(owner.scope), direct).unwrap());
    assert!(
        group
            .worker(
                scope,
                Lane::Audience,
                Uuid::new_v4(),
                &key,
                &exact(Uuid::new_v4(), 0)
            )
            .is_err()
    );
    group.update(group.close(direct, &key, 1).unwrap());
    assert!(group.settled());
    let mut group = Group::new(step, 1);
    let turn = Uuid::new_v4();
    for ordinal in 0..4 {
        let debit = Uuid::new_v4();
        let change = group
            .worker(scope, Lane::Audience, debit, &key, &exact(turn, ordinal))
            .unwrap();
        group.update(change);
        group.update(group.close(debit, &key, 1).unwrap());
    }
    assert!(group.settled());
    assert!(request(&group, Discovery::Completion(owner.scope), Uuid::new_v4()).is_err());
    assert!(
        group
            .worker(scope, Lane::Audience, Uuid::new_v4(), &key, &exact(turn, 4))
            .is_err()
    );
}

#[test]
fn r53_named_view_requires_one_exact_pair_and_the_finished_response() {
    use crate::adapters::persistence::workflow::meta_r49_observation::PaidUse;

    let (run, actor, company) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let owner = Matches {
        owner: None,
        root: Some(run),
        actor: Some(actor),
    };
    let turn = RequestTurn {
        company,
        request: Uuid::new_v4(),
        generation: Uuid::new_v4(),
    };
    let lane = ObservedLane::from_parts("http://127.0.0.1:19876/authority".to_owned(), [1; 32]);
    let position = Position {
        scope: Uuid::new_v4(),
        lane: lane.clone(),
        pin: Pin {
            company,
            connection: Uuid::new_v4(),
            revision: 1,
            credential_revision: 1,
        },
    };
    let before = Purpose::HistoryBefore;
    let after = Purpose::HistoryAfter;
    let positions = [
        (before, run, position.clone()),
        (after, run, position.clone()),
    ];
    let mut group = Group::new(Kind::NamedView(before, after), 1);

    assert!(group.opened(owner, turn, actor, &positions[..1]).is_err());
    let mut wrong = positions.clone();
    wrong[1].1 = Uuid::new_v4();
    assert!(group.opened(owner, turn, actor, &wrong).is_err());
    assert!(
        group
            .opened(owner, turn, Uuid::new_v4(), &positions)
            .is_err()
    );
    group.update(group.opened(owner, turn, actor, &positions).unwrap());
    assert!(!group.ready);
    assert!(group.opened(owner, turn, actor, &positions).is_err());
    assert!(
        group
            .discovery(
                owner,
                Some(Discovery::View(run, Some(actor), before)),
                Lane::Audience,
                Uuid::new_v4(),
                &lane
            )
            .is_err()
    );
    let charge = |purpose, ordinal| PaidUse {
        turn,
        invocation: Some(Uuid::new_v4()),
        ordinal,
        subject: run,
        purpose,
        actual: position.clone(),
        reserved: position.clone(),
        debit: Uuid::new_v4(),
        expires: chrono::Utc::now() + chrono::TimeDelta::seconds(40),
        charge_started: chrono::Utc::now(),
    };
    let first = charge(before, 0);
    let second = charge(after, 1);
    let mut wrong_turn = first.clone();
    wrong_turn.turn.generation = Uuid::new_v4();
    assert!(group.request_charge(&wrong_turn).is_err());
    assert!(group.request_charge(&second).is_err());
    group.update(group.request_charge(&first).unwrap());
    assert!(group.ready);
    assert!(group.request_charge(&first).is_err());
    assert!(group.request_charge(&second).is_err());
    assert!(group.close(first.debit, &lane, 0).is_err());
    group.update(group.close(first.debit, &lane, 1).unwrap());
    assert!(group.finished(turn, 1).is_err());
    group.update(group.request_charge(&second).unwrap());
    group.update(group.close(second.debit, &lane, 1).unwrap());
    assert!(!group.settled());
    assert!(group.verify_named_view(before).is_err());
    group.update(group.finished(turn, 1).unwrap());
    assert!(!group.settled());
    assert!(group.verify_named_view(Purpose::StepBefore).is_err());
    group.verify_named_view(before).unwrap();
    assert!(group.settled());
    assert!(group.verify_named_view(before).is_err());
}
