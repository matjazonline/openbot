use super::*;
use crate::adapters::persistence::workflow::{
    admission::protected_writer_fixture,
    mcp::review_permits,
    meta_financial_http::Purpose::{AdmitBinding, ReadBinding},
    meta_r49_observation::{self as observed, Evidence, PaidUse, Received, RequestTurn},
};
use crate::application::workflow::{
    manual::{self, StartRun, StartedRun},
    mcp::{McpActionUse, ReviewSessionAdmission},
    message_admission::WorkflowAdmitter,
};
use crate::domain::workflow::BindingRevision;
use serde::Serialize;
use std::path::Path;

pub(super) async fn start_observed(
    service: &(impl WorkflowAdmitter + ?Sized),
    command: StartRun,
    phase: &'static str,
) -> AppResult<StartedRun> {
    if !observed::enabled() {
        return manual::start(service, command).await;
    }
    start_invocation(service, command, phase, Uuid::new_v4()).await
}

async fn start_invocation(
    service: &(impl WorkflowAdmitter + ?Sized),
    command: StartRun,
    phase: &'static str,
    invocation: Uuid,
) -> AppResult<StartedRun> {
    observed::marker("manual_begin", || {
        json!({
            "invocation": invocation, "phase": phase,
            "company": command.company_id.as_uuid(), "actor": command.actor.user_id(),
            "binding": command.binding_id.as_uuid(),
        })
    });
    let outcome = observed::invoke(invocation, manual::start(service, command)).await;
    observed::marker("manual_return", || {
        let detail = match &outcome {
            Ok(run) => json!({"run": run.run.as_uuid(), "replayed": run.replayed}),
            Err(AppError::McpPreparationDeferred(until)) => json!({"deferred": until}),
            Err(AppError::Conflict(_)) => json!({"conflict": true}),
            Err(AppError::Forbidden(_)) => json!({"forbidden": true}),
            Err(_) => json!({"failed": true}),
        };
        json!({"invocation": invocation, "phase": phase, "result": detail})
    });
    outcome
}

#[derive(Clone, Debug)]
struct VerifiedUses {
    turn: RequestTurn,
    charges: Vec<PaidUse>,
}

fn uses(
    events: &[Received],
    invocation: Uuid,
    count: usize,
    require_finished: bool,
) -> Result<VerifiedUses, &'static str> {
    let bound: Vec<_> = events
        .iter()
        .filter_map(|event| {
            let Evidence::Bound {
                turn,
                invocation: registered,
                company,
                viewer,
                binding,
                scope: Some(scope),
                ..
            } = &event.evidence
            else {
                return None;
            };
            (*registered == invocation).then_some((
                event.monotonic_ns,
                *turn,
                *company,
                *viewer,
                *binding,
                *scope,
            ))
        })
        .collect();
    let [(bound_at, turn, company, viewer, binding, scope)] = bound.as_slice() else {
        return Err("manual invocation has no unique protected request turn");
    };
    let opened: Vec<_> = events
        .iter()
        .filter_map(|event| {
            let Evidence::Opened {
                turn: opened,
                invocation: Some(registered),
                viewer: admitted_viewer,
                expires,
                named_positions,
            } = &event.evidence
            else {
                return None;
            };
            (*opened == *turn && *registered == invocation && *admitted_viewer == *viewer)
                .then_some((event.monotonic_ns, expires, named_positions))
        })
        .collect();
    let [(opened_at, expires, positions)] = opened.as_slice() else {
        return Err("binding has no exact committed request grant");
    };
    if *opened_at > *bound_at || turn.company != *company || positions.len() != 2 {
        return Err("wrong committed request grant");
    }
    let finished: Vec<_> = events
        .iter()
        .filter_map(|event| match event.evidence {
            Evidence::Finished {
                turn: finished,
                removed,
            } if finished == *turn => Some((event.monotonic_ns, removed)),
            _ => None,
        })
        .collect();
    let finish_at = if require_finished {
        let [(at, 1)] = finished.as_slice() else {
            return Err("protected request cleanup was not confirmed");
        };
        *at
    } else {
        if !finished.is_empty() {
            return Err("the request completed before the live join");
        }
        u64::MAX
    };
    let charged: Vec<_> = events
        .iter()
        .filter_map(|event| {
            let Evidence::RequestCharge(paid) = &event.evidence else {
                return None;
            };
            if paid.invocation != Some(invocation) && paid.turn != *turn {
                return None;
            }
            Some((event.monotonic_ns, paid))
        })
        .collect();
    if charged.len() != count {
        return Err("the invocation has missing or repeated charge observations");
    }
    let mut charges = Vec::new();
    for (number, (at, paid)) in charged.into_iter().enumerate() {
        let purpose = [ReadBinding, AdmitBinding][number];
        let (expected_purpose, expected_subject, expected_position) = &positions[number];
        if at <= *bound_at
            || at >= finish_at
            || paid.turn != *turn
            || paid.invocation != Some(invocation)
            || usize::from(paid.ordinal) != number
            || paid.purpose != purpose
            || paid.purpose != *expected_purpose
            || paid.subject != *binding
            || paid.subject != *expected_subject
            || paid.reserved != *expected_position
            || paid.actual != paid.reserved
            || paid.actual.scope != *scope
            || paid.actual.pin.company != *company
            || paid.expires != **expires
            || charges
                .iter()
                .any(|previous: &PaidUse| previous.debit == paid.debit)
        {
            return Err("the exact committed charge does not match the admission position");
        }
        let owners = events
            .iter()
            .filter(|event| match &event.evidence {
                Evidence::RequestCharge(other) => {
                    other.debit == paid.debit && other.actual.lane == paid.actual.lane
                }
                Evidence::OtherCharge { debit, lane, .. } => {
                    *debit == paid.debit && lane == &paid.actual.lane
                }
                _ => false,
            })
            .count();
        if owners != 1 {
            return Err("the exact committed debit has multiple attributed owners");
        }
        let close_count = events
            .iter()
            .filter(|event| {
                matches!(&event.evidence, Evidence::DebitClosed { lane, debit, changed: 1, .. }
                if *debit == paid.debit && lane == &paid.actual.lane
                   && event.monotonic_ns >= at && event.monotonic_ns < finish_at)
            })
            .count();
        if close_count != 1 {
            return Err("the paid request does not have one exact committed debit closure");
        }
        charges.push(paid.as_ref().clone());
    }
    Ok(VerifiedUses {
        turn: *turn,
        charges,
    })
}

