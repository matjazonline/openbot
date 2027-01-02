use super::*;
use crate::{
    application::workflow::activation::WorkflowJobId,
    domain::workflow::{CompanyId, ExecutionId, RunId},
};

fn row(grant: &WorkerGrant, lane: &ObservedLane, pin: Pin, ticket: i64, seats: i16) -> WorkerRow {
    WorkerRow {
        ticket,
        order_number: 71,
        turn_id: grant.turn,
        job: grant.worker.scope.job.0,
        demand: seats,
        endpoint: lane.endpoint.clone(),
        credential: lane.credential.to_vec(),
        company: pin.company,
        run: grant.worker.scope.run.as_uuid(),
        execution: grant.worker.scope.execution.as_uuid(),
        scope: grant.worker.financial,
        connection: pin.connection,
        connection_revision: pin.revision,
        credential_revision: pin.credential_revision,
        ordinal: grant.worker.ordinal,
        park: None,
    }
}

#[test]
fn meta_r51_reservations_reject_two_heads_half_grant_and_a_foreign_credential() {
    let company = Uuid::new_v4();
    let pin = |revision| Pin {
        company,
        connection: Uuid::new_v4(),
        revision,
        credential_revision: 3,
    };
    let audience = ObservedLane::from_parts("http://127.0.0.1:19876/authority".to_owned(), [1; 32]);
    let shop = ObservedLane::from_parts("http://127.0.0.1:19876/mcp/shop".to_owned(), [2; 32]);
    let (audience_pin, shop_pin) = (pin(1), pin(3));
    let lanes = [
        Some((audience.clone(), audience_pin)),
        Some((shop.clone(), shop_pin)),
        None,
        None,
    ];
    let expected = [WorkerGrant {
        turn: Uuid::new_v4(),
        demand: [2, 1, 0, 0],
        worker: Candidate {
            scope: ActivationRequest {
                company: CompanyId::new(company),
                run: RunId::new(Uuid::new_v4()),
                execution: ExecutionId::new(Uuid::new_v4()),
                job: WorkflowJobId(Uuid::new_v4()),
            },
            work: PollWork::Job,
            step: "shop".to_owned(),
            parent: None,
            child_wait: None,
            ordinal: 1,
            park: None,
            financial: Uuid::new_v4(),
        },
    }];
    let a = || row(&expected[0], &audience, audience_pin, 71, 2);
    let b = || row(&expected[0], &shop, shop_pin, 72, 1);
    assert!(check_worker_grants(&expected, &lanes, vec![a(), b()]).is_ok());
    assert!(check_worker_grants(&expected, &lanes, vec![a()]).is_err());
    assert!(check_worker_grants(&expected, &lanes, vec![a(), b(), b()]).is_err());
    let mut second_head = b();
    second_head.order_number = 72;
    assert!(check_worker_grants(&expected, &lanes, vec![a(), second_head]).is_err());
    let mut foreign_credential = b();
    foreign_credential.credential = [9; 32].to_vec();
    assert!(check_worker_grants(&expected, &lanes, vec![a(), foreign_credential]).is_err());
}
