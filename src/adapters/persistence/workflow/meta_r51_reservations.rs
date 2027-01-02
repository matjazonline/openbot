use super::*;
use crate::adapters::persistence::PostgresPersistence;

#[derive(Clone)]
pub(super) struct WorkerGrant {
    pub turn: Uuid,
    pub worker: Candidate,
    pub demand: [u8; 4],
}

#[derive(Clone)]
pub(super) struct RequestGrant {
    pub turn: RequestTurn,
    pub positions: Vec<(Purpose, Uuid, Position)>,
    pub debits: Vec<Uuid>,
}

#[derive(sqlx::FromRow)]
struct WorkerRow {
    ticket: i64,
    order_number: i64,
    job: Uuid,
    demand: i16,
    endpoint: String,
    credential: Vec<u8>,
    turn_id: Uuid,
    company: Uuid,
    run: Uuid,
    execution: Uuid,
    scope: Uuid,
    connection: Uuid,
    connection_revision: i64,
    credential_revision: i64,
    ordinal: i32,
    park: Option<Uuid>,
}

impl WorkerRow {
    fn matches(&self, expected: &WorkerGrant, lane: &ObservedLane, pin: Pin, seats: u8) -> bool {
        let worker = &expected.worker;
        let scope = worker.scope;
        self.turn_id == expected.turn
            && self.job == scope.job.0
            && (self.company, self.run, self.execution)
                == (
                    scope.company.as_uuid(),
                    scope.run.as_uuid(),
                    scope.execution.as_uuid(),
                )
            && self.scope == worker.financial
            && self.ordinal == worker.ordinal
            && self.park == worker.park
            && self.demand == i16::from(seats)
            && self.endpoint == lane.endpoint
            && self.credential == lane.credential
            && (
                self.connection,
                self.connection_revision,
                self.credential_revision,
            ) == (pin.connection, pin.revision, pin.credential_revision)
    }
}

#[derive(sqlx::FromRow)]
struct RequestRow {
    company: Uuid,
    request: Uuid,
    queue_order: i64,
    position: i16,
    scope: Uuid,
    connection: Uuid,
    revision: i64,
    credential_revision: i64,
    endpoint: String,
    credential: Vec<u8>,
    generation: Uuid,
    charged_debit: Option<Uuid>,
}

impl RequestRow {
    fn matches(&self, expected: &RequestGrant, ordinal: usize) -> bool {
        let (_, _, position) = &expected.positions[ordinal];
        self.company == expected.turn.company
            && self.request == expected.turn.request
            && self.generation == expected.turn.generation
            && usize::try_from(self.position).ok() == Some(ordinal)
            && self.scope == position.scope
            && self.connection == position.pin.connection
            && self.revision == position.pin.revision
            && self.credential_revision == position.pin.credential_revision
            && self.endpoint == position.lane.endpoint
            && self.credential == position.lane.credential
            && self.charged_debit == expected.debits.get(ordinal).copied()
    }
}

pub(in crate::adapters::persistence::workflow) async fn seal_reservations(p: &PostgresPersistence) {
    assert_healthy();
    let (workers, requests, lanes, stage, limits) = audit(|state| {
        (
            state.committed_worker.clone(),
            state.committed_request.clone(),
            state.lanes.clone(),
            state.stage,
            state.route.placement_limits(),
        )
    })
    .unwrap();
    let worker_rows: Vec<WorkerRow> = sqlx::query_as(
        "SELECT ticket,order_number,job,demand,endpoint,credential,turn_id,company,run,execution,scope,
                connection,connection_revision,credential_revision,ordinal,park
         FROM a3_observed_mcp_worker_grant ORDER BY order_number,ticket",
    ).fetch_all(p.pool()).await.unwrap();
    let request_rows: Vec<RequestRow> = sqlx::query_as(
        "SELECT company,request,queue_order,position,scope,connection,revision,credential_revision,
                endpoint,credential,generation,charged_debit
         FROM a3_observed_mcp_request_use ORDER BY queue_order,position",
    )
    .fetch_all(p.pool())
    .await
    .unwrap();
    let physical = worker_rows.len();
    let placed: i64 = worker_rows
        .iter()
        .map(|row| i64::from(row.demand))
        .sum::<i64>()
        + request_rows.len() as i64;
    check_worker_grants(&workers, &lanes, worker_rows).unwrap();
    check_request_grants(&requests, request_rows).unwrap();
    if let Some((max_rows, max_held)) = limits {
        let (future_requests, future_held) = match stage {
            Stage::FileCommitted => (4, 8),
            Stage::ViewsVerified => (1, 2),
            _ => (0, 0),
        };
        assert!(
            physical + requests.len() + future_requests <= max_rows
                && placed + future_held <= max_held,
            "R53 {stage:?} left insufficient physical and held capacity for the original proof"
        );
    }
    let verified = verified_lane_peaks(p, &lanes).await;
    let live: (i64, i64, i64) = sqlx::query_as(
        "SELECT
      (SELECT count(*) FROM workflow_mcp_review_tickets),
      (SELECT count(*) FROM workflow_mcp_protected_requests),
      (SELECT count(*) FROM workflow_mcp_protected_request_keys)",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        live,
        (0, 0, 0),
        "R51 {stage:?} left a competing, stale or open owner"
    );
    audit(|state| {
        state.write(&format!("grant-audit-{stage:?}"), &json!({"stage": format!("{stage:?}"),
        "logical_worker": workers.len(), "physical_worker": physical, "request_parents": requests.len(),
        "held_placements": placed, "lanes": verified,
    }))
    });
}