async fn verify_live(p: &PostgresPersistence, observation: &VerifiedUses) {
    let mut tx = a3_progress_read(p).await.unwrap();
    for charge in &observation.charges {
        let matched: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_protected_requests r
             JOIN workflow_mcp_protected_request_keys k ON (k.company_id,k.request_id)=(r.company_id,r.id)
             JOIN workflow_mcp_protected_request_uses u
               ON (u.company_id,u.request_id,u.endpoint,u.credential)=(k.company_id,k.request_id,k.endpoint,k.credential)
             JOIN workflow_mcp_review_debits d ON (d.endpoint,d.credential,d.id)=(u.endpoint,u.credential,u.charged_debit)
             WHERE (r.company_id,r.id,r.generation,r.turn_expires_at)=($1,$2,$3,$4)
                 AND (u.position,u.scope_id,u.connection_id,u.connection_revision,u.credential_revision)=($5,$6,$7,$8,$9)
                 AND (d.id,d.endpoint,d.credential,d.discovery_company_id,d.discovery_connection_id,
                      d.discovery_revision,d.discovery_credential_revision,d.expires_at)=($10,$11,$12,$1,$13,$14,$15,$4)
                 AND d.origin_turn IS NULL AND d.origin_purpose IS NULL AND d.closed_at IS NOT NULL
                 AND d.retain_until>statement_timestamp())",
        )
        .bind(charge.turn.company)
        .bind(charge.turn.request)
        .bind(charge.turn.generation)
        .bind(charge.expires)
        .bind(i16::from(charge.ordinal))
        .bind(charge.reserved.scope)
        .bind(charge.reserved.pin.connection)
        .bind(charge.reserved.pin.revision)
        .bind(charge.reserved.pin.credential_revision)
        .bind(charge.debit)
        .bind(&charge.actual.lane.endpoint)
        .bind(charge.actual.lane.credential.as_slice())
        .bind(charge.actual.pin.connection)
        .bind(charge.actual.pin.revision)
        .bind(charge.actual.pin.credential_revision)
        .fetch_one(&mut *tx).await.unwrap();
        assert!(
            matched,
            "the live request, use and exact retained debit join"
        );
    }
    tx.rollback().await.unwrap();
}

