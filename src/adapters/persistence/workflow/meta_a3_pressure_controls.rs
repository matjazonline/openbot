//! Native paired controls for the exact published W1 paired pressure selector.
use super::super::super::{
    mcp::review_permits,
    meta_a3_pressure_gate::{self, Barrier},
    meta_financial_start::{McpStart, PendingMcp},
};
use super::*;
use crate::application::workflow::mcp::{ReviewSessionAdmission, ReviewSessionIdentity};
use crate::application::workflow::{
    capacity::WorkflowCapacityPolicy,
    manual::{self, StartRun},
};
use tokio::sync::Semaphore;

struct PendingJobs {
    owners: Vec<PollCandidate>,
}

async fn wait_for_due(p: &PostgresPersistence, candidates: &[PollCandidate]) {
    let ids: Vec<_> = candidates
        .iter()
        .map(|candidate| candidate.scope.job.0)
        .collect();
    tokio::time::timeout(Duration::from_secs(90),async {
        loop {
            let ready: i64=sqlx::query_scalar(
                "SELECT count(*) FROM background_tasks j WHERE j.id=ANY($1) AND j.status='pending'
                 AND j.run_at<=clock_timestamp()
                 AND (j.meta_financial_retry_at IS NULL OR j.meta_financial_retry_at<=clock_timestamp())",
            ).bind(&ids).fetch_one(p.pool()).await.unwrap();
            if ready==i64::try_from(ids.len()).unwrap() { break; }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }).await.expect("posted protected due times become eligible under the real clock");
}

async fn install_receipt_pressure(p: &PostgresPersistence, identity: &ReviewSessionIdentity) {
    sqlx::raw_sql(
        "CREATE TABLE a3_pressure_jobs (
             job uuid PRIMARY KEY, endpoint text NOT NULL, credential bytea NOT NULL
         );
         CREATE FUNCTION a3_throttle_after_native_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
            UPDATE workflow_mcp_review_limits b SET retry_after=clock_timestamp()+interval '3 seconds'
            FROM a3_pressure_jobs test
            JOIN workflow_action_remote_entries a ON a.job_id=test.job
            WHERE (a.company_id,a.id)=(NEW.company_id,NEW.remote_entry_id)
              AND (b.endpoint,b.credential)=(test.endpoint,test.credential);
            RETURN NEW;
         END $$;
         CREATE TRIGGER a3_throttle_after_native_receipt AFTER INSERT ON workflow_action_receipts
         FOR EACH ROW EXECUTE FUNCTION a3_throttle_after_native_receipt();",
    ).execute(p.pool()).await.unwrap();
    assert!(identity.endpoint.as_str().contains("127.0.0.1"));
}

async fn seed_actual_receipts(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    service: &(impl crate::application::workflow::message_admission::WorkflowAdmitter + ?Sized),
    make_run: impl Fn(&str) -> StartRun,
    first: (CompanyId, RunId),
    identity: &ReviewSessionIdentity,
    shutdown: &CancellationToken,
) -> PendingJobs {
    let (company, first) = first;
    p.configure_capacity(WorkflowCapacityPolicy::new(11, 10).unwrap())
        .await
        .unwrap();
    install_receipt_pressure(p, identity).await;
    let mut group = PendingJobs { owners: Vec::new() };
    for number in 0..10 {
        let run = if number == 0 {
            first
        } else {
            let key = format!("r20-pressure-{number}");
            a3_wait_financial_permit(|| manual::start(service, make_run(&key)))
                .await
                .unwrap()
                .run
        };
        let candidate = a3_shop_candidate(p, company, run).await;
        sqlx::query("INSERT INTO a3_pressure_jobs (job,endpoint,credential) VALUES($1,$2,$3)")
            .bind(candidate.scope.job.0)
            .bind(identity.endpoint.as_str())
            .bind(identity.credential.as_slice())
            .execute(p.pool())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(150),async {
            loop {
                wait_for_due(p,&[candidate]).await;
                a3_process_candidate(worker,candidate,shutdown).await;
                let evidence: Option<(String,i32,i16)> = sqlx::query_as(
                    "SELECT a.meta_financial_park_kind,j.retry_count,j.continuation_count
                     FROM background_tasks j JOIN task_attempts a ON (a.task_id,a.id)=(j.id,j.meta_financial_park_attempt)
                     WHERE j.id=$1 AND j.status='pending' AND a.stop_reason='protected_authority_parked'",
                ).bind(candidate.scope.job.0).fetch_optional(p.pool()).await.unwrap();
                if let Some(evidence)=evidence {
                    assert_eq!((evidence.0.as_str(),evidence.1,evidence.2),("action_result",0,1));
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }).await.expect("the real native shop read parks on the post-receipt capacity wait");
        group.owners.push(candidate);
    }
    group
}

async fn spent_and_held(
    p: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_mcp_review_debits
                    WHERE (endpoint,credential)=($1,$2) AND retain_until>clock_timestamp()),
                (SELECT coalesce(sum(authority_size-authority_used),0)::bigint FROM workflow_mcp_review_tickets
                    WHERE (endpoint,credential)=($1,$2) AND turn_expires_at>clock_timestamp()),
                (SELECT count(*) FROM workflow_mcp_review_tickets WHERE (endpoint,credential)=($1,$2))",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice()).fetch_one(p.pool()).await.unwrap()
}