#[derive(sqlx::FromRow)]
struct LanePeak {
    endpoint: String,
    credential: Vec<u8>,
    occupancy: i64,
    worker_held: i64,
    request_held: i64,
    worker_rows: i64,
    logical_owners: i64,
    request_keys: i64,
}

async fn verified_lane_peaks(
    p: &PostgresPersistence,
    lanes: &[Option<(ObservedLane, Pin)>; 4],
) -> Vec<serde_json::Value> {
    let peaks: Vec<LanePeak> = sqlx::query_as(
        "SELECT endpoint,credential,max(charged+worker_held+request_held) AS occupancy,
                max(worker_held) AS worker_held,max(request_held) AS request_held,
                max(worker_rows) AS worker_rows,max(logical_owners) AS logical_owners,
                max(request_keys) AS request_keys FROM a3_r51_lane_samples GROUP BY endpoint,credential",
    ).fetch_all(p.pool()).await.unwrap();
    peaks.into_iter().map(|peak| {
        let lane = [Lane::Audience, Lane::Shop, Lane::Marketing, Lane::Profit].into_iter().find(|lane| {
            lanes[lane.index()].as_ref().is_some_and(|(key, _)| {
                key.endpoint == peak.endpoint && key.credential == peak.credential.as_slice()
            })
        }).expect("sampled exact lane exists before grant");
        assert!(peak.occupancy <= 10 && peak.worker_held <= if lane == Lane::Audience { 4 } else { 1 });
        assert!(peak.request_held <= 2 && peak.worker_rows <= 2 && peak.logical_owners <= 1 && peak.request_keys <= 1);
        json!({"lane": format!("{lane:?}"), "occupancy": peak.occupancy, "worker_held": peak.worker_held,
            "request_held": peak.request_held, "worker_rows": peak.worker_rows,
            "logical_owners": peak.logical_owners, "request_keys": peak.request_keys})
    }).collect()
}

fn check_worker_grants(
    expected: &[WorkerGrant],
    lanes: &[Option<(ObservedLane, Pin)>; 4],
    rows: Vec<WorkerRow>,
) -> Result<(), &'static str> {
    let mut last_order = None;
    let mut offset = 0;
    for expected in expected {
        let size = expected.demand.iter().filter(|&&seats| seats != 0).count();
        let group = rows
            .get(offset..offset + size)
            .ok_or("missing or half worker grant")?;
        let order = group[0].order_number;
        if last_order.is_some_and(|previous| previous >= order)
            || group
                .iter()
                .any(|row| row.order_number != order || row.ticket < order)
        {
            return Err("non-FIFO worker grant, mixed generation or half grant");
        }
        for (index, seats) in expected
            .demand
            .into_iter()
            .enumerate()
            .filter(|(_, seats)| *seats != 0)
        {
            let (lane, pin) = lanes[index].as_ref().ok_or("unregistered exact lane")?;
            if group
                .iter()
                .filter(|row| row.matches(expected, lane, *pin, seats))
                .count()
                != 1
            {
                return Err("wrong exact worker position, credential or half grant");
            }
        }
        last_order = Some(order);
        offset += size;
    }
    if offset != rows.len() {
        return Err("unassigned or repeated physical worker grant");
    }
    Ok(())
}

fn check_request_grants(
    expected: &[RequestGrant],
    rows: Vec<RequestRow>,
) -> Result<(), &'static str> {
    if rows.len() != expected.len() * 2 {
        return Err("unassigned, missing or repeated request generation");
    }
    let mut last_order = None;
    let (pairs, remainder) = rows.as_chunks::<2>();
    debug_assert!(remainder.is_empty());
    for (expected, physical) in expected.iter().zip(pairs) {
        if last_order.is_some_and(|order| order >= physical[0].queue_order)
            || physical[0].queue_order != physical[1].queue_order
            || !physical
                .iter()
                .enumerate()
                .all(|(ordinal, row)| row.matches(expected, ordinal))
        {
            return Err("wrong request owner, held position, committed debit or order");
        }
        last_order = Some(physical[0].queue_order);
    }
    Ok(())
}

pub(in crate::adapters::persistence::workflow) async fn install_reservation_proof(
    p: &PostgresPersistence,
) {
    sqlx::raw_sql(include_str!("meta_r51_reservation_fixture.sql"))
        .execute(p.pool())
        .await
        .unwrap();
}

#[cfg(test)]
#[path = "meta_r51_reservation_controls.rs"]
mod controls;