async fn verify_finished(p: &PostgresPersistence, observation: &VerifiedUses) {
    let missing: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT FROM workflow_mcp_protected_requests WHERE (company_id,id)=($1,$2))
            AND NOT EXISTS(SELECT FROM workflow_mcp_protected_request_keys WHERE (company_id,request_id)=($1,$2))
            AND NOT EXISTS(SELECT FROM workflow_mcp_protected_request_uses WHERE (company_id,request_id)=($1,$2))",
    ).bind(observation.turn.company).bind(observation.turn.request)
        .fetch_one(p.pool()).await.unwrap();
    assert!(
        missing,
        "the exact request and its cascaded attribution rows were retired"
    );
    for charge in &observation.charges {
        let retained: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_review_debits
             WHERE (endpoint,credential,id)=($1,$2,$3)
                AND origin_turn IS NULL AND origin_purpose IS NULL
                AND closed_at IS NOT NULL AND retain_until=least(expires_at,closed_at)+interval '60 seconds'
                AND retain_until>statement_timestamp())",
        ).bind(&charge.actual.lane.endpoint).bind(charge.actual.lane.credential.as_slice())
            .bind(charge.debit).fetch_one(p.pool()).await.unwrap();
        assert!(retained, "the exact paid row survives request cleanup");
    }
}

pub(super) async fn assert_command(
    p: &PostgresPersistence,
    company: CompanyId,
    actor: Uuid,
    binding: WorkflowBindingId,
    key: &str,
    run: Option<RunId>,
) {
    let key = manual::manual_key(key).unwrap();
    let saved: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT c.run_id, r.actor_id=$3 AND r.binding_id=$4 AND r.meta_financial_scope IS NOT NULL FROM workflow_admission_commands c
         JOIN workflow_runs r ON (r.company_id,r.id)=(c.company_id,c.run_id)
         WHERE (c.company_id,c.command_key)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(key.as_str())
    .bind(actor)
    .bind(binding.as_uuid())
    .fetch_optional(p.pool())
    .await
    .unwrap();
    assert_eq!(saved, run.map(|run| (run.as_uuid(), true)));
}