async fn one_pressure_window(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    candidates: &[PollCandidate],
    identity: &ReviewSessionIdentity,
    alias: crate::application::use_cases::mcp::ReviewDiscoveryPin,
    independent: (
        &ReviewSessionIdentity,
        crate::application::use_cases::mcp::ReviewDiscoveryPin,
    ),
    shutdown: &CancellationToken,
) {
    let expected = candidates.len().min(3);
    tokio::time::timeout(Duration::from_secs(100), async {
        while {
            let (spent, held, _) = spent_and_held(p, identity).await;
            spent + held > 0
        } {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("previous real authority slots age out");
    wait_for_due(p, candidates).await;
    let gate = Arc::new(Barrier {
        arrived: Semaphore::new(0),
        release: Semaphore::new(0),
    });
    for candidate in candidates {
        meta_a3_pressure_gate::install(candidate.scope.job.0, &gate);
    }
    let window_full = CancellationToken::new();
    let tasks = futures::future::join_all(candidates.iter().map(|candidate| {
        let window_full = &window_full;
        async move {
            use crate::application::workflow::polling::WorkflowPolling;
            let competing = WorkflowWorker {
                worker: WorkflowWorkerId(Uuid::new_v4()),
                port: p,
                handler: worker.handler,
                notices: None,
                lease: worker.lease,
                poll: worker.poll,
                active_jobs: None,
                monitoring: None,
            };
            while !window_full.is_cancelled() {
                if let Some(due) = p
                    .poll_work(None, 128)
                    .await
                    .unwrap()
                    .candidates
                    .into_iter()
                    .find(|due| due.scope == candidate.scope)
                {
                    a3_process_candidate(&competing, due, shutdown).await;
                }
                // A contender can lose the current FIFO check while there is
                // still room for a later admission in this window. Re-poll the
                // actual due candidates while the admitted jobs hold the gate.
                tokio::select! {
                    () = window_full.cancelled() => break,
                    () = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
            }
        }
    }));
    let observe = async {
        let holds = gate
            .arrived
            .acquire_many(u32::try_from(expected).unwrap())
            .await
            .unwrap();
        holds.forget();
        let (spent, held, tickets) = spent_and_held(p, identity).await;
        assert_eq!(spent, i64::try_from(expected).unwrap());
        assert_eq!(held, i64::try_from(expected * 2).unwrap());
        assert!(spent + held <= 10 && tickets <= 64);
        if candidates.len() > expected {
            assert!(matches!(
                review_permits::reserve_discovery(p, identity, alias)
                    .await
                    .unwrap(),
                ReviewSessionAdmission::Deferred(_)
            ));
        }
        let ReviewSessionAdmission::Granted { id, .. } =
            review_permits::reserve_discovery(p, independent.0, independent.1)
                .await
                .unwrap()
        else {
            panic!("independent data bucket must remain usable while authority charges are held");
        };
        review_permits::close(p, independent.0, id, None)
            .await
            .unwrap();
        window_full.cancel();
        gate.release.add_permits(expected);
    };
    tokio::time::timeout(Duration::from_secs(35), async {
        tokio::join!(tasks, observe);
    })
    .await
    .expect("all whole admitted groups cross the actual claim-to-return barrier");
    for candidate in candidates {
        meta_a3_pressure_gate::remove(candidate.scope.job.0);
    }
}

pub(super) async fn run(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    service: &(impl crate::application::workflow::message_admission::WorkflowAdmitter + ?Sized),
    make_run: impl Fn(&str) -> StartRun,
    first: (CompanyId, RunId),
    shutdown: &CancellationToken,
    sibling_alias: (
        ReviewSessionIdentity,
        crate::application::use_cases::mcp::ReviewDiscoveryPin,
    ),
) {
    let scope = a3_shop_candidate(p, first.0, first.1).await.scope;
    let PendingMcp::Ready(owner) = McpStart::load(p, scope).await.unwrap() else {
        panic!("current native financial Shop owner must be ready");
    };
    let [(identity, _), (independent, data_pin)] = owner.fixture_keys();
    let (other_identity, alias) = sibling_alias;
    assert_eq!(
        (other_identity.endpoint, other_identity.credential),
        (identity.endpoint.clone(), identity.credential)
    );
    let group =
        seed_actual_receipts(p, worker, service, make_run, first, &identity, shutdown).await;
    sqlx::query("DROP TRIGGER a3_throttle_after_native_receipt ON workflow_action_receipts")
        .execute(p.pool())
        .await
        .unwrap();
    let jobs: Vec<_> = group
        .owners
        .iter()
        .map(|candidate| candidate.scope.job.0)
        .collect();
    for expected in [10, 7, 4, 1] {
        let pending: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM background_tasks WHERE id=ANY($1) AND status='pending'",
        )
        .bind(&jobs)
        .fetch_all(p.pool())
        .await
        .unwrap();
        let candidates: Vec<_> = group
            .owners
            .iter()
            .copied()
            .filter(|candidate| pending.contains(&candidate.scope.job.0))
            .collect();
        assert_eq!(candidates.len(), expected);
        one_pressure_window(
            p,
            worker,
            &candidates,
            &identity,
            alias,
            (&independent, data_pin),
            shutdown,
        )
        .await;
    }
    for candidate in &group.owners {
        let exact: (i32,i16,i64,i64,bool) = sqlx::query_as(
            "SELECT j.retry_count,j.continuation_count,
                    (SELECT count(*) FROM workflow_action_remote_entries a WHERE a.job_id=j.id),
                    (SELECT count(*) FROM workflow_action_receipts r JOIN workflow_action_remote_entries a
                        ON (a.company_id,a.id)=(r.company_id,r.remote_entry_id) WHERE a.job_id=j.id),
                    e.completed_at IS NOT NULL AND e.committed_output IS NOT NULL
             FROM background_tasks j JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
             WHERE j.id=$1",
        ).bind(candidate.scope.job.0).fetch_one(p.pool()).await.unwrap();
        assert_eq!(exact, (0, 1, 1, 1, true));
    }
    eprintln!(
        "Ten protected native Shop receipts committed once across four whole-grant capacity windows"
    );
}
