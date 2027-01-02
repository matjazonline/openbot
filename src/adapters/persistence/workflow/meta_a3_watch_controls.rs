//! Published W1 terminal progress across an already admitted competing turn's quota conversion.
use super::super::super::{
    mcp::review_permits::{self, authority as review_authority},
    meta_financial_start::{McpStart, PendingMcp},
};
use super::contenders::scheduler::Position;
use super::*;
use crate::application::{
    use_cases::mcp::ReviewDiscoveryPin,
    workflow::{
        mcp::{ReviewSessionAdmission, ReviewSessionIdentity},
        polling::{DemandTicket, FairPollPage, WorkflowFairPolling, WorkflowPolling},
        worker::{
            Processed,
            fixture_observation::{DispatchOrigin, Observer, Selection, Step},
        },
    },
};
use chrono::{DateTime, TimeDelta, Utc};

async fn await_empty(p: &PostgresPersistence, identity: &ReviewSessionIdentity) {
    tokio::time::timeout(Duration::from_secs(75), async {
        while a3_retained_quota(p, identity).await != 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("older fixture debits clear at their original cutoff");
}

async fn discovery_debits(
    p: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    units: u8,
) -> Vec<Uuid> {
    let mut ids = Vec::with_capacity(usize::from(units));
    for _ in 0..units {
        let ReviewSessionAdmission::Granted { id, .. } =
            review_permits::reserve_discovery(p, identity, pin)
                .await
                .unwrap()
        else {
            panic!("each explicit older discovery charge owns a real quota unit");
        };
        review_permits::close(p, identity, id, None).await.unwrap();
        ids.push(id);
    }
    ids
}

async fn fixture_return_times(
    p: &PostgresPersistence,
    ids: &[Uuid],
    owner: review_authority::Turn,
) -> DateTime<Utc> {
    let mut tx = p.pool().begin().await.unwrap();
    let base: DateTime<Utc> = sqlx::query_scalar("SELECT transaction_timestamp()")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let updated = sqlx::query(
        "UPDATE workflow_mcp_review_debits d
         SET expires_at=p.due-interval '60 seconds',closed_at=p.due-interval '60 seconds',retain_until=p.due
         FROM (SELECT id,$2::timestamptz+(44+position)*interval '1 second' AS due
               FROM unnest($1::uuid[]) WITH ORDINALITY AS rows(id,position)) p
         WHERE d.id=p.id",
    ).bind(ids).bind(base).execute(&mut *tx).await.unwrap();
    assert_eq!(updated.rows_affected(), 8);
    let updated = sqlx::query(
        "UPDATE workflow_mcp_review_tickets SET turn_expires_at=$2
         WHERE turn_id=$1 AND turn_expires_at>$2 AND authority_used=0",
    )
    .bind(owner.id)
    .bind(base + TimeDelta::seconds(8))
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(updated.rows_affected(), 1);
    tx.commit().await.unwrap();
    base
}

pub(super) async fn run(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    target: RunId,
    donor: RunId,
    shutdown: &CancellationToken,
) {
    let target_job = a3_shop_candidate(p, company, target).await;
    let donor_job = a3_shop_candidate(p, company, donor).await;
    let PendingMcp::Ready(owner) = McpStart::load(p, target_job.scope).await.unwrap() else {
        panic!("the published Shop has current audience and data authority");
    };
    let [(identity, pin), _] = owner.fixture_keys();
    await_empty(p, &identity).await;
    let older = discovery_debits(p, &identity, pin, 8).await;
    let financial = sqlx::query_scalar(
        "SELECT meta_financial_scope FROM workflow_runs WHERE (company_id,id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(donor.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let request = review_authority::Turn {
        scope: donor_job.scope,
        financial,
        id: Uuid::new_v4(),
        size: 2,
    };
    let review_authority::Admission::Granted(turn) =
        review_authority::reserve(p, &identity, pin, request)
            .await
            .unwrap()
    else {
        panic!("the unrelated older turn holds the final two audience units");
    };
    // Use real debits and a real hold, aged to the reported competing schedule.
    let base = fixture_return_times(p, &older, turn).await;
    let mut watch = A3FixtureProgress::new(tokio::time::Instant::now() - Duration::from_secs(1));
    a3_process_candidate(worker, target_job, shutdown).await;
    watch.observe(p, company, target).await;
    let initial_bound = watch
        .due_bound
        .expect("the real target publishes the initial due");
    let clock = watch
        .quota
        .as_mut()
        .expect("the target's own joint frontier was captured");
    assert_eq!(clock.first_due, base + TimeDelta::seconds(8));
    let mut tx = p.pool().begin().await.unwrap();
    assert_eq!(clock.proven_due(&mut tx, base).await, None);
    tx.rollback().await.unwrap();
    let mut copied_due = A3FixtureProgress::new(watch.last_progress);
    copied_due.completed = watch.completed;
    copied_due.due_bound = Some(initial_bound);
    assert!(
        copied_due
            .check(
                initial_bound + Duration::from_millis(1),
                watch.completed,
                Some(Duration::from_secs(13))
            )
            .is_err(),
        "a nominal copied +46 due does not move the original +33 progress cutoff"
    );

    for purpose in 0..2_i16 {
        a3_wait_until(base + TimeDelta::seconds(i64::from(purpose) + 1)).await;
        let ReviewSessionAdmission::Granted { id, .. } =
            review_authority::charge(p, &identity, pin, turn, purpose)
                .await
                .unwrap()
                .0
        else {
            panic!("the competing owner converts its existing unit once");
        };
        review_permits::close(p, &identity, id, None).await.unwrap();
    }
    review_authority::finish(p, &identity, turn).await.unwrap();
    a3_wait_until(base + TimeDelta::seconds(8)).await;
    a3_process_candidate(worker, target_job, shutdown).await;
    watch.observe(p, company, target).await;
    let clock = watch.quota.as_mut().unwrap();
    let mut tx = p.pool().begin().await.unwrap();
    assert_eq!(
        clock
            .proven_due(&mut tx, base + TimeDelta::seconds(9))
            .await,
        Some(base + TimeDelta::seconds(46))
    );
    tx.rollback().await.unwrap();
    let corrected_bound = watch.due_bound.unwrap();
    assert!(corrected_bound > initial_bound + Duration::from_secs(36));
    let mut stalled = A3FixtureProgress::new(watch.last_progress);
    stalled.completed = watch.completed;
    stalled.due_bound = Some(corrected_bound);
    assert!(
        stalled
            .check(
                corrected_bound + Duration::from_millis(1),
                watch.completed,
                None
            )
            .is_err(),
        "the converted case still rejects a stalled eligible worker"
    );

    a3_wait_until(base + TimeDelta::seconds(46)).await;
    tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            watch.observe(p, company, target).await;
            a3_assert_candidate_due(p, target_job).await;
            a3_process_candidate(worker, target_job, shutdown).await;
            let (markers, entries, receipts) = a3_action_counts(p, company, target, "shop").await;
            if receipts > 0 {
                let attempts: i64 =
                    sqlx::query_scalar("SELECT count(*) FROM task_attempts WHERE task_id=$1")
                        .bind(target_job.scope.job.0)
                        .fetch_one(p.pool())
                        .await
                        .unwrap();
                assert_eq!((attempts, markers, entries, receipts), (1, 1, 1, 1));
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect(
        "the published Shop reaches its actual original native method within the retained grace",
    );
    watch.observe(p, company, target).await;
    eprintln!(
        "W1 competing two-credit conversions preserved +8, proved +46, admitted once; copied +33 and stalled +71 cutoffs enforced"
    );
}

/// Both lanes refuse before any other-lane purpose or entry is acquired.
pub(super) async fn full_lane(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    run: RunId,
    shutdown: &CancellationToken,
    capacity: &str,
    fair_page: bool,
) {
    let candidate = a3_shop_candidate(p, company, run).await;
    let PendingMcp::Ready(owner) = McpStart::load(p, candidate.scope).await.unwrap() else {
        panic!("the published Shop has current audience and data authority");
    };
    let [audience, data] = owner.fixture_keys();
    assert!(audience.0.endpoint != data.0.endpoint || audience.0.credential != data.0.credential);
    tokio::join!(await_empty(p, &audience.0), await_empty(p, &data.0));
    let (blocked, free) = match capacity {
        "audience" => (audience, data),
        "data" => (data, audience),
        _ => panic!("select an actual blocked lane"),
    };
    discovery_debits(p, &blocked.0, blocked.1, 10).await;
    let attempts = || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM task_attempts WHERE task_id=$1")
            .bind(candidate.scope.job.0)
            .fetch_one(p.pool())
    };
    a3_process_candidate(worker, candidate, shutdown).await;
    assert_eq!(a3_action_counts(p, company, run, "shop").await, (0, 0, 0));
    assert_eq!(attempts().await.unwrap(), 0);
    assert_eq!(a3_retained_quota(p, &blocked.0).await, 10);
    assert_eq!(a3_retained_quota(p, &free.0).await, 0);
    let (due, actual_holds): (DateTime<Utc>, i64) = sqlx::query_as(
        "SELECT j.meta_financial_retry_at,(SELECT count(*) FROM workflow_mcp_review_tickets q
                 WHERE q.authority_job_id=j.id AND q.turn_id IS NOT NULL)
         FROM background_tasks j WHERE j.id=$1 AND j.status='pending'",
    )
    .bind(candidate.scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(actual_holds, 0);
    assert!(
        (due - Utc::now())
            .to_std()
            .is_ok_and(|wait| wait <= Duration::from_secs(75))
    );
    if fair_page {
        expect_fair_dispatch(p, worker, candidate, due).await;
    } else {
        a3_wait_until(due).await;
        a3_assert_candidate_due(p, candidate).await;
        a3_process_candidate(worker, candidate, shutdown).await;
    }
    assert_eq!(attempts().await.unwrap(), 1);
    assert_eq!(a3_action_counts(p, company, run, "shop").await, (1, 1, 1));
    eprintln!(
        "Full {capacity} quota deferred without cross-lane debit, attempt or entry, then admitted one native Shop result"
    );
}

struct ExactDuePage {
    port: PostgresPersistence,
    candidate: PollCandidate,
    before: Position,
    due: DateTime<Utc>,
    seen: std::sync::atomic::AtomicBool,
}

#[async_trait(?Send)]
impl Observer for ExactDuePage {
    fn poll(&self, _: WorkflowWorkerId, _: u64, result: &AppResult<FairPollPage>) {
        let page = result.as_ref().unwrap();
        assert!(page.demand.is_none());
        if !page.candidates.is_empty() {
            assert_eq!(page.candidates, [self.candidate]);
        }
    }

    fn withdrawal(&self, _: Selection, _: DemandTicket, _: &AppResult<()>) {
        panic!("the ordinary fair page has no owned demand");
    }

    fn spent(&self, _: Selection) {
        panic!("the fixture ends after the recorded dispatch");
    }

    async fn dispatch(
        &self,
        selection: Selection,
        step: Step<'_>,
        shutdown: &CancellationToken,
    ) -> Option<AppResult<Processed>> {
        assert_eq!(selection.candidate, self.candidate);
        assert!(matches!(
            selection.origin,
            DispatchOrigin::Page { demand: None }
        ));
        assert!(selection.selected_utc >= self.due);
        let position = Position::read(&self.port, selection).await.unwrap();
        position.require_same_position(&self.before).unwrap();
        let processed = step.await.unwrap();
        assert_eq!(processed.disposition, WorkDisposition::Done);
        assert!(!self.seen.swap(true, std::sync::atomic::Ordering::SeqCst));
        eprintln!("R47 committed exact due fixture step {selection:?}: {processed:?}");
        shutdown.cancel();
        Some(Ok(processed))
    }
}

async fn expect_fair_dispatch(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    candidate: PollCandidate,
    due: DateTime<Utc>,
) {
    use crate::adapters::persistence::workflow::polling::CANDIDATES_BEFORE_FINANCIAL_WAIT_SQL;

    let scope = candidate.scope;
    let before = Position::snapshot(p, scope).await.unwrap();
    let raw: String = sqlx::query_scalar(&format!(
        "SELECT work FROM ({CANDIDATES_BEFORE_FINANCIAL_WAIT_SQL}) AS ready
          WHERE (company_id,run_id,execution_id,job_id)=($1,$2,$3,$4)"
    ))
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        raw,
        if candidate.work == PollWork::Job {
            "job"
        } else {
            "wait"
        }
    );
    let early = p
        .poll_fair(worker.worker, worker.poll.page_size())
        .await
        .unwrap();
    let received = Utc::now();
    assert!(early.demand.is_none());
    assert!(early.candidates.is_empty());
    assert!(received < due);
    eprintln!(
        "R47 actual fair page excluded protected {candidate:?} at {received}, committed due {due}, raw work {raw}, position {before:?}"
    );
    let cutoff =
        tokio::time::Instant::now() + (due - received).to_std().unwrap() + A3_PROGRESS_GRACE;
    a3_wait_until(due).await;
    let proof = Arc::new(ExactDuePage {
        port: p.clone(),
        candidate,
        before,
        due,
        seen: Default::default(),
    });
    let wake = tokio::sync::Notify::new();
    let shutdown = CancellationToken::new();
    a3_receive_by(cutoff, worker.run_observed(&wake, &shutdown, proof.clone()))
        .await
        .expect("the shared fair scheduler dispatches and commits the exact due scope");
    assert!(proof.seen.load(std::sync::atomic::Ordering::SeqCst));
}

pub(super) async fn fair_job_and_child_return(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    root: RunId,
    shutdown: &CancellationToken,
) {
    let job = a3_shop_candidate(p, company, root).await;
    let PendingMcp::Ready(owner) = McpStart::load(p, job.scope).await.unwrap() else {
        panic!("the protected native W1 Shop requires its real current scope");
    };
    let [audience, data] = owner.fixture_keys();
    Box::pin(full_lane(
        p, worker, company, root, shutdown, "audience", true,
    ))
    .await;

    let ReadyChildReturn {
        candidate,
        wait,
        child,
        terminal_wake,
    } = Box::pin(ready_scan_child(p, worker, company, root, shutdown)).await;

    tokio::join!(await_empty(p, &audience.0), await_empty(p, &data.0));
    discovery_debits(p, &audience.0, audience.1, 10).await;
    let (processed, deferred) = fixture_discovery_observation::capture(
        candidate.scope,
        worker.process(candidate, shutdown),
    )
    .await;
    assert_eq!(processed.unwrap(), WorkDisposition::Done);
    let deferred =
        deferred.expect("actual local child-return authority saves a typed capacity retry");
    assert!(deferred.local);
    assert_eq!(deferred.scope, candidate.scope);
    assert_eq!(deferred.identity.endpoint, audience.0.endpoint);
    assert!(deferred.identity.credential == audience.0.credential);
    let mut read = a3_progress_read(p).await.unwrap();
    assert!(deferred.current_on(&mut read, root).await.unwrap());
    read.rollback().await.unwrap();
    assert_eq!(a3_retained_quota(p, &audience.0).await, 10);
    assert_eq!(a3_retained_quota(p, &data.0).await, 0);
    let wait_state = || {
        sqlx::query_as::<_, (String, Option<DateTime<Utc>>, Uuid, i64)>(
            "SELECT w.state,w.settled_at,child.id,child.terminal_wakeup_sequence
               FROM workflow_waits w
               JOIN workflow_runs child ON (child.company_id,child.id)=(w.company_id,w.child_run_id)
              WHERE (w.company_id,w.run_id,w.execution_id,w.id)=($1,$2,$3,$4)",
        )
        .bind(company.as_uuid())
        .bind(root.as_uuid())
        .bind(candidate.scope.execution.as_uuid())
        .bind(wait)
        .fetch_one(p.pool())
    };
    assert_eq!(
        wait_state().await.unwrap(),
        ("waiting".into(), None, child, terminal_wake)
    );
    assert!(
        (deferred.due - Utc::now())
            .to_std()
            .is_ok_and(|wait| wait <= A3_MAX_QUOTA_WAIT)
    );
    expect_fair_dispatch(p, worker, candidate, deferred.due).await;
    let (state, settled, terminal_child, final_wake) = wait_state().await.unwrap();
    assert_eq!(state, "completed");
    assert!(settled.is_some_and(|at| at >= deferred.due));
    assert_eq!((terminal_child, final_wake), (child, terminal_wake));
    eprintln!(
        "R47 original W1 repeat wait {wait} committed child {child} terminal wake {terminal_wake} at {settled:?} after capacity due {}",
        deferred.due
    );
}

struct ReadyChildReturn {
    candidate: PollCandidate,
    wait: Uuid,
    child: Uuid,
    terminal_wake: i64,
}

async fn ready_scan_child(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    root: RunId,
    shutdown: &CancellationToken,
) -> ReadyChildReturn {
    let parent = Box::pin(drive_a3_tree_to(
        p,
        worker,
        company,
        root,
        shutdown,
        Some(("scan", None)),
    ))
    .await
    .expect("the published Shop scan reached its repeat");
    assert_eq!(parent.work, PollWork::Job);
    assert_eq!(parent.scope.run, root);
    assert!(matches!(
        worker.process(parent, shutdown).await.unwrap(),
        WorkDisposition::Done
    ));
    let (wait, child): (Uuid, Uuid) = sqlx::query_as(
        "SELECT id,child_run_id FROM workflow_waits
          WHERE (company_id,run_id,execution_id)=($1,$2,$3)
            AND reason='child_run' AND state='waiting' AND child_ordinal=1",
    )
    .bind(company.as_uuid())
    .bind(root.as_uuid())
    .bind(parent.scope.execution.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let terminal_wake = Box::pin(drive_scan_child(p, worker, parent.scope, child, shutdown)).await;

    ReadyChildReturn {
        candidate: PollCandidate {
            work: PollWork::Wait,
            ..parent
        },
        wait,
        child,
        terminal_wake,
    }
}

async fn drive_scan_child(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    parent: ActivationRequest,
    child: Uuid,
    shutdown: &CancellationToken,
) -> i64 {
    let (timeout, mut progress) = a3_fixture_watch(p, parent.company, parent.run).await;
    a3_receive_by(tokio::time::Instant::now() + timeout, async {
        loop {
            let (state, wake): (String, Option<i64>) = sqlx::query_as(
                "SELECT state,terminal_wakeup_sequence FROM workflow_runs
                  WHERE (company_id,id,parent_execution_id,lineage_root_run_id)=($1,$2,$3,$4)
                    AND meta_financial_scope IS NOT NULL",
            )
            .bind(parent.company.as_uuid())
            .bind(child)
            .bind(parent.execution.as_uuid())
            .bind(parent.run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
            if let Some(wake) = wake {
                assert_eq!(state, "succeeded");
                return wake;
            }
            assert!(matches!(state.as_str(), "queued" | "running" | "waiting"));
            let page = p.poll_work(None, 128).await.unwrap();
            if let Some(candidate) = page.candidates.into_iter().find(|candidate| {
                (candidate.scope.company, candidate.scope.run.as_uuid()) == (parent.company, child)
            }) {
                a3_assert_candidate_due(p, candidate).await;
                let work = fixture_discovery_observation::capture(
                    candidate.scope,
                    a3_process_candidate(worker, candidate, shutdown),
                );
                Box::pin(progress.drive(
                    p,
                    parent.company,
                    parent.run,
                    work,
                    candidate.scope.job.0,
                ))
                .await;
            } else {
                progress.observe(p, parent.company, parent.run).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    })
    .await
    .expect("the same published Shop scan child completed within its watchdog")
}

pub(super) async fn confirmed_rollback(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    run: RunId,
    shutdown: &CancellationToken,
) {
    use crate::application::workflow::polling::WorkflowPolling;
    use crate::application::workflow::worker::WorkDisposition;

    let candidate = a3_shop_candidate(p, company, run).await;
    let PendingMcp::Ready(owner) = McpStart::load(p, candidate.scope).await.unwrap() else {
        panic!("the published Shop has live authority before the forced write contention");
    };
    let [(audience, _), (data, _)] = owner.fixture_keys();
    tokio::join!(await_empty(p, &audience), await_empty(p, &data));
    sqlx::raw_sql(
        "CREATE SEQUENCE a3_pending_dispatch_reached;
         CREATE FUNCTION a3_hold_pending_dispatch() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
            PERFORM nextval('a3_pending_dispatch_reached');
            PERFORM pg_advisory_xact_lock(735208);
            RETURN NEW;
         END $$;
         CREATE TRIGGER a3_hold_pending_dispatch BEFORE INSERT ON workflow_action_dispatches
         FOR EACH ROW EXECUTE FUNCTION a3_hold_pending_dispatch();",
    )
    .execute(p.pool())
    .await
    .unwrap();
    let mut lock = p.pool().begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(735208)")
        .execute(&mut *lock)
        .await
        .unwrap();
    a3_assert_candidate_due(p, candidate).await;
    let result = worker.process(candidate, shutdown).await;
    let entered: bool = sqlx::query_scalar("SELECT is_called FROM a3_pending_dispatch_reached")
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert!(
        entered,
        "the real dispatch insert reached the held lock: {result:?}"
    );
    assert_eq!(result.unwrap(), WorkDisposition::Deferred);
    assert_eq!(a3_action_counts(p, company, run, "shop").await, (0, 0, 0));
    assert_eq!(
        (
            a3_retained_quota(p, &audience).await,
            a3_retained_quota(p, &data).await
        ),
        (2, 1)
    );
    let (due, ordinal, attempts, held): (DateTime<Utc>,i32,i64,i64) = sqlx::query_as(
        "SELECT j.meta_financial_retry_at,j.attempt_ordinal,
                (SELECT count(*) FROM task_attempts a WHERE a.task_id=j.id),
                (SELECT count(*) FROM workflow_mcp_review_tickets q WHERE q.authority_job_id=j.id AND q.turn_id IS NOT NULL)
         FROM background_tasks j WHERE j.id=$1 AND j.status='pending' AND j.execution_generation IS NULL",
    ).bind(candidate.scope.job.0).fetch_one(p.pool()).await.unwrap();
    assert_eq!((ordinal, attempts, held), (1, 0, 0));
    assert!(
        p.poll_work(None, 128)
            .await
            .unwrap()
            .candidates
            .iter()
            .all(|other| other.scope != candidate.scope)
    );
    lock.rollback().await.unwrap();
    sqlx::query("DROP TRIGGER a3_hold_pending_dispatch ON workflow_action_dispatches")
        .execute(p.pool())
        .await
        .unwrap();
    a3_wait_until(due).await;
    a3_assert_candidate_due(p, candidate).await;
    a3_process_candidate(worker, candidate, shutdown).await;
    assert_eq!(a3_action_counts(p, company, run, "shop").await, (1, 1, 1));
    eprintln!(
        "Confirmed PostgreSQL rollback preserved the pending ordinal and released its data session, then one native Shop call committed"
    );
}

/// Compare the read-only projection with actual single-lane and joint grants.
/// The owned fixture ages existing reservations and debits without changing
/// the clock, worker or its grant predicates.
pub(super) async fn projected_cleanup(
    p: &PostgresPersistence,
    company: CompanyId,
    viewer: WorkflowActor,
    target: RunId,
    donor: RunId,
) {
    use review_authority::{Admission, LocalPosition, Turn};
    use review_permits::{
        FixtureAdmission, FixtureLane, FixtureLanePin, FixtureOwner, fixture_admission_on,
        fixture_worker_queue_on, joint,
    };

    let target_job = a3_shop_candidate(p, company, target).await;
    let donor_job = a3_shop_candidate(p, company, donor).await;
    let PendingMcp::Ready(owner) = McpStart::load(p, target_job.scope).await.unwrap() else {
        panic!("the published Shop has live authority");
    };
    let [(lane, pin), (data, data_pin)] = owner.fixture_keys();
    tokio::join!(await_empty(p, &lane), await_empty(p, &data));
    let mk_turn = async |scope: ActivationRequest, size| {
        let financial = sqlx::query_scalar(
            "SELECT meta_financial_scope FROM workflow_runs WHERE (company_id,id)=($1,$2)",
        )
        .bind(company.as_uuid())
        .bind(scope.run.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        Turn {
            scope,
            financial,
            id: Uuid::new_v4(),
            size,
        }
    };
    let donor_turn = mk_turn(donor_job.scope, 1).await;
    let target_turn = mk_turn(target_job.scope, 1).await;
    let local = LocalPosition {
        ordinal: 1,
        park: None,
        child_wait: None,
    };
    let observed = FixtureOwner {
        job: target_job.scope.job.0,
        ordinal: 1,
        park: None,
    };
    let reserve = |turn| review_authority::reserve_local(p, &lane, pin, turn, local);
    let units = discovery_debits(p, &lane, pin, 9).await;
    assert!(matches!(
        reserve(donor_turn).await.unwrap(),
        Some(Admission::Granted(_))
    ));
    assert!(matches!(
        reserve(target_turn).await.unwrap(),
        Some(Admission::Deferred(_))
    ));
    let (older_order,): (i64,) =
        sqlx::query_as("SELECT ticket FROM workflow_mcp_review_tickets WHERE turn_id=$1")
            .bind(donor_turn.id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    let subject_order = sqlx::query_scalar(
        "SELECT ticket FROM workflow_mcp_review_tickets WHERE (authority_job_id,authority_size)=($1,1)",
    ).bind(observed.job).fetch_one(p.pool()).await.unwrap();
    let observed_pin = |turn: Turn, pin: ReviewDiscoveryPin| FixtureLanePin {
        company: turn.scope.company.as_uuid(),
        run: turn.scope.run.as_uuid(),
        execution: turn.scope.execution.as_uuid(),
        scope: turn.financial,
        connection: pin.connection,
        revision: pin.revision,
        credential_revision: pin.credential_revision,
    };
    let subject = FixtureLane {
        identity: lane.clone(),
        order: subject_order,
        demand: 1,
        pin: observed_pin(target_turn, pin),
    };
    age_observed_quota(p, &units, donor_turn.id).await;
    let mut read = a3_progress_read(p).await.unwrap();
    let now = sqlx::query_scalar("SELECT transaction_timestamp()")
        .fetch_one(&mut *read)
        .await
        .unwrap();
    assert_eq!(
        fixture_worker_queue_on(&mut read, &lane, now)
            .await
            .unwrap()
            .head,
        Some(subject_order)
    );
    assert_eq!(
        fixture_admission_on(&mut read, std::slice::from_ref(&subject), &observed, now)
            .await
            .unwrap(),
        FixtureAdmission::Waiting
    );
    read.rollback().await.unwrap();
    assert!(matches!(
        reserve(target_turn).await.unwrap(),
        Some(Admission::Deferred(_))
    ));
    let older: (i64, Option<Uuid>, i16) = sqlx::query_as(
        "SELECT ticket,turn_id,authority_used FROM workflow_mcp_review_tickets WHERE authority_job_id=$1",
    ).bind(donor_turn.scope.job.0).fetch_one(p.pool()).await.unwrap();
    assert_eq!(older, (older_order, None, 0));
    let replacement = Turn {
        id: Uuid::new_v4(),
        ..donor_turn
    };
    assert!(matches!(
        reserve(replacement).await.unwrap(),
        Some(Admission::Granted(_))
    ));
    review_authority::finish(p, &lane, replacement)
        .await
        .unwrap();
    assert!(matches!(
        reserve(target_turn).await.unwrap(),
        Some(Admission::Granted(_))
    ));
    review_authority::finish(p, &lane, target_turn)
        .await
        .unwrap();
    assert_eq!(
        a3_action_counts(p, company, target, "shop").await,
        (0, 0, 0)
    );

    // Preserve the reverse counterexample and affect each actual joint leg
    // in isolation. The other lane stays unthrottled and empty.
    let data_first = (data.endpoint.as_str(), data.credential.as_slice())
        < (lane.endpoint.as_str(), lane.credential.as_slice());
    for (old, expect_first) in [(&data, data_first), (&lane, !data_first)] {
        sqlx::query("INSERT INTO workflow_mcp_review_limits(endpoint,credential) VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(old.endpoint.as_str()).bind(old.credential.as_slice()).execute(p.pool()).await.unwrap();
        let ordinary = sqlx::query_scalar::<_, i64>(
            "INSERT INTO workflow_mcp_review_tickets(endpoint,credential,company_id,run_id,execution_id,deadline)
             VALUES($1,$2,$3,$4,$5,clock_timestamp()+interval '30 seconds') RETURNING ticket",
        ).bind(old.endpoint.as_str()).bind(old.credential.as_slice()).bind(company.as_uuid())
            .bind(donor_job.scope.run.as_uuid()).bind(donor_job.scope.execution.as_uuid())
            .fetch_one(p.pool()).await.unwrap();
        let pair = mk_turn(target_job.scope, 2).await;
        let audience = joint::Leg {
            identity: &lane,
            pin,
            turn: pair,
        };
        let marketing = joint::Leg {
            identity: &data,
            pin: data_pin,
            turn: Turn { size: 1, ..pair },
        };
        let position = joint::PendingPosition {
            ordinal: 1,
            park: None,
        };
        let reserve_pair = || joint::reserve(p, audience, marketing, position, None);
        assert!(matches!(
            reserve_pair().await.unwrap(),
            joint::Admission::Deferred(_)
        ));
        let order = sqlx::query_scalar::<_, i64>(
            "SELECT DISTINCT joint_order FROM workflow_mcp_review_tickets WHERE authority_job_id=$1",
        ).bind(observed.job).fetch_one(p.pool()).await.unwrap();
        let mut pair_lanes = [
            FixtureLane {
                identity: lane.clone(),
                order,
                demand: 2,
                pin: observed_pin(pair, pin),
            },
            FixtureLane {
                identity: data.clone(),
                order,
                demand: 1,
                pin: observed_pin(pair, data_pin),
            },
        ];
        pair_lanes.sort_by(|left, right| {
            (
                left.identity.endpoint.as_str(),
                left.identity.credential.as_slice(),
            )
                .cmp(&(
                    right.identity.endpoint.as_str(),
                    right.identity.credential.as_slice(),
                ))
        });
        assert_eq!(
            pair_lanes[usize::from(!expect_first)]
                .identity
                .endpoint
                .as_str(),
            old.endpoint.as_str()
        );
        sqlx::query("UPDATE workflow_mcp_review_tickets SET deadline=clock_timestamp()-interval '1 second' WHERE ticket=$1")
            .bind(ordinary).execute(p.pool()).await.unwrap();
        let mut read = a3_progress_read(p).await.unwrap();
        let now = sqlx::query_scalar("SELECT transaction_timestamp()")
            .fetch_one(&mut *read)
            .await
            .unwrap();
        assert_eq!(
            fixture_worker_queue_on(&mut read, old, now)
                .await
                .unwrap()
                .head,
            Some(ordinary)
        );
        assert_eq!(
            fixture_admission_on(&mut read, &pair_lanes, &observed, now)
                .await
                .unwrap(),
            FixtureAdmission::Eligible
        );
        read.rollback().await.unwrap();
        assert!(matches!(
            reserve_pair().await.unwrap(),
            joint::Admission::Granted
        ));
        joint::end_turn(p, audience, marketing, true).await.unwrap();
        let retained: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_review_tickets WHERE ticket=$1)",
        )
        .bind(ordinary)
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert!(
            !retained,
            "actual reserve removed the older expired ordinary row"
        );
    }
    assert_eq!(
        a3_action_counts(p, company, target, "shop").await,
        (0, 0, 0)
    );
    eprintln!(
        "R34 read-only normalized queue matched real reserve for a requeued Local grant and expired ordinary head on each ordered Joint leg."
    );
    let pair = mk_turn(donor_job.scope, 2).await;
    Box::pin(current_joint_shadow(
        p,
        pair,
        target_turn,
        local,
        (&lane, pin),
        (&data, data_pin),
    ))
    .await;
    Box::pin(interactive_predecessor(
        p,
        company,
        viewer,
        target_turn,
        &lane,
        pin,
    ))
    .await;
    Box::pin(restart_floor_queue_control(
        p,
        viewer,
        pair,
        target_turn,
        (&lane, pin),
        (&data, data_pin),
    ))
    .await;
}

async fn restart_floor_queue_control(
    p: &PostgresPersistence,
    viewer: WorkflowActor,
    pair: review_authority::Turn,
    younger: review_authority::Turn,
    (audience, authority_pin): (&ReviewSessionIdentity, ReviewDiscoveryPin),
    (data, data_pin): (&ReviewSessionIdentity, ReviewDiscoveryPin),
) {
    use super::super::publication_restart::{self, Grant, Restart};
    use crate::application::workflow::lease::{LeasePolicy, WorkflowWorkerId};
    use review_permits::{fixture_worker_queue_on, joint, request};

    // This is the small SQL/queue fixture. The paired W3 case exercises the
    // qualified managed publication caller at the actual first COMMIT boundary.
    let PendingMcp::Ready(owner) = McpStart::load(p, pair.scope).await.unwrap() else {
        panic!("the older fixture source has current authority");
    };
    let worker = WorkflowWorkerId(Uuid::new_v4());
    let policy = LeasePolicy::new(Duration::from_secs(6)).unwrap();
    let first = joint::Leg {
        identity: audience,
        pin: authority_pin,
        turn: pair,
    };
    let second = joint::Leg {
        identity: data,
        pin: data_pin,
        turn: review_authority::Turn { size: 1, ..pair },
    };
    let position = joint::PendingPosition {
        ordinal: 1,
        park: None,
    };
    let grant = |turn: review_authority::Turn| {
        joint::reserve(
            p,
            joint::Leg { turn, ..first },
            joint::Leg {
                turn: review_authority::Turn { size: 1, ..turn },
                ..second
            },
            position,
            Some(Grant {
                action: &owner.action,
                worker,
                policy,
            }),
        )
    };
    assert!(matches!(
        grant(pair).await.unwrap(),
        joint::Admission::Granted
    ));
    let mut ids = Vec::new();
    for (leg, purpose) in [(first, 0), (first, 1), (second, 0)] {
        let (ReviewSessionAdmission::Granted { id, .. }, _) =
            review_authority::charge(p, leg.identity, leg.pin, leg.turn, purpose)
                .await
                .unwrap()
        else {
            panic!("previous live turn pays exactly one purpose at a time");
        };
        ids.push(id);
    }
    let mut tx = p.pool().begin().await.unwrap();
    assert!(
        publication_restart::arm_on(&mut tx, pair.scope, pair.id, worker)
            .await
            .unwrap()
    );
    let order: i64 = sqlx::query_scalar(
        "UPDATE workflow_mcp_publication_recovery SET turn_expires_at=clock_timestamp()-interval '1 second'
           WHERE turn_id=$1 RETURNING joint_order",
    ).bind(pair.id).fetch_one(&mut *tx).await.unwrap();
    assert_eq!(
        sqlx::query(
            "UPDATE workflow_mcp_review_tickets
            SET turn_expires_at=clock_timestamp()-interval '1 second' WHERE turn_id=$1"
        )
        .bind(pair.id)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected(),
        2
    );
    joint::lock_start_pair(&mut tx, first, second)
        .await
        .unwrap();
    let unchanged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_mcp_review_tickets
        WHERE joint_order=$1 AND turn_id IS NULL AND NOT joint_priority",
    )
    .bind(order)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(unchanged, 2);
    tx.commit().await.unwrap();

    assert_eq!(
        publication_restart::preflight(p, pair.scope, policy)
            .await
            .unwrap(),
        Restart::Held
    );
    assert!(
        !p.poll_work(None, 128)
            .await
            .unwrap()
            .candidates
            .iter()
            .any(|work| work.scope == pair.scope)
    );
    let mut read = a3_progress_read(p).await.unwrap();
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT transaction_timestamp()")
        .fetch_one(&mut *read)
        .await
        .unwrap();
    for (identity, used) in [(audience, 2), (data, 1)] {
        let queue = fixture_worker_queue_on(&mut read, identity, now)
            .await
            .unwrap();
        assert_ne!(queue.head, Some(order));
        assert_ne!(queue.priority.map(|row| row.0), Some(order));
        assert_eq!(queue.returns.len(), used);
    }
    read.rollback().await.unwrap();
    let local = review_authority::LocalPosition {
        ordinal: 1,
        park: None,
        child_wait: None,
    };
    let Some(review_authority::Admission::Granted(local_turn)) =
        review_authority::reserve_local(p, audience, authority_pin, younger, local)
            .await
            .unwrap()
    else {
        panic!("the younger active local work can use capacity beside the dormant pair");
    };
    review_authority::finish(p, audience, local_turn)
        .await
        .unwrap();
    let use_audience = request::Position {
        identity: audience.clone(),
        scope: pair.financial,
        pin: authority_pin,
    };
    let use_data = request::Position {
        identity: data.clone(),
        scope: pair.financial,
        pin: data_pin,
    };
    let plan = request::Plan::new(
        pair.scope.company,
        viewer.user_id(),
        [201; 32],
        vec![use_audience, use_data],
    )
    .unwrap();
    let request::Admission::Granted(alias) = request::reserve(p, &plan, None).await.unwrap() else {
        panic!("the public alias can use both lanes beside the dormant pair");
    };
    alias.finish(p).await.unwrap();

    retire_fixture_debits(p, &ids).await;
    let later_due: DateTime<Utc> =
        sqlx::query_scalar("SELECT clock_timestamp()+interval '60 seconds'")
            .fetch_one(p.pool())
            .await
            .unwrap();
    super::super::meta_financial::defer_activation(
        p,
        pair.scope,
        pair.financial,
        (position.ordinal, position.park),
        later_due,
    )
    .await
    .unwrap();
    let stored_due: DateTime<Utc> =
        sqlx::query_scalar("SELECT meta_financial_retry_at FROM background_tasks WHERE id=$1")
            .bind(pair.scope.job.0)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(
        stored_due, later_due,
        "the ordinary exact deferral committed"
    );
    assert_eq!(
        publication_restart::preflight(p, pair.scope, policy)
            .await
            .unwrap(),
        Restart::Held,
        "a stale-selected restart cannot replace a later committed due"
    );
    assert!(matches!(
        grant(review_authority::Turn {
            id: Uuid::new_v4(),
            ..pair
        })
        .await
        .unwrap(),
        joint::Admission::PublicationHeld
    ));
    let inspection: Option<Uuid> = sqlx::query_scalar(
        "SELECT inspection_id FROM workflow_mcp_publication_recovery WHERE turn_id=$1",
    )
    .bind(pair.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        inspection, None,
        "no restart probe before the committed due"
    );
    let matured = sqlx::query(
        "UPDATE background_tasks SET meta_financial_retry_at=clock_timestamp()-interval '1 second'
         WHERE id=$1 AND meta_financial_retry_at=$2",
    )
    .bind(pair.scope.job.0)
    .bind(later_due)
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(matured.rows_affected(), 1);
    Box::pin(competing_restart_inspection(p, pair.scope, policy)).await;
    let renewed = review_authority::Turn {
        id: Uuid::new_v4(),
        ..pair
    };
    assert!(matches!(
        grant(renewed).await.unwrap(),
        joint::Admission::Granted
    ));
    let new_order: i64 = sqlx::query_scalar(
        "SELECT joint_order FROM workflow_mcp_publication_recovery WHERE turn_id=$1",
    )
    .bind(renewed.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(new_order, order);
    joint::end_turn(
        p,
        joint::Leg {
            turn: renewed,
            ..first
        },
        joint::Leg {
            turn: review_authority::Turn { size: 1, ..renewed },
            ..second
        },
        true,
    )
    .await
    .unwrap();
    sqlx::query("DELETE FROM workflow_mcp_publication_recovery WHERE turn_id=$1")
        .bind(renewed.id)
        .execute(p.pool())
        .await
        .unwrap();
    eprintln!(
        "R45 exact expired protected pair kept paid 2+1, gave both lanes to ready work, then regained its original order after a serialized restart inspection"
    );
}

async fn competing_restart_inspection(
    p: &PostgresPersistence,
    scope: ActivationRequest,
    policy: crate::application::workflow::lease::LeasePolicy,
) {
    use super::super::publication_restart::{self, Restart};

    let mut scope_lock = p.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(scope.company.as_uuid())
        .execute(&mut *scope_lock)
        .await
        .unwrap();
    let mut record_lock = p.pool().begin().await.unwrap();
    sqlx::query(
        "SELECT job_id FROM workflow_mcp_publication_recovery
         WHERE (company_id,job_id)=($1,$2) FOR UPDATE",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.job.0)
    .execute(&mut *record_lock)
    .await
    .unwrap();
    let one = publication_restart::preflight(p, scope, policy);
    let two = publication_restart::preflight(p, scope, policy);
    tokio::pin!(one, two);
    let opened = async {
        tokio::time::timeout(policy.acquire_bound(), async {
            loop {
                let blocked: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM pg_stat_activity WHERE datname=current_database()
                      AND wait_event_type='Lock' AND query LIKE 'UPDATE workflow_mcp_publication_recovery s SET inspection_id=%'",
                ).fetch_one(p.pool()).await.unwrap();
                if blocked == 2 { break; }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("both expired-worker claims reached the actual locked recovery record");
        record_lock.commit().await.unwrap();
    };
    tokio::pin!(opened);
    tokio::select! {
        () = &mut opened => {},
        result = &mut one => panic!("first inspection eluded the scoped record lock: {result:?}"),
        result = &mut two => panic!("second inspection eluded the scoped record lock: {result:?}"),
    }
    let remaining = tokio::select! {
        result = &mut one => {assert_eq!(result.unwrap(),Restart::Held); two},
        result = &mut two => {assert_eq!(result.unwrap(),Restart::Held); one},
    };
    scope_lock.commit().await.unwrap();
    assert_eq!(remaining.await.unwrap(), Restart::Prepare);
}

async fn current_joint_shadow(
    p: &PostgresPersistence,
    pair: review_authority::Turn,
    target: review_authority::Turn,
    local: review_authority::LocalPosition,
    (lane, pin): (&ReviewSessionIdentity, ReviewDiscoveryPin),
    (data, data_pin): (&ReviewSessionIdentity, ReviewDiscoveryPin),
) {
    use review_authority::{Admission, Turn};
    use review_permits::{FixtureAdmission, joint};

    let units = discovery_debits(p, lane, pin, 9).await;
    let reserve = || review_authority::reserve_local(p, lane, pin, target, local);
    let audience = joint::Leg {
        identity: lane,
        pin,
        turn: pair,
    };
    let marketing = joint::Leg {
        identity: data,
        pin: data_pin,
        turn: Turn { size: 1, ..pair },
    };
    let reserve_older = || {
        joint::reserve(
            p,
            audience,
            marketing,
            joint::PendingPosition {
                ordinal: 1,
                park: None,
            },
            None,
        )
    };
    assert!(matches!(
        reserve_older().await.unwrap(),
        joint::Admission::Deferred(_)
    ));
    let Some(Admission::Deferred(first_due)) = reserve().await.unwrap() else {
        panic!("the real older Joint shadow must defer the younger Local");
    };
    let mut read = a3_progress_read(p).await.unwrap();
    let stamp: DateTime<Utc> = sqlx::query_scalar("SELECT transaction_timestamp()")
        .fetch_one(&mut *read)
        .await
        .unwrap();
    let now = tokio::time::Instant::now();
    let clock = A3QuotaClock::capture(
        &mut read,
        (target.scope.job.0, None, 1),
        first_due,
        now,
        A3QuotaQueue::Local,
        None,
    )
    .await;
    assert_eq!(clock.lanes[0].predecessors.len(), 1);
    assert_eq!(clock.lanes[0].predecessors[0].job, pair.scope.job.0);
    let remaining = first_due.signed_duration_since(stamp).to_std().unwrap();
    let alarm = now + remaining + A3_PROGRESS_GRACE;
    let later_poll = first_due + chrono::TimeDelta::milliseconds(428);
    let trace = clock.admission_trace_on(&mut read, stamp).await;
    assert_eq!(trace.admission, FixtureAdmission::Waiting);
    assert!(
        clock
            .current_blocker_on(&mut read, &trace, stamp, now, Some(alarm), later_poll)
            .await
    );
    assert_eq!(clock.first_due, first_due);
    let mut wrong = clock.clone();
    wrong.lanes[0].predecessors[0].credential_revision += 1;
    assert!(
        !wrong
            .current_blocker_on(&mut read, &trace, stamp, now, Some(alarm), later_poll)
            .await
    );
    wrong.lanes[0].predecessors.clear();
    assert!(
        !wrong
            .current_blocker_on(&mut read, &trace, stamp, now, Some(alarm), later_poll)
            .await
    );
    wrong = clock.clone();
    wrong.eligible = true;
    assert!(
        !wrong
            .current_blocker_on(&mut read, &trace, stamp, now, Some(alarm), later_poll)
            .await
    );
    assert!(
        !clock
            .current_blocker_on(&mut read, &trace, stamp, now, None, later_poll)
            .await
    );
    assert!(
        !clock
            .current_blocker_on(&mut read, &trace, stamp, alarm, Some(alarm), later_poll)
            .await
    );
    read.rollback().await.unwrap();

    retire_fixture_debits(p, &units).await;
    assert!(matches!(
        reserve_older().await.unwrap(),
        joint::Admission::Granted
    ));
    joint::end_turn(p, audience, marketing, true).await.unwrap();
    let mut read = a3_progress_read(p).await.unwrap();
    let stamp = sqlx::query_scalar("SELECT transaction_timestamp()")
        .fetch_one(&mut *read)
        .await
        .unwrap();
    let trace = clock.admission_trace_on(&mut read, stamp).await;
    assert_eq!(trace.admission, FixtureAdmission::Eligible);
    assert!(
        !clock
            .current_blocker_on(&mut read, &trace, stamp, now, Some(alarm), later_poll)
            .await
    );
    read.rollback().await.unwrap();
    let Some(Admission::Granted(turn)) = reserve().await.unwrap() else {
        panic!("the real Local is now eligible after the prior owner left");
    };
    review_authority::finish(p, lane, turn).await.unwrap();
    eprintln!(
        "R35 verified the captured real Joint shadow at a later nominal poll with no new alarm; changed, absent, already eligible and overdue controls refused."
    );
}

async fn age_observed_quota(p: &PostgresPersistence, units: &[Uuid], turn: Uuid) {
    let mut tx = p.pool().begin().await.unwrap();
    sqlx::query(
        "UPDATE workflow_mcp_review_debits d
         SET expires_at=transaction_timestamp()-interval '62 seconds', closed_at=transaction_timestamp()-interval '62 seconds',
             retain_until=transaction_timestamp()-interval '2 seconds'
         WHERE d.id=ANY($1)",
    ).bind(units).execute(&mut *tx).await.unwrap();
    let count = sqlx::query(
        "UPDATE workflow_mcp_review_tickets SET turn_expires_at=clock_timestamp()-interval '1 second'
         WHERE turn_id=$1",
    ).bind(turn).execute(&mut *tx).await.unwrap();
    assert_eq!(count.rows_affected(), 1);
    tx.commit().await.unwrap();
}

#[derive(Clone, Copy)]
pub(super) enum FinancialDataRole {
    Shop,
    Marketing,
}

impl FinancialDataRole {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Shop => "shop",
            Self::Marketing => "marketing",
        }
    }
}

/// The fixture gives each real native endpoint the same local origin.
/// Its fixed routing retains independent native bearers for the two data roles.
pub(super) struct FinancialPeerRelay {
    root: String,
    shop: RelayDataRoute,
    marketing: RelayDataRoute,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for FinancialPeerRelay {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[derive(Clone)]
struct RelayDataRoute {
    url: reqwest::Url,
    expected: axum::http::HeaderValue,
    upstream: axum::http::HeaderValue,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl RelayDataRoute {
    fn new((url, native_token): (&str, &str), presented: &str) -> Self {
        Self {
            url: fixture_loopback(url),
            expected: fixture_bearer(presented),
            upstream: fixture_bearer(native_token),
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }
}

#[derive(Clone)]
struct FinancialRelayRoutes {
    client: reqwest::Client,
    audience: reqwest::Url,
    accept: reqwest::Url,
    authority_bearer: axum::http::HeaderValue,
    shop: RelayDataRoute,
    marketing: RelayDataRoute,
    wrong_role: Option<FinancialDataRole>,
}

impl FinancialPeerRelay {
    pub(super) async fn start(
        (authority_url, audience_token): (&str, &str),
        shop_peer: (&str, &str),
        marketing_peer: (&str, &str),
        wrong_role: Option<FinancialDataRole>,
    ) -> Self {
        use axum::{Router, routing::any};
        let audience = fixture_loopback(authority_url);
        let shop = RelayDataRoute::new(shop_peer, audience_token);
        let marketing = RelayDataRoute::new(
            marketing_peer,
            if matches!(wrong_role, Some(FinancialDataRole::Marketing)) {
                audience_token
            } else {
                marketing_peer.1
            },
        );
        assert_eq!(audience.origin(), shop.url.origin());
        assert_eq!(audience.origin(), marketing.url.origin());
        let mut accept = audience.clone();
        accept.set_path(&format!(
            "{}/enrollments/accept",
            audience.path().strip_suffix("/audience").unwrap()
        ));
        let paths = [
            audience.path(),
            accept.path(),
            shop.url.path(),
            marketing.url.path(),
        ];
        let mut router = Router::new();
        for path in paths {
            router = router.route(path, any(financial_relay_route));
        }
        let router = router.with_state(FinancialRelayRoutes {
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            audience,
            accept,
            authority_bearer: fixture_bearer(audience_token),
            shop: shop.clone(),
            marketing: marketing.clone(),
            wrong_role,
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            root,
            shop,
            marketing,
            handle,
        }
    }

    pub(super) fn endpoint(&self, native: &str) -> String {
        format!("{}{}", self.root, fixture_loopback(native).path())
    }

    pub(super) fn calls(&self, role: FinancialDataRole) -> usize {
        let route = match role {
            FinancialDataRole::Shop => &self.shop,
            FinancialDataRole::Marketing => &self.marketing,
        };
        route.calls.load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn fixture_bearer(token: &str) -> axum::http::HeaderValue {
    axum::http::HeaderValue::from_str(&format!("Bearer {token}")).unwrap()
}

fn fixture_loopback(value: &str) -> reqwest::Url {
    let url = reqwest::Url::parse(value).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert!(url.port().is_some_and(|port| port > 1024 && port != 5432));
    assert!(url.username().is_empty() && url.password().is_none());
    assert!(url.query().is_none() && url.fragment().is_none());
    url
}

async fn financial_relay_route(
    axum::extract::State(peers): axum::extract::State<FinancialRelayRoutes>,
    request: axum::extract::Request,
) -> Result<axum::response::Response, axum::http::StatusCode> {
    use axum::{
        body::{Body, to_bytes},
        http::{Method, StatusCode, header},
    };
    let (parts, body) = request.into_parts();
    if parts.uri.query().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let body = to_bytes(body, 128 * 1024)
        .await
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
    let rpc = serde_json::from_slice::<Value>(&body).ok();
    let path = parts.uri.path();
    let mcp_at_audience = path == peers.audience.path()
        && (parts.method != Method::POST
            || rpc
                .as_ref()
                .is_some_and(|body| body.get("jsonrpc").is_some()));
    // Wrong-role discovery is intentional fixture input. Native workflow use
    // must refuse that binding before it can reach any tools/call request.
    let data = if path == peers.shop.url.path() {
        Some(peers.shop)
    } else if path == peers.marketing.url.path() {
        Some(peers.marketing)
    } else if mcp_at_audience {
        match peers.wrong_role {
            Some(FinancialDataRole::Shop) => Some(peers.shop),
            Some(FinancialDataRole::Marketing) => Some(peers.marketing),
            None => return Err(StatusCode::NOT_FOUND),
        }
    } else {
        None
    };
    let mut headers = parts.headers;
    for key in [header::HOST, header::TRANSFER_ENCODING, header::CONNECTION] {
        headers.remove(key);
    }
    let target = if let Some(data) = data {
        if headers.get(header::AUTHORIZATION) != Some(&data.expected) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if rpc
            .as_ref()
            .is_some_and(|body| body["method"] == "tools/call")
        {
            data.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        headers.insert(header::AUTHORIZATION, data.upstream);
        data.url
    } else {
        if parts.method != Method::POST
            || headers.get(header::AUTHORIZATION) != Some(&peers.authority_bearer)
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if path == peers.audience.path() {
            peers.audience
        } else if path == peers.accept.path() {
            peers.accept
        } else {
            return Err(StatusCode::NOT_FOUND);
        }
    };
    let upstream = peers
        .client
        .request(parts.method, target)
        .headers(headers)
        .body(body)
        .send()
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let status = upstream.status();
    let headers = upstream.headers().clone();
    let mut response = axum::response::Response::new(Body::from_stream(upstream.bytes_stream()));
    *response.status_mut() = status;
    for (name, value) in headers {
        if let Some(name) = name
            && name != header::TRANSFER_ENCODING
            && name != header::CONNECTION
        {
            response.headers_mut().append(name, value);
        }
    }
    Ok(response)
}

pub(super) async fn refuse_equal_endpoint(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    candidate: PollCandidate,
    relay: &FinancialPeerRelay,
    role: FinancialDataRole,
    cancel: &CancellationToken,
) {
    assert_eq!(relay.calls(role), 0);
    assert_start_refused(p, worker, candidate, cancel).await;
    assert_eq!(relay.calls(role), 0);
    eprintln!(
        "Published {} use refused the native audience URL before quota, activation or data entry.",
        role.name()
    );
}

async fn assert_start_refused(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    candidate: PollCandidate,
    cancel: &CancellationToken,
) {
    let quota = || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workflow_mcp_review_debits")
            .fetch_one(p.pool())
    };
    let before = quota().await.unwrap();
    a3_assert_candidate_due(p, candidate).await;
    let result = a3_process_candidate(worker, candidate, cancel).await;
    assert!(matches!(
        result,
        A3WorkerObservation::Checked(WorkDisposition::Deferred)
    ));
    let scope = candidate.scope;
    let (pending, attempts, markers, entries, grants): (bool, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT j.status='pending' AND j.execution_generation IS NULL
                 AND j.meta_financial_retry_at>clock_timestamp() AND j.attempt_ordinal=1
                 AND e.activated_at IS NULL AND r.meta_financial_scope IS NOT NULL,
                (SELECT count(*) FROM task_attempts a WHERE a.task_id=j.id),
                (SELECT count(*) FROM workflow_action_dispatches a
                    WHERE (a.company_id,a.run_id,a.execution_id)=(r.company_id,r.id,e.id)),
                (SELECT count(*) FROM workflow_action_remote_entries a
                    WHERE (a.company_id,a.run_id,a.execution_id)=(r.company_id,r.id,e.id)),
                (SELECT count(*) FROM workflow_mcp_review_tickets q
                    WHERE (q.company_id,q.authority_job_id)=(j.company_id,j.id))
         FROM background_tasks j
         JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
         JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
         WHERE (r.company_id,r.id,e.id,j.id)=($1,$2,$3,$4)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        (pending, attempts, markers, entries, grants),
        (true, 0, 0, 0, 0)
    );
    assert_eq!(quota().await.unwrap(), before);
    let decisions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_decisions WHERE (company_id,run_id,execution_id)=($1,$2,$3)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(decisions, 0);
}

pub(super) async fn same_bearer_split(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    run: RunId,
    cancel: &CancellationToken,
) {
    let candidate = a3_shop_candidate(p, company, run).await;
    let PendingMcp::Ready(owner) = McpStart::load(p, candidate.scope).await.unwrap() else {
        panic!("the two valid native paths are eligible under the same test bearer");
    };
    let [(audience, audience_pin), (data, data_pin)] = owner.fixture_keys();
    assert_eq!(audience.credential, data.credential);
    assert_ne!(audience.endpoint, data.endpoint);
    assert_ne!(audience_pin.connection, data_pin.connection);
    Box::pin(full_lane(p, worker, company, run, cancel, "data", false)).await;
    let paid: Vec<(String, i16, i16, Uuid)> = sqlx::query_as(
        "SELECT a.endpoint,a.demand,d.origin_purpose,d.discovery_connection_id
         FROM a3_observed_mcp_worker_grant a JOIN workflow_mcp_review_debits d
           ON (d.endpoint,d.credential,d.origin_turn)=(a.endpoint,a.credential,a.turn_id)
         WHERE a.job=$1 ORDER BY a.demand DESC,d.origin_purpose",
    )
    .bind(candidate.scope.job.0)
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(
        paid,
        [
            (
                audience.endpoint.as_str().to_owned(),
                2,
                0,
                audience_pin.connection
            ),
            (
                audience.endpoint.as_str().to_owned(),
                2,
                1,
                audience_pin.connection
            ),
            (data.endpoint.as_str().to_owned(), 1, 0, data_pin.connection),
        ]
    );
    eprintln!(
        "The same bearer used separate native paths and an atomic two-plus-one reserve with its exact paid pins and purposes."
    );
}

pub(super) async fn refuse_required_approval(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    candidate: PollCandidate,
    cancel: &CancellationToken,
) {
    assert_start_refused(p, worker, candidate, cancel).await;
    eprintln!(
        "Published MCP start refused current local approval before quota, activation or decision."
    );
}

struct ApprovalRacePool<'a>(&'a PostgresPersistence);

impl crate::adapters::persistence::workflow::tests::admission_tests::lease_tests::resolution_gate::GatePool for ApprovalRacePool<'_> {
    fn gate_pool(&self) -> &sqlx::PgPool {
        self.0.pool()
    }
}

/// Flip the reviewed operation after the worker actually prepared the paid
/// native data session and reached the original entry authority check.
pub(super) async fn refuse_changed_approval_after_preparation(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    candidate: PollCandidate,
    actor: WorkflowActor,
    cancel: &CancellationToken,
) {
    use crate::adapters::persistence::workflow::tests::admission_tests::lease_tests::resolution_gate::{
        Gate, Stall, connect,
    };
    let scope = candidate.scope;
    let PendingMcp::Ready(owner) = McpStart::load(p, scope).await.unwrap() else {
        panic!("the original reviewed Shop policy must allow this exact current start");
    };
    let [(audience, audience_pin), (data, data_pin)] = owner.fixture_keys();
    tokio::join!(await_empty(p, &audience), await_empty(p, &data));
    let pool = ApprovalRacePool(p);
    let mut observer = connect(&pool).await.0;
    let mut gate = Gate::arm(
        &pool,
        "workflow_mcp_review_debits",
        "UPDATE",
        &format!("(NEW.discovery_company_id,NEW.discovery_connection_id,NEW.origin_purpose)=('{}','{}',1)
                   AND OLD.closed_at IS NULL AND NEW.closed_at IS NOT NULL",
            scope.company.as_uuid(), audience_pin.connection),
        Stall::Commit,
    ).await;
    a3_assert_candidate_due(p, candidate).await;
    let processing = worker.process(candidate, cancel);
    tokio::pin!(processing);
    tokio::select! {
        biased;
        result = &mut processing => panic!("expected a real prepared Shop session before policy change, got {result:?}"),
        _ = gate.stalled(&mut observer, &[&|| true]) => {},
    }
    let paid: Vec<(i16, i16, Uuid)> = sqlx::query_as(
        "SELECT ticket.authority_size,charge.origin_purpose,charge.discovery_connection_id
         FROM workflow_mcp_review_tickets ticket JOIN workflow_mcp_review_debits charge
           ON (charge.endpoint,charge.credential,charge.origin_turn)=(ticket.endpoint,ticket.credential,ticket.turn_id)
         WHERE (ticket.company_id,ticket.run_id,ticket.execution_id,ticket.authority_job_id)=($1,$2,$3,$4)
           AND ticket.turn_expires_at>clock_timestamp() AND ticket.authority_used=ticket.authority_size
         ORDER BY ticket.authority_size DESC,charge.origin_purpose LIMIT 4",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(scope.job.0)
      .fetch_all(p.pool()).await.unwrap();
    assert_eq!(
        paid,
        [
            (2, 0, audience_pin.connection),
            (2, 1, audience_pin.connection),
            (1, 0, data_pin.connection)
        ]
    );
    let (version, snapshot): (Uuid, Value) = sqlx::query_as("SELECT version,snapshot
        FROM workflow_mcp_operations WHERE (company_id,connection_id,name)=($1,$2,'get_shop') AND revoked_at IS NULL")
        .bind(scope.company.as_uuid()).bind(data_pin.connection).fetch_one(p.pool()).await.unwrap();
    let changed = p
        .register_mcp_operation(
            scope.company,
            actor,
            McpOperationWrite {
                connection: data_pin.connection,
                catalog_revision: data_pin.revision,
                expected_version: Some(version),
                operation: McpOperation {
                    tool: serde_json::from_value(snapshot).unwrap(),
                    approval_required: true,
                },
            },
        )
        .await
        .unwrap();
    assert_ne!(changed, version);
    gate.drain().await;
    assert_eq!(processing.await.unwrap(), WorkDisposition::Deferred);
    assert_eq!(
        a3_action_counts(p, scope.company, scope.run, "shop").await,
        (0, 0, 0)
    );
    let committed: (bool,i64,i64,i64) = sqlx::query_as(
        "SELECT job.status='pending' AND job.execution_generation IS NULL AND execution.activated_at IS NULL,
                (SELECT count(*) FROM task_attempts WHERE task_id=job.id),
                (SELECT count(*) FROM workflow_decisions WHERE (company_id,run_id,execution_id)=(job.company_id,execution.run_id,execution.id)),
                (SELECT count(*) FROM workflow_budget_receipts WHERE (company_id,run_id,execution_id)=(job.company_id,execution.run_id,execution.id))
           FROM background_tasks job JOIN workflow_executions execution ON (execution.company_id,execution.id)=(job.company_id,job.workflow_execution_id)
          WHERE (job.company_id,job.id,execution.run_id,execution.id)=($1,$2,$3,$4)",
    ).bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
      .fetch_one(p.pool()).await.unwrap();
    assert_eq!(committed, (true, 0, 0, 0));
    assert_eq!(a3_retained_quota(p, &audience).await, 2);
    assert_eq!(a3_retained_quota(p, &data).await, 1);
    let due: DateTime<Utc> = sqlx::query_scalar(
        "SELECT greatest(run_at,meta_financial_retry_at) FROM background_tasks WHERE id=$1",
    )
    .bind(scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    a3_wait_until(due).await;
    assert_start_refused(p, worker, candidate, cancel).await;
    eprintln!(
        "Re-reviewed Shop after all three original preparation charges and before locked entry. The current policy rolled back claim and intent; paid units stayed retained, and the next worker neither charged nor dispatched."
    );
}

/// A staff policy change invalidates only the exact older ungranted pair.
pub(super) async fn refuse_queued_approval(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    older: PollCandidate,
    younger: PollCandidate,
    actor: WorkflowActor,
    cancel: &CancellationToken,
) {
    type Wait = (i64, i16, i32, bool);
    async fn pair(p: &PostgresPersistence, candidate: PollCandidate) -> Vec<Wait> {
        sqlx::query_as("SELECT joint_order,authority_size,position_ordinal,turn_id IS NULL
            FROM workflow_mcp_review_tickets WHERE (company_id,run_id,execution_id,authority_job_id)=($1,$2,$3,$4)
              AND joint_order IS NOT NULL ORDER BY authority_size LIMIT 3")
            .bind(candidate.scope.company.as_uuid()).bind(candidate.scope.run.as_uuid())
            .bind(candidate.scope.execution.as_uuid()).bind(candidate.scope.job.0)
            .fetch_all(p.pool()).await.unwrap()
    }

    let PendingMcp::Ready(owner) = McpStart::load(p, older.scope).await.unwrap() else {
        panic!("the original effective Shop grant permits the published work");
    };
    let [(audience, _), (data, pin)] = owner.fixture_keys();
    tokio::join!(await_empty(p, &audience), await_empty(p, &data));
    let retained = discovery_debits(p, &data, pin, 10).await;
    for candidate in [older, younger] {
        a3_assert_candidate_due(p, candidate).await;
        assert!(matches!(
            a3_process_candidate(worker, candidate, cancel).await,
            A3WorkerObservation::Checked(WorkDisposition::Deferred)
        ));
    }
    let first = pair(p, older).await;
    let second = pair(p, younger).await;
    for queued in [&first, &second] {
        assert_eq!(queued.len(), 2);
        assert_eq!(queued[0], (queued[1].0, 1, 1, true));
        assert_eq!(queued[1], (queued[0].0, 2, 1, true));
    }
    assert!(first[0].0 < second[0].0);
    let company = older.scope.company;
    let (version, snapshot): (Uuid, Value) = sqlx::query_as("SELECT version,snapshot
        FROM workflow_mcp_operations WHERE (company_id,connection_id,name)=($1,$2,'get_shop') AND revoked_at IS NULL")
        .bind(company.as_uuid()).bind(pin.connection).fetch_one(p.pool()).await.unwrap();
    let review = |previous, approval_required| McpOperationWrite {
        connection: pin.connection,
        catalog_revision: pin.revision,
        expected_version: Some(previous),
        operation: McpOperation {
            tool: serde_json::from_value(snapshot.clone()).unwrap(),
            approval_required,
        },
    };
    let changed = p
        .register_mcp_operation(company, actor, review(version, true))
        .await
        .unwrap();
    assert_ne!(changed, version);
    let due: DateTime<Utc> = sqlx::query_scalar(
        "SELECT max(meta_financial_retry_at) FROM background_tasks WHERE id IN ($1,$2)",
    )
    .bind(older.scope.job.0)
    .bind(younger.scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    a3_wait_until(due).await;
    assert_start_refused(p, worker, older, cancel).await;
    assert!(pair(p, older).await.is_empty());
    assert_eq!(pair(p, younger).await, second);
    let retained_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workflow_mcp_review_debits WHERE id=ANY($1)")
            .bind(&retained)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(retained_count, 10);
    let restored = p
        .register_mcp_operation(company, actor, review(changed, false))
        .await
        .unwrap();
    assert_ne!(restored, changed);
    a3_assert_candidate_due(p, younger).await;
    a3_process_candidate(worker, younger, cancel).await;
    assert_eq!(
        a3_action_counts(p, company, younger.scope.run, "shop").await,
        (1, 1, 1)
    );
    assert_eq!(
        a3_action_counts(p, company, older.scope.run, "shop").await,
        (0, 0, 0)
    );
    eprintln!(
        "The actual policy change withdrew only the original ungranted pair, preserved the second order and prior debit IDs, and the worker admitted one eligible Shop action after re-review."
    );
}

/// A real protected request competes with the worker's existing lane. Its
/// exact charged use remains attributable after removal; its abandoned use
/// and a changed connection pin do not.
async fn interactive_predecessor(
    p: &PostgresPersistence,
    company: CompanyId,
    viewer: WorkflowActor,
    position: review_authority::Turn,
    lane: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
) {
    use review_permits::{fixture_worker_queue_on, request};

    let dates = discovery_debits(p, lane, pin, 9).await;
    let use_audience = request::Position {
        identity: lane.clone(),
        scope: position.financial,
        pin,
    };
    let protected = request::Plan::new(
        company,
        viewer.user_id(),
        [174; 32],
        vec![use_audience.clone(), use_audience.clone()],
    )
    .unwrap();
    assert!(matches!(
        request::reserve(p, &protected, None).await.unwrap(),
        request::Admission::Deferred(_)
    ));
    let local = review_authority::LocalPosition {
        ordinal: 1,
        park: None,
        child_wait: None,
    };
    let Some(review_authority::Admission::Deferred(first_due)) =
        review_authority::reserve_local(p, lane, pin, position, local)
            .await
            .unwrap()
    else {
        panic!("the earlier protected request retains its real shadow");
    };
    let job = position.scope.job.0;
    let mut read = a3_progress_read(p).await.unwrap();
    let stamp: DateTime<Utc> = sqlx::query_scalar("SELECT transaction_timestamp()")
        .fetch_one(&mut *read)
        .await
        .unwrap();
    let clock = A3QuotaClock::capture(
        &mut read,
        (job, None, 1),
        first_due,
        tokio::time::Instant::now(),
        A3QuotaQueue::Local,
        None,
    )
    .await;
    let captured = &clock.lanes[0];
    assert_eq!(captured.requests.len(), 2);
    assert!(
        captured
            .requests
            .iter()
            .all(|use_| use_.generation.is_none())
    );
    assert_eq!(
        fixture_worker_queue_on(&mut read, lane, stamp)
            .await
            .unwrap()
            .priority,
        Some((captured.requests[0].queue_order, 2))
    );
    assert!(
        a3_request_returns(&mut read, captured, stamp, true)
            .await
            .unwrap()
            .is_empty()
    );
    let now = tokio::time::Instant::now();
    let trace = clock.admission_trace_on(&mut read, stamp).await;
    let remaining = first_due.signed_duration_since(stamp).to_std().unwrap();
    let alarm = now + remaining + A3_PROGRESS_GRACE;
    let later_poll = first_due + chrono::TimeDelta::milliseconds(428);
    assert_eq!(trace.admission, review_permits::FixtureAdmission::Waiting);
    assert!(
        clock
            .current_blocker_on(&mut read, &trace, stamp, now, Some(alarm), later_poll)
            .await
    );
    read.rollback().await.unwrap();

    retire_fixture_debits(p, &dates[..1]).await;
    let request::Admission::Granted(grant) = request::reserve(p, &protected, None).await.unwrap()
    else {
        panic!("the protected request's exact earlier order uses sufficient capacity");
    };
    let mut read = a3_progress_read(p).await.unwrap();
    let stamp = sqlx::query_scalar("SELECT transaction_timestamp()")
        .fetch_one(&mut *read)
        .await
        .unwrap();
    let used = a3_request_returns(&mut read, captured, stamp, true)
        .await
        .unwrap();
    assert_eq!(used.len(), 2);
    assert!(used.iter().all(|(_, attributed)| *attributed));
    read.rollback().await.unwrap();

    let ReviewSessionAdmission::Granted { id, .. } = grant
        .charge(p, 0, &use_audience, &use_audience)
        .await
        .unwrap()
    else {
        panic!("exact protected grant produced one charged use");
    };
    review_permits::close(p, lane, id, None).await.unwrap();
    grant.finish(p).await.unwrap();
    let mut read = a3_progress_read(p).await.unwrap();
    let (due, stamp) = sqlx::query_as(
        "SELECT retain_until,transaction_timestamp() FROM workflow_mcp_review_debits WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *read)
    .await
    .unwrap();
    let kept = a3_request_returns(&mut read, captured, stamp, true)
        .await
        .unwrap();
    assert_eq!(
        kept,
        vec![(due, true)],
        "only the exact paid use survives its request"
    );
    let mut wrong_pin = captured.clone();
    wrong_pin
        .requests
        .iter_mut()
        .for_each(|use_| use_.revision += 1);
    assert!(
        a3_request_returns(&mut read, &wrong_pin, stamp, true)
            .await
            .unwrap()
            .is_empty()
    );
    read.rollback().await.unwrap();
    retire_fixture_debits(p, &dates[1..]).await;
    retire_fixture_debits(p, &[id]).await;
    let eligibility_world = tokio::time::Instant::now();
    let mut watch = A3FixtureProgress::new(eligibility_world);
    watch.quota = Some(clock);
    watch.observe(p, company, position.scope.run).await;
    assert!(watch.quota.as_ref().is_some_and(|clock| clock.eligible));
    let real_alarm = watch.active_deadline();
    assert!(
        real_alarm >= eligibility_world + A3_PROGRESS_GRACE,
        "the genuine projected eligibility starts the active grace"
    );
    assert!(
        watch
            .observe_at(p, company, position.scope.run, || real_alarm
                + Duration::from_millis(1))
            .await
            .is_err(),
        "the actual eligible job stalled with no durable progress"
    );
    let Some(review_authority::Admission::Granted(target)) =
        review_authority::reserve_local(p, lane, pin, position, local)
            .await
            .unwrap()
    else {
        panic!("the exact younger worker advances when actual quota returns");
    };
    review_authority::finish(p, lane, target).await.unwrap();
    eprintln!(
        "R33 protected request shadow, exact held use, charged debit retained after request removal, abandoned use and changed pin verified."
    );
}

async fn retire_fixture_debits(p: &PostgresPersistence, ids: &[Uuid]) {
    sqlx::query(
        "UPDATE workflow_mcp_review_debits d
         SET expires_at=transaction_timestamp()-interval '62 seconds',closed_at=transaction_timestamp()-interval '62 seconds',
             retain_until=transaction_timestamp()-interval '2 seconds' WHERE d.id=ANY($1)",
    ).bind(ids).execute(p.pool()).await.unwrap();
}