pub(super) async fn calibrate(
    directory: &Path,
    p: &PostgresPersistence,
    service: &(impl WorkflowAdmitter + ?Sized),
    request: impl Fn(&str) -> StartRun,
    revision: BindingRevision,
    financial: Uuid,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
) {
    let first = request("r49-same-pin-first");
    let second = request("r49-same-pin-second");
    let company = first.company_id;
    let actor = first.actor.user_id();
    let binding = first.binding_id;
    let first_id = Uuid::new_v4();
    let second_id = Uuid::new_v4();
    let one = protected_writer_fixture::hold(
        company,
        binding,
        &manual::manual_key(&first.idempotency_key).unwrap(),
    );
    let two = protected_writer_fixture::hold(
        company,
        binding,
        &manual::manual_key(&second.idempotency_key).unwrap(),
    );
    let starts = async {
        tokio::join!(
            start_invocation(service, first, "r49-same-pin-first", first_id),
            start_invocation(service, second, "r49-same-pin-second", second_id)
        )
    };
    let check_before_release = async {
        tokio::time::timeout(Duration::from_secs(25), async {
            tokio::join!(one.prepared.notified(), two.prepared.notified());
        })
        .await
        .unwrap();
        let events = observed::snapshot();
        let first = uses(&events, first_id, 2, false).unwrap();
        let second = uses(&events, second_id, 2, false).unwrap();
        assert_ne!(first.turn.request, second.turn.request);
        assert_ne!(first.turn.generation, second.turn.generation);
        assert_eq!(first.charges[0].actual, second.charges[0].actual);
        let debits: std::collections::BTreeSet<_> = first
            .charges
            .iter()
            .chain(&second.charges)
            .map(|charge| charge.debit)
            .collect();
        assert_eq!(debits.len(), 4);
        verify_live(p, &first).await;
        verify_live(p, &second).await;
        one.resume.notify_one();
        two.resume.notify_one();
    };
    let ((first, second), ()) = tokio::join!(starts, check_before_release);
    let first = first.unwrap();
    let second = second.unwrap();
    assert_ne!(first.run, second.run);
    assert!(!first.replayed && !second.replayed);
    let events = observed::snapshot();
    let first_paid = uses(&events, first_id, 2, true).unwrap();
    let second_paid = uses(&events, second_id, 2, true).unwrap();
    verify_finished(p, &first_paid).await;
    verify_finished(p, &second_paid).await;
    assert_command(
        p,
        company,
        actor,
        binding,
        "r49-same-pin-first",
        Some(first.run),
    )
    .await;
    assert_command(
        p,
        company,
        actor,
        binding,
        "r49-same-pin-second",
        Some(second.run),
    )
    .await;
    falsify(&events, first_id, &second_paid.charges[0]);
    observed::marker("verified_same_pin_cleanup", || {
        json!({
            "roots": [first.run.as_uuid(), second.run.as_uuid()], "debits": 4,
        })
    });

    let outsider = a3_install_outsider(p, company).await;
    let mut unavailable = request("r49-pre-grant-denial");
    unavailable.actor = outsider;
    let pre_grant = Uuid::new_v4();
    let denial = start_invocation(service, unavailable, "r49-pre-grant-denial", pre_grant).await;
    assert!(
        matches!(denial, Err(AppError::Forbidden(_) | AppError::NotFound(_))),
        "{denial:?}"
    );
    assert!(!observed::snapshot().iter().any(|entry| matches!(
        &entry.evidence, Evidence::RequestCharge(paid) if paid.invocation == Some(pre_grant)
    )));
    assert_command(
        p,
        company,
        outsider.user_id(),
        binding,
        "r49-pre-grant-denial",
        None,
    )
    .await;

    let stale_revision = BindingRevision::new(revision.get() + 1).unwrap();
    let refused = a3_wait_financial_permit(|| {
        let mut command = request("r49-verified-stale");
        command.expected_binding_revision = Some(stale_revision);
        start_observed(service, command, "r49-verified-stale")
    })
    .await;
    assert!(matches!(refused, Err(AppError::Conflict(_))), "{refused:?}");
    let snapshot = observed::snapshot();
    let stale_id = returned_invocation(&snapshot, "r49-verified-stale", |result| {
        result["conflict"] == true
    });
    let recorded = uses(&snapshot, stale_id, 1, true).unwrap();
    verify_finished(p, &recorded).await;
    assert_command(p, company, actor, binding, "r49-verified-stale", None).await;

    let shutdown = CancellationToken::new();
    let result = Box::pin(drive_a3_tree_to(
        p,
        worker,
        company,
        first.run,
        &shutdown,
        Some(("match_shop", None)),
    ))
    .await;
    assert!(result.is_some(), "the actual protected Shop stage advanced");
    assert!(observed::snapshot().iter().any(|event| matches!(
        &event.evidence, Evidence::OtherCharge { owner: "worker_authority", exact, .. }
            if exact["scope"]["run"] == json!(first.run.as_uuid())
    )));
    let pin = super::super::meta_financial::binding_request_scope(p, company, financial, actor)
        .await
        .unwrap();
    Box::pin(verify_fenced_data(&pin.identity)).await;
    for _ in 0..=10 {
        match review_permits::reserve_discovery(p, &pin.identity, pin.pin)
            .await
            .unwrap()
        {
            ReviewSessionAdmission::Granted { id, .. } => {
                review_permits::close(p, &pin.identity, id, None)
                    .await
                    .unwrap();
            }
            ReviewSessionAdmission::Deferred(_) => break,
        }
    }
    let deferred_id = Uuid::new_v4();
    let deferred = start_invocation(
        service,
        request("r49-deferred"),
        "r49-deferred",
        deferred_id,
    )
    .await;
    assert!(
        matches!(deferred, Err(AppError::McpPreparationDeferred(_))),
        "{deferred:?}"
    );
    assert!(!observed::snapshot().iter().any(|event| matches!(
        &event.evidence, Evidence::RequestCharge(paid) if paid.invocation == Some(deferred_id)
    )));
    assert_command(p, company, actor, binding, "r49-deferred", None).await;

    let resolved = a3_wait_financial_permit(|| {
        start_observed(service, request("r49-deferred"), "r49-deferred-retried")
    })
    .await
    .unwrap();
    assert!(!resolved.replayed);
    assert_command(
        p,
        company,
        actor,
        binding,
        "r49-deferred",
        Some(resolved.run),
    )
    .await;
    std::fs::write(directory.join("r49-request-calibration-ready"), b"OK").unwrap();
    assert_eq!(peer_signal(directory, "revoked").await, b"OK");
    let denied = a3_wait_financial_permit(|| {
        start_observed(
            service,
            request("r49-paid-native-denial"),
            "r49-paid-native-denial",
        )
    })
    .await;
    assert!(matches!(denied, Err(AppError::Forbidden(_))), "{denied:?}");
    let snapshot = observed::snapshot();
    let denied_id = returned_invocation(&snapshot, "r49-paid-native-denial", |result| {
        result["forbidden"] == true
    });
    let recorded = uses(&snapshot, denied_id, 1, true).unwrap();
    verify_finished(p, &recorded).await;
    assert_command(p, company, actor, binding, "r49-paid-native-denial", None).await;
    assert!(observed::healthy());
    observed::marker(
        "r49_calibrated",
        || json!({"same_pin": 2, "stale": 1, "deferred": 1, "native_denial": 1}),
    );
    a3_peer_json(
        directory,
        "r49-request-calibrated.json",
        &json!({"state": "verified"}),
    );
}

async fn verify_fenced_data(identity: &ReviewSessionIdentity) {
    use super::super::mcp_tests::support::{Call, integration_claim, mcp_setup};
    let setup = mcp_setup(Call::Json).await;
    let claimant = integration_claim(&setup).await;
    let p = &setup.fixture.persistence;
    let grant = a3_wait_financial_permit(|| async {
        match p.reserve_review_session(claimant.fence, identity).await? {
            ReviewSessionAdmission::Deferred(until) => Err(AppError::McpPreparationDeferred(until)),
            ReviewSessionAdmission::Granted { id, .. } => Ok(id),
        }
    })
    .await
    .unwrap();
    let exact: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_mcp_review_debits
         WHERE (endpoint,credential,id,job_id,execution_generation)=($1,$2,$3,$4,$5)
           AND origin_turn IS NULL AND discovery_connection_id IS NULL)",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .bind(grant)
    .bind(claimant.fence.scope.job.0)
    .bind(claimant.fence.generation.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(
        exact,
        "the fenced worker debit belongs to the actual live generation"
    );
    let recorded = observed::snapshot().iter().any(|event| matches!(
        &event.evidence, Evidence::OtherCharge { owner: "worker_data", debit, exact, .. }
            if *debit == grant && exact["execution_generation"] == json!(claimant.fence.generation.0)
    ));
    assert!(
        recorded,
        "a fenced worker debit cannot be attributed to an admission request"
    );
    p.close_review_session(identity, grant, None).await.unwrap();
}

fn returned_invocation(
    events: &[Received],
    phase: &str,
    matches_result: impl Fn(&Value) -> bool,
) -> Uuid {
    let mut matches = events.iter().filter_map(|event| match &event.evidence {
        Evidence::Marker {
            name: "manual_return",
            detail,
        } if detail["phase"] == phase && matches_result(&detail["result"]) => {
            Some(serde_json::from_value(detail["invocation"].clone()).unwrap())
        }
        _ => None,
    });
    let invocation = matches
        .next()
        .expect("the real protected manual invocation returned");
    assert!(
        matches.next().is_none(),
        "multiple invocations returned the selected result"
    );
    invocation
}

fn falsify(events: &[Received], invocation: Uuid, foreign: &PaidUse) {
    let target = events
        .iter()
        .position(|event| {
            matches!(
                &event.evidence, Evidence::RequestCharge(paid)
                    if paid.invocation == Some(invocation) && paid.ordinal == 0
            )
        })
        .unwrap();
    let mut missing = events.to_vec();
    missing.remove(target);
    assert!(uses(&missing, invocation, 2, true).is_err());
    let mut duplicate = events.to_vec();
    duplicate.push(events[target].clone());
    assert!(uses(&duplicate, invocation, 2, true).is_err());
    let mut late = events.to_vec();
    late.retain(|event| !matches!(&event.evidence, Evidence::RequestCharge(_)));
    assert!(uses(&late, invocation, 2, true).is_err());
    for corrupt in [
        |paid: &mut PaidUse, foreign: &PaidUse| paid.turn.generation = foreign.turn.generation,
        |paid: &mut PaidUse, foreign: &PaidUse| paid.turn.request = foreign.turn.request,
        |paid: &mut PaidUse, _: &PaidUse| paid.ordinal = 1,
        |paid: &mut PaidUse, _: &PaidUse| paid.purpose = AdmitBinding,
        |paid: &mut PaidUse, _: &PaidUse| paid.subject = Uuid::new_v4(),
        |paid: &mut PaidUse, _: &PaidUse| paid.actual.scope = Uuid::new_v4(),
        |paid: &mut PaidUse, _: &PaidUse| paid.actual.pin.connection = Uuid::new_v4(),
        |paid: &mut PaidUse, foreign: &PaidUse| paid.debit = foreign.debit,
    ] as [fn(&mut PaidUse, &PaidUse); 8]
    {
        let mut changed = events.to_vec();
        let Evidence::RequestCharge(paid) = &mut changed[target].evidence else {
            unreachable!();
        };
        corrupt(paid, foreign);
        assert!(uses(&changed, invocation, 2, true).is_err());
    }
}

pub(super) async fn verified_strict_admission(p: &PostgresPersistence, phase: &str, run: RunId) {
    let events = observed::snapshot();
    let invocation = returned_invocation(&events, phase, |result| {
        result["run"] == json!(run.as_uuid())
    });
    let record = uses(&events, invocation, 2, true).unwrap();
    let bound = events
        .iter()
        .find_map(|event| match event.evidence {
            Evidence::Bound {
                invocation: id,
                company,
                viewer,
                binding,
                revision,
                publication,
                scope: Some(financial),
                ..
            } if id == invocation => {
                Some((company, viewer, binding, revision, publication, financial))
            }
            _ => None,
        })
        .unwrap();
    let (company, viewer, binding, revision, publication, financial) = bound;
    let key = manual::manual_key(phase).unwrap();
    let mapped: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_admission_commands c
         JOIN workflow_runs r ON (r.company_id,r.id)=(c.company_id,c.run_id)
         WHERE (c.company_id,c.command_key,r.id,r.actor_id,r.binding_id,r.binding_revision,
                r.version_id,r.meta_financial_scope)=($1,$2,$3,$4,$5,$6,$7,$8))",
    )
    .bind(company)
    .bind(key.as_str())
    .bind(run.as_uuid())
    .bind(viewer)
    .bind(binding)
    .bind(i64::try_from(revision).unwrap())
    .bind(publication)
    .bind(financial)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(
        mapped,
        "the admitted run must have the exact protected binding and command"
    );
    observed::marker("verified_strict_admission", || {
        json!({
            "root": run.as_uuid(), "phase": phase, "request": record.turn,
        })
    });
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
struct PeerClock {
    utc_before_start: chrono::DateTime<chrono::Utc>,
    utc_after_start: chrono::DateTime<chrono::Utc>,
    budget_seconds: u64,
}

static CLOCK: std::sync::OnceLock<PeerClock> = std::sync::OnceLock::new();

pub(super) async fn load_clock(directory: &Path) {
    let clock: PeerClock =
        serde_json::from_slice(&peer_signal(directory, "r49-exchange-clock.json").await).unwrap();
    assert_eq!(clock.budget_seconds, 600);
    assert!(clock.utc_before_start <= clock.utc_after_start);
    assert!(CLOCK.set(clock).is_ok());
    observed::marker("native_clock_anchor", || json!(clock));
}

fn require_request_attribution(events: &[Received]) {
    for entry in events {
        let Evidence::RequestCharge(paid) = &entry.evidence else {
            continue;
        };
        let matching_grants: Vec<_> = events
            .iter()
            .filter_map(|candidate| match &candidate.evidence {
                Evidence::Opened {
                    turn,
                    invocation,
                    expires,
                    named_positions,
                    ..
                } if *turn == paid.turn
                    && *invocation == paid.invocation
                    && *expires == paid.expires
                    && candidate.monotonic_ns < entry.monotonic_ns =>
                {
                    Some(named_positions)
                }
                _ => None,
            })
            .collect();
        let [positions] = matching_grants.as_slice() else {
            panic!("R49 request debit has no unique committed grant");
        };
        let Some((purpose, subject, reserved)) = positions.get(usize::from(paid.ordinal)) else {
            panic!("R49 request debit has no named position");
        };
        assert_eq!(
            (*purpose, *subject, reserved),
            (paid.purpose, paid.subject, &paid.reserved)
        );
        assert_eq!(paid.reserved.lane, paid.actual.lane);
        assert!(entry.utc >= paid.charge_started);
        let closure = events
            .iter()
            .find(|candidate| {
                matches!(
                    &candidate.evidence, Evidence::DebitClosed { lane, debit, changed: 1, .. }
                        if *debit == paid.debit && lane == &paid.actual.lane
                           && candidate.monotonic_ns >= entry.monotonic_ns
                )
            })
            .expect("a committed paid request has a separate confirmed closed debit");
        let retired = events
            .iter()
            .filter(|candidate| {
                matches!(
                    candidate.evidence, Evidence::Finished { turn, removed: 1 }
                        if turn == paid.turn && candidate.monotonic_ns >= closure.monotonic_ns
                )
            })
            .count();
        assert_eq!(retired, 1, "the exact request was independently removed");
    }
}

pub(super) async fn verify_terminal(directory: &Path) {
    let outcome: Value =
        serde_json::from_slice(&peer_signal(directory, "r49-exchange-outcome.json").await).unwrap();
    assert!(observed::healthy(), "the paid observation lost trace data");
    require_request_attribution(&observed::snapshot());
    assert_eq!(outcome["authentic_ack"], true, "{outcome}");
    assert_eq!(outcome["timed_out"], false, "{outcome}");
    assert!(outcome["elapsed_ns"].as_u64().unwrap() <= 600_000_000_000);
    observed::marker("native_verified_terminal", || outcome);
}

type UtcDate = chrono::DateTime<chrono::Utc>;

#[derive(Serialize)]
struct LaneSample {
    pub lane: observed::Lane,
    pub required: i16,
    pub fifo: Option<i64>,
    pub charged: Vec<(Uuid, UtcDate, UtcDate, Option<UtcDate>)>,
    pub held: Vec<(Uuid, String, i16, UtcDate)>,
    pub retry_after: Option<UtcDate>,
    pub earliest_full_group: Option<UtcDate>,
}

#[derive(Serialize)]
pub(super) struct PaidWait {
    company: Uuid,
    root: Uuid,
    job: Uuid,
    run: Uuid,
    execution: Uuid,
    scope: Uuid,
    park: Option<Uuid>,
    ordinal: i32,
    due: UtcDate,
    database_clock: UtcDate,
    before_read: UtcDate,
    lanes: Vec<LaneSample>,
}

impl PaidWait {
    pub(super) fn note(self, after_read: UtcDate) -> Result<(), String> {
        let clock = CLOCK.get().unwrap();
        let limit = chrono::TimeDelta::seconds(i64::try_from(clock.budget_seconds).unwrap());
        let latest_cutoff = clock.utc_after_start + limit;
        let earliest_cutoff = clock.utc_before_start + limit;
        let optimistic = self
            .lanes
            .iter()
            .filter_map(|lane| lane.earliest_full_group)
            .max();
        let proven_cutoff = proves_late_credit(
            (self.before_read, self.database_clock, after_read),
            (earliest_cutoff, latest_cutoff),
            optimistic,
        );
        observed::marker("paid_wait", || {
            json!({
                "wait": self,
                "after_read": after_read,
                "earliest_native_cutoff": earliest_cutoff,
                "latest_native_cutoff": latest_cutoff,
                "optimistic_paid_floor": optimistic,
                "proven_fixture_cutoff": proven_cutoff,
            })
        });
        if proven_cutoff {
            return Err(format!(
                "R49 strict native cutoff precedes the unavoidable paid release for {}/{} at {:?}",
                self.job, self.ordinal, optimistic,
            ));
        }
        Ok(())
    }
}

fn proves_late_credit(
    (before_read, database_clock, after_read): (UtcDate, UtcDate, UtcDate),
    (earliest_cutoff, latest_cutoff): (UtcDate, UtcDate),
    optimistic: Option<UtcDate>,
) -> bool {
    before_read <= database_clock
        && database_clock <= after_read
        && after_read <= earliest_cutoff
        && optimistic.is_some_and(|return_at| return_at > latest_cutoff)
}

fn release_for_group(closed: &[(Uuid, UtcDate)], required: i16) -> Option<UtcDate> {
    let occupied = i64::try_from(closed.len()).unwrap();
    let deficit = occupied + i64::from(required) - review_permits::fixture_lane_capacity();
    let sufficient = usize::try_from(deficit - 1).ok()?;
    closed.get(sufficient).map(|(_, returns)| *returns)
}

pub(super) async fn paid_wait_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    root: RunId,
    clock: &A3QuotaClock,
    witness: &A3FrontierWitness,
    before_read: UtcDate,
) -> Result<Option<PaidWait>, String> {
    if CLOCK.get().is_none()
        || witness.generation.is_some()
        || clock.eligible
        || !clock.matches(witness.position.0, witness.position.1, witness.position.2)
    {
        return Ok(None);
    }
    use crate::adapters::persistence::workflow::polling::CANDIDATES_BEFORE_FINANCIAL_WAIT_SQL;
    let frontier = format!(
        "WITH candidates AS ({CANDIDATES_BEFORE_FINANCIAL_WAIT_SQL}
                  AND (run.company_id,run.lineage_root_run_id)=($1,$2))
         SELECT q.run_id,q.execution_id,r.meta_financial_scope,j.meta_financial_retry_at,
                transaction_timestamp()
         FROM candidates q
         JOIN workflow_runs r ON (r.company_id,r.id)=(q.company_id,q.run_id)
         JOIN background_tasks j ON (j.company_id,j.id)=(q.company_id,q.job_id)
         WHERE (SELECT count(*) FROM candidates)=1 AND (j.id,j.attempt_ordinal)=($3,$4)
           AND j.meta_financial_park_attempt IS NOT DISTINCT FROM $5
           AND j.meta_financial_retry_at>transaction_timestamp()
           AND r.meta_financial_scope IS NOT NULL",
    );
    let row: Option<(Uuid, Uuid, Uuid, UtcDate, UtcDate)> = sqlx::query_as(&frontier)
        .bind(company.as_uuid())
        .bind(root.as_uuid())
        .bind(clock.job)
        .bind(clock.ordinal)
        .bind(clock.park)
        .fetch_optional(&mut *db)
        .await
        .map_err(|error| error.to_string())?;
    let Some((run, execution, scope, due, database_clock)) = row else {
        return Ok(None);
    };
    let mut lanes = Vec::new();
    for lane in &clock.lanes {
        let charged: Vec<(Uuid, UtcDate, UtcDate, Option<UtcDate>)> = sqlx::query_as(
            "SELECT id,expires_at,retain_until,closed_at FROM workflow_mcp_review_debits
             WHERE (endpoint,credential)=($1,$2) AND retain_until>transaction_timestamp()
             ORDER BY retain_until,id LIMIT 11",
        )
        .bind(&lane.endpoint)
        .bind(&lane.credential)
        .fetch_all(&mut *db)
        .await
        .map_err(|error| error.to_string())?;
        let held: Vec<(Uuid, String, i16, UtcDate)> = sqlx::query_as(
            "SELECT q.turn_id,'worker'::text,(q.authority_size-q.authority_used)::smallint,q.turn_expires_at
              FROM workflow_mcp_review_tickets q
              WHERE (q.endpoint,q.credential)=($1,$2) AND q.turn_expires_at>transaction_timestamp()
                AND q.authority_used<q.authority_size
             UNION ALL
             SELECT r.id,'request'::text,1::smallint,r.turn_expires_at
               FROM workflow_mcp_protected_request_uses u
               JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(u.company_id,u.request_id)
               WHERE (u.endpoint,u.credential)=($1,$2) AND u.charged_debit IS NULL
                 AND r.turn_expires_at>transaction_timestamp()
             LIMIT 11",
        ).bind(&lane.endpoint).bind(&lane.credential)
            .fetch_all(&mut *db).await.map_err(|error| error.to_string())?;
        let retry_after: Option<UtcDate> = sqlx::query_scalar(
            "SELECT retry_after FROM workflow_mcp_review_limits WHERE (endpoint,credential)=($1,$2)",
        ).bind(&lane.endpoint).bind(&lane.credential).fetch_one(&mut *db).await
            .map_err(|error| error.to_string())?;
        let units = i64::try_from(charged.len()).unwrap()
            + held
                .iter()
                .map(|(_, _, amount, _)| i64::from(*amount))
                .sum::<i64>();
        if units > review_permits::fixture_lane_capacity() {
            return Err("R49 paid capacity exceeded ten charged and held units".to_owned());
        }
        let closed: Vec<_> = charged
            .iter()
            .filter_map(|(id, _, retain, closed)| closed.map(|_| (*id, *retain)))
            .collect();
        lanes.push(LaneSample {
            lane: observed::Lane::from_parts(
                lane.endpoint.clone(),
                lane.credential.clone().try_into().unwrap(),
            ),
            required: lane.required,
            fifo: lane.owner_order,
            earliest_full_group: release_for_group(&closed, lane.required),
            charged,
            held,
            retry_after,
        });
    }
    if lanes.is_empty() {
        return Ok(None);
    }
    Ok(Some(PaidWait {
        company: company.as_uuid(),
        root: root.as_uuid(),
        job: clock.job,
        run,
        execution,
        scope,
        park: clock.park,
        ordinal: clock.ordinal,
        due,
        database_clock,
        before_read,
        lanes,
    }))
}

pub(super) fn timed() -> bool {
    CLOCK.get().is_some()
}

#[test]
fn r49_paid_lower_bound_uses_the_sufficient_closed_return() {
    let now = chrono::Utc::now();
    let retained: Vec<_> = (1..=10)
        .map(|second| (Uuid::new_v4(), now + chrono::TimeDelta::seconds(second)))
        .collect();
    assert_eq!(release_for_group(&retained, 2), Some(retained[1].1));
    assert_eq!(release_for_group(&retained, 1), Some(retained[0].1));
    assert_eq!(release_for_group(&retained[..8], 2), None);
    assert_eq!(release_for_group(&retained[..9], 2), Some(retained[0].1));
}

#[test]
fn r49_paid_cutoff_requires_disjoint_clock_and_release_witnesses() {
    let now = chrono::Utc::now();
    let at = |seconds| now + chrono::TimeDelta::seconds(seconds);
    let read = (at(1), at(2), at(3));
    let cutoff = (at(9), at(10));
    assert!(proves_late_credit(read, cutoff, Some(at(11))));
    assert!(!proves_late_credit(read, cutoff, Some(at(10))));
    assert!(!proves_late_credit(read, cutoff, Some(at(9))));
    assert!(!proves_late_credit(read, cutoff, None));
    assert!(!proves_late_credit(
        (at(1), at(4), at(3)),
        cutoff,
        Some(at(11))
    ));
    assert!(!proves_late_credit(
        (at(1), at(8), at(10)),
        cutoff,
        Some(at(11))
    ));
}
