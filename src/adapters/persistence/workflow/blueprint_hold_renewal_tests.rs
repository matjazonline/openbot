//! `blueprint_apply_hold_` (plan 10 p05 B1, gate `10B-P05-D1` r4 test (a), COORDINATION
//! `10B-C006` items 1 and 4): a lease renewal that starts just after an apply takes the company
//! row, and so waits out the apply's whole hold, still renews within its own bound.
//!
//! The holder stands in for the apply at its worst: it keeps the row to the hard end
//! `HoldLimits::PRODUCTION` gives plus the stop after it that `HoldLimits::after_end` allows, and
//! then rolls back. That no apply keeps it longer is the
//! department-side `blueprint_apply_hold_a_late_step_blocked_on_a_row_gives_up_at_the_end`.
use super::*;
use crate::adapters::persistence::{
    blueprint_apply::{
        HoldLimits, PostgresBlueprintApply,
        sandbox_setup::{
            ATTEMPT_ABORT_SETTLING, ATTEMPT_KEY_WAIT, ATTEMPT_QUEUE_WAIT, ATTEMPT_WRITE_START,
            AttemptAbortSettlement, PostgresSandboxSetup, SandboxSetupOwner,
        },
    },
    company,
    integrations::renewal_tests::commit_proxy::{CommitProxy, Fault},
    test_support::provisioning_templates,
};
use crate::application::{
    ports::sandbox_setup::{
        CloneCompanySetup, FreezeSandboxSetup, InstantiateAttemptSetup, SandboxSetup,
        SandboxSetupResult,
    },
    use_cases::agent::SpamScanning,
    workflow::{IdempotencyKey, WorkflowActor},
};
use std::sync::{Arc, OnceLock};

#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_a_renewal_behind_a_whole_hold_renews_and_the_step_survives() {
    let (f, scope) = fixture().await;
    let p = f.persistence();
    // The production lease (`infra::workflow::LEASE`), whose renewal attempt is bounded at 2 s.
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    assert_eq!(lease.attempt_bound(), Duration::from_secs(2));
    let claim = p
        .settled()
        .claim_io(scope, worker(), lease)
        .await
        .unwrap()
        .unwrap();
    let mut holder = p.pool().begin().await.unwrap();
    let holder_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *holder)
        .await
        .unwrap();
    // The row `lock_team` and the action transaction take first.
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(scope.company.as_uuid())
        .execute(&mut *holder)
        .await
        .unwrap();
    let locked_at = std::time::Instant::now();
    let renewal = tokio::spawn({
        let p = p.clone();
        async move {
            let started = std::time::Instant::now();
            let renewed = p.renew_io(claim.fence, lease).await;
            (renewed, started.elapsed())
        }
    });
    // The renewal is queued behind the holder before the hold runs out.
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                 WHERE datname = current_database() AND $1 = ANY(pg_blocking_pids(pid)))",
            )
            .bind(holder_pid)
            .fetch_one(p.pool())
            .await
            .unwrap();
            if blocked {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the renewal waits on the company row");
    // To the end and the stop after it that the other hold tests allow (B1-R1-F4).
    tokio::time::sleep(
        (HoldLimits::PRODUCTION.end() + HoldLimits::after_end())
            .saturating_sub(locked_at.elapsed()),
    )
    .await;
    holder.rollback().await.unwrap();
    let released = locked_at.elapsed();
    let (renewed, waited) = renewal.await.unwrap();
    let window = renewed.unwrap();
    assert!(window.is_some(), "the renewal renews");
    eprintln!(
        "blueprint_apply_hold renewal: row released at {released:?}, renewal done in {waited:?}, \
         {:?} left of its {:?} bound",
        lease.attempt_bound().saturating_sub(waited),
        lease.attempt_bound()
    );
    assert!(waited < lease.attempt_bound(), "{waited:?}");
    // The step still owns its lease.
    assert!(p.validate_io(claim.fence, lease).await.unwrap());
}

struct FrozenAttempt {
    service: PostgresSandboxSetup,
    source: CompanyId,
    actor: WorkflowActor,
    digest: String,
    eval: Uuid,
}

impl FrozenAttempt {
    async fn create(p: &PostgresPersistence, source: CompanyId) -> Self {
        let owner = sqlx::query_scalar("SELECT user_id FROM companies WHERE id=$1")
            .bind(source.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
        let actor = WorkflowActor::authenticated(owner).unwrap();
        let root = company::root_on(&mut p.pool().acquire().await.unwrap(), source)
            .await
            .unwrap();
        let setup = PostgresSandboxSetup::new(
            PostgresBlueprintApply::new(p.clone(), provisioning_templates()),
            SpamScanning::Available,
        );
        let sandbox = setup
            .clone_setup(CloneCompanySetup {
                source,
                root,
                actor,
                key: IdempotencyKey::parse("renewal-setup-clone").unwrap(),
                label: "Renewal source".into(),
                ttl: chrono::Duration::minutes(10),
                knowledge: Vec::new(),
            })
            .await
            .unwrap()
            .company;
        let digest = setup
            .freeze(FreezeSandboxSetup {
                source,
                sandbox,
                actor,
            })
            .await
            .unwrap();
        let service = attempt_installer(p.clone());
        Self {
            service,
            source,
            actor,
            digest,
            eval: Uuid::new_v4(),
        }
    }

    fn command(&self) -> InstantiateAttemptSetup {
        InstantiateAttemptSetup {
            source: self.source,
            actor: self.actor,
            eval_run: self.eval,
            snapshot_digest: self.digest.clone(),
            label: "Contended renewal attempt".into(),
            ttl: chrono::Duration::minutes(10),
        }
    }
}

fn attempt_installer(persistence: PostgresPersistence) -> PostgresSandboxSetup {
    PostgresSandboxSetup::new(
        PostgresBlueprintApply::new(
            persistence,
            provisioning_templates().with_hold(HoldLimits::PRODUCTION),
        ),
        SpamScanning::Available,
    )
}

async fn single_connection(options: sqlx::postgres::PgConnectOptions) -> sqlx::PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap()
}

async fn backend_pid(pool: &sqlx::PgPool) -> i32 {
    sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_sandbox_attempt_early_refusal_reuses_only_settled_connection() {
    let (fixture, scope) = fixture().await;
    let p = fixture.persistence();
    let frozen = FrozenAttempt::create(p, scope.company).await;
    let pool = p.pool();
    sqlx::raw_sql(
        "CREATE FUNCTION delay_attempt_step_test() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN
             PERFORM pg_sleep(GREATEST(0,1.275-EXTRACT(EPOCH FROM clock_timestamp()-transaction_timestamp())));
             RETURN NEW;
           END $$;
         CREATE TRIGGER delay_attempt_step_test BEFORE INSERT ON companies
           FOR EACH ROW WHEN (NEW.kind='eval_attempt') EXECUTE FUNCTION delay_attempt_step_test();",
    )
    .execute(pool)
    .await
    .unwrap();

    let direct = single_connection(pool.connect_options().as_ref().clone()).await;
    let service = attempt_installer(PostgresPersistence::new(direct.clone()));
    let pid = backend_pid(&direct).await;
    let started = Arc::new(OnceLock::new());
    let result = ATTEMPT_WRITE_START
        .scope(Some(started.clone()), service.instantiate(frozen.command()))
        .await;
    let elapsed = started.get().unwrap().elapsed();
    assert!(matches!(
        result, Err(AppError::BadRequest(reason)) if reason.contains("exceeded the installation hold")
    ));
    assert!(
        elapsed < HoldLimits::PRODUCTION.end(),
        "early refusal took {elapsed:?}"
    );
    assert_eq!(backend_pid(&direct).await, pid);
    assert_attempt_rolled_back(pool, scope.company).await;

    let proxy = CommitProxy::new(pool, Fault::DropAttemptSetupRollback).await;
    let proxied = single_connection(proxy.options.clone()).await;
    let service = attempt_installer(PostgresPersistence::new(proxied.clone()));
    let pid = backend_pid(&proxied).await;
    assert!(matches!(
        service.instantiate(frozen.command()).await,
        Err(AppError::BadRequest(reason)) if reason.contains("exceeded the installation hold")
    ));
    assert_eq!(proxy.dropped(), 1);
    assert_ne!(backend_pid(&proxied).await, pid);
    assert_attempt_rolled_back(pool, scope.company).await;
    sqlx::raw_sql(
        "DROP TRIGGER delay_attempt_step_test ON companies;
         DROP FUNCTION delay_attempt_step_test();",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(
        !service
            .instantiate(frozen.command())
            .await
            .unwrap()
            .replayed
    );
    eprintln!(
        "blueprint_apply hold: sandbox early refusal settled in {elapsed:?}, lost rollback replaced its connection"
    );
}

#[tokio::test]
async fn sandbox_snapshot_instantiate_lost_ready_commit_replays_on_a_fresh_connection() {
    let (fixture, scope) = fixture().await;
    let p = fixture.persistence();
    let frozen = FrozenAttempt::create(p, scope.company).await;
    let pool = p.pool();
    let proxy = CommitProxy::new(pool, Fault::DropAttemptSetupCommit).await;
    let proxied = single_connection(proxy.options.clone()).await;
    let service = PostgresSandboxSetup::new(
        PostgresBlueprintApply::new(
            PostgresPersistence::new(proxied.clone()),
            provisioning_templates(),
        ),
        SpamScanning::Available,
    );
    let pid = backend_pid(&proxied).await;
    assert!(matches!(
        service.instantiate(frozen.command()).await,
        Err(AppError::Conflict(reason)) if reason.contains("Retry the same request")
    ));
    assert_eq!(proxy.dropped(), 1);
    assert_ne!(backend_pid(&proxied).await, pid);
    let installed: Uuid = sqlx::query_scalar(
        "SELECT install.result_company_id FROM sandbox_setup_installs AS install
           JOIN sandbox_companies AS setup ON setup.company_id=install.company_id
           WHERE install.source_company_id=$1 AND install.eval_run_id=$2 AND setup.status='ready'",
    )
    .bind(scope.company.as_uuid())
    .bind(frozen.eval)
    .fetch_one(pool)
    .await
    .unwrap();
    let replay = service.instantiate(frozen.command()).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.company.as_uuid(), installed);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_companies WHERE source_company_id=$1 AND locked_by_eval_run_id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(frozen.eval)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

struct PendingAttempt {
    result: tokio::task::JoinHandle<AppResult<SandboxSetupResult>>,
    started: Arc<OnceLock<std::time::Instant>>,
    queued: Arc<tokio::sync::Notify>,
}

impl PendingAttempt {
    async fn wait_until_queued(&self) {
        tokio::time::timeout(Duration::from_secs(2), self.queued.notified())
            .await
            .expect("the real attempt reached its shared admission queue");
        assert!(self.started.get().is_none());
    }

    async fn wait_until_writing(&self) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while self.started.get().is_none() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("the admitted attempt reached the real write clock");
    }
}

fn pending_attempt(
    service: PostgresSandboxSetup,
    command: InstantiateAttemptSetup,
    settling: Option<Arc<AttemptAbortSettlement>>,
) -> PendingAttempt {
    let started = Arc::new(OnceLock::new());
    let queued = Arc::new(tokio::sync::Notify::new());
    let result = tokio::spawn(
        ATTEMPT_QUEUE_WAIT.scope(
            queued.clone(),
            ATTEMPT_WRITE_START.scope(
                Some(started.clone()),
                ATTEMPT_ABORT_SETTLING
                    .scope(settling, async move { service.instantiate(command).await }),
            ),
        ),
    );
    PendingAttempt {
        result,
        started,
        queued,
    }
}

async fn quota_waiters(
    pool: &sqlx::PgPool,
    holder: i32,
    expected: usize,
) -> Vec<(i32, chrono::DateTime<chrono::Utc>)> {
    tokio::time::timeout(HoldLimits::PRODUCTION.end(), async {
        loop {
            let transactions = sqlx::query_as(
                "SELECT pid,xact_start FROM pg_stat_activity
                   WHERE xact_start IS NOT NULL AND $1=ANY(pg_blocking_pids(pid)) ORDER BY pid",
            )
            .bind(holder)
            .fetch_all(pool)
            .await
            .unwrap();
            if transactions.len() == expected {
                return transactions;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("the expected live setup attempts reached the real quota gate")
}

async fn assert_no_attempts(pool: &sqlx::PgPool, evals: &[Uuid]) {
    let any: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sandbox_companies WHERE locked_by_eval_run_id=ANY($1))
             OR EXISTS(SELECT 1 FROM sandbox_setup_installs WHERE eval_run_id=ANY($1))",
    )
    .bind(evals)
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(!any);
}

#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_sandbox_attempt_abandoned_writers_retain_reservations() {
    Box::pin(verify_abandoned_writers()).await;
}

async fn verify_abandoned_writers() {
    use crate::application::use_cases::company::{CompanyPersistence, CompanyWrite};

    let (fixture, scope) = fixture().await;
    let observer = fixture.persistence().pool();
    let frozen = FrozenAttempt::create(fixture.persistence(), scope.company).await;
    let other_source = CompanyPersistence::create(
        fixture.persistence(),
        frozen.actor.user_id(),
        CompanyWrite {
            name: "Second attempt source".to_owned(),
            slug: format!("second-attempt-source-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let other_frozen =
        FrozenAttempt::create(fixture.persistence(), CompanyId::new(other_source.id)).await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect_with(observer.connect_options().as_ref().clone())
        .await
        .unwrap();
    let persistence = PostgresPersistence::new(pool.clone());
    let owner = SandboxSetupOwner::new(PostgresBlueprintApply::new(
        persistence.clone(),
        provisioning_templates().with_hold(HoldLimits::PRODUCTION),
    ));
    let left = owner.service(SpamScanning::Available);
    let right = owner.service(SpamScanning::Available);
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let claim = persistence
        .settled()
        .claim_io(scope, worker(), lease)
        .await
        .unwrap()
        .unwrap();
    let mut quota = observer.begin().await.unwrap();
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *quota)
        .await
        .unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('openbot sandbox creation',0))")
        .execute(&mut *quota)
        .await
        .unwrap();
    let probe = || {
        Arc::new(AttemptAbortSettlement {
            waiting: tokio::sync::Notify::new(),
            resume: tokio::sync::Notify::new(),
        })
    };
    let fresh = || InstantiateAttemptSetup {
        eval_run: Uuid::new_v4(),
        ..frozen.command()
    };
    let (first_probe, second_probe) = (probe(), probe());
    let second_key = Uuid::new_v4();
    let first = pending_attempt(left.clone(), frozen.command(), Some(first_probe.clone()));
    let second = pending_attempt(
        right.clone(),
        InstantiateAttemptSetup {
            eval_run: second_key,
            ..frozen.command()
        },
        Some(second_probe.clone()),
    );
    let old_backends = quota_waiters(observer, holder, 2).await;
    let third = pending_attempt(left.clone(), other_frozen.command(), None);
    third.wait_until_queued().await;
    let fourth = pending_attempt(right.clone(), fresh(), None);
    fourth.wait_until_queued().await;
    let expired = fresh();
    let dropped_key = expired.eval_run;
    let cancelled = pending_attempt(right, expired, None);
    cancelled.wait_until_queued().await;
    cancelled.result.abort();
    assert!(cancelled.result.await.unwrap_err().is_cancelled());
    assert!(cancelled.started.get().is_none());

    // A second configured pool participates in the same quota protocol independently.
    let independent = pending_attempt(frozen.service.clone(), fresh(), None);
    quota_waiters(observer, holder, 3).await;
    first.result.abort();
    second.result.abort();
    assert!(first.result.await.unwrap_err().is_cancelled());
    assert!(second.result.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_millis(250), async {
        tokio::join!(
            first_probe.waiting.notified(),
            second_probe.waiting.notified()
        );
    })
    .await
    .unwrap();
    let held = quota_waiters(observer, holder, 3).await;
    assert!(old_backends.iter().all(|pid| held.contains(pid)));
    assert!(third.started.get().is_none() && fourth.started.get().is_none());

    // One reserved checkout is deliberately held while the original fence renews through the other.
    let spare = tokio::time::timeout(Duration::from_millis(200), pool.acquire())
        .await
        .unwrap()
        .unwrap();
    let renewal = Instant::now();
    assert!(
        persistence
            .renew_io(claim.fence, lease)
            .await
            .unwrap()
            .is_some()
    );
    let renewed_in = renewal.elapsed();
    assert!(renewed_in < lease.attempt_bound());
    drop(spare);

    first_probe.resume.notify_one();
    third.wait_until_writing().await;
    assert!(fourth.started.get().is_none());
    let held = quota_waiters(observer, holder, 3).await;
    assert_eq!(
        old_backends
            .iter()
            .filter(|identity| held.contains(identity))
            .count(),
        1
    );
    let settle_bound = HoldLimits::PRODUCTION.end() + HoldLimits::after_end();
    assert!(first.started.get().unwrap().elapsed() < settle_bound);
    second_probe.resume.notify_one();
    fourth.wait_until_writing().await;
    let held = quota_waiters(observer, holder, 3).await;
    assert!(old_backends.iter().all(|identity| !held.contains(identity)));
    assert!(second.started.get().unwrap().elapsed() < settle_bound);
    quota.rollback().await.unwrap();
    for pending in [third, fourth, independent] {
        assert!(!pending.result.await.unwrap().unwrap().replayed);
    }
    assert_no_attempts(observer, &[frozen.eval, second_key, dropped_key]).await;
    assert!(persistence.validate_io(claim.fence, lease).await.unwrap());
    let recovered = left.instantiate(frozen.command()).await.unwrap();
    let replay = left.instantiate(frozen.command()).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.company, recovered.company);
    eprintln!(
        "blueprint_apply hold: abandoned writers settled before queued checkout, original lease renewed in {renewed_in:?}"
    );
}

#[tokio::test]
async fn sandbox_snapshot_instantiate_abandonment_during_commit_replays_exactly_once() {
    let (fixture, scope) = fixture().await;
    let p = fixture.persistence();
    let frozen = FrozenAttempt::create(p, scope.company).await;
    let proxy = CommitProxy::new(p.pool(), Fault::PauseAttemptSetupCommit).await;
    let gate = proxy.gate();
    let pause = gate.acquire().await.unwrap();
    let pool = single_connection(proxy.options.clone()).await;
    let owner = SandboxSetupOwner::new(PostgresBlueprintApply::new(
        PostgresPersistence::new(pool.clone()),
        provisioning_templates(),
    ));
    let first = pending_attempt(
        owner.service(SpamScanning::Available),
        frozen.command(),
        None,
    );
    proxy.wait_drop().await;
    let ready: Uuid = sqlx::query_scalar(
        "SELECT company_id FROM sandbox_setup_installs WHERE source_company_id=$1 AND eval_run_id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(frozen.eval)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let retry = pending_attempt(
        owner.service(SpamScanning::Available),
        frozen.command(),
        None,
    );
    retry.wait_until_queued().await;
    first.result.abort();
    assert!(first.result.await.unwrap_err().is_cancelled());
    assert!(retry.started.get().is_none());
    drop(pause);
    let replay = retry.result.await.unwrap().unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.company.as_uuid(), ready);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_companies
           WHERE source_company_id=$1 AND locked_by_eval_run_id=$2 AND status='ready'",
    )
    .bind(scope.company.as_uuid())
    .bind(frozen.eval)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(count, 1);
}

async fn blocking_backend(pool: &sqlx::PgPool, holder: i32) -> i32 {
    tokio::time::timeout(Duration::from_millis(1600), async {
        loop {
            let pid = sqlx::query_scalar::<_, i32>(
                "SELECT pid FROM pg_stat_activity WHERE datname=current_database()
                 AND $1 = ANY(pg_blocking_pids(pid)) ORDER BY query_start LIMIT 1",
            )
            .bind(holder)
            .fetch_optional(pool)
            .await
            .unwrap();
            if let Some(pid) = pid {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("the actual setup or renewal reached its contested lock")
}

async fn assert_attempt_rolled_back(pool: &sqlx::PgPool, source: CompanyId) {
    let remaining: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM companies WHERE source_company_id=$1 AND kind='eval_attempt')
            OR EXISTS(SELECT 1 FROM sandbox_setup_installs WHERE source_company_id=$1 AND kind='eval_attempt')",
    ).bind(source.as_uuid()).fetch_one(pool).await.unwrap();
    assert!(!remaining);
}

#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_sandbox_attempt_late_quota_preserves_production_renewal() {
    let (fixture, scope) = fixture().await;
    let p = fixture.persistence();
    let frozen = FrozenAttempt::create(p, scope.company).await;
    let pool = p.pool();
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let claim = p
        .settled()
        .claim_io(scope, worker(), lease)
        .await
        .unwrap()
        .unwrap();
    let mut quota = pool.begin().await.unwrap();
    let quota_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *quota)
        .await
        .unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('openbot sandbox creation',0))")
        .execute(&mut *quota)
        .await
        .unwrap();
    let (service, command) = (frozen.service.clone(), frozen.command());
    let started = Arc::new(OnceLock::new());
    let attempt = tokio::spawn(
        ATTEMPT_WRITE_START.scope(Some(started.clone()), async move {
            service.instantiate(command).await
        }),
    );
    let attempt_pid = blocking_backend(pool, quota_pid).await;
    let (service, command) = (frozen.service.clone(), frozen.command());
    let waiting = Arc::new(tokio::sync::Notify::new());
    let same_key = tokio::spawn(ATTEMPT_KEY_WAIT.scope(waiting.clone(), async move {
        service.instantiate(command).await
    }));
    tokio::time::timeout(Duration::from_millis(250), waiting.notified())
        .await
        .unwrap();
    let direct = Instant::now();
    assert!(p.renew_io(claim.fence, lease).await.unwrap().is_some());
    assert!(
        !attempt.is_finished(),
        "the renewal completed while actual staging awaited the quota"
    );
    let direct_elapsed = direct.elapsed();

    // An ordinary source deletion writer takes FOR UPDATE. It waits behind the attempt's
    // KEY SHARE; a later renewal may wait indirectly behind that writer's queued tuple lock.
    let ordinary_worker = tokio::spawn({
        let pool = pool.clone();
        async move {
            let mut ordinary = pool.begin().await.unwrap();
            sqlx::query("SELECT id FROM companies WHERE id=$1 FOR UPDATE")
                .bind(scope.company.as_uuid())
                .execute(&mut *ordinary)
                .await
                .unwrap();
            ordinary.rollback().await.unwrap();
        }
    });
    blocking_backend(pool, attempt_pid).await;
    let indirect = tokio::spawn({
        let p = p.clone();
        async move {
            let start = Instant::now();
            let result = p.renew_io(claim.fence, lease).await.unwrap();
            (result, start.elapsed())
        }
    });
    assert!(attempt.await.unwrap().is_err());
    let released = started.get().unwrap().elapsed();
    assert!(
        released <= HoldLimits::PRODUCTION.end() + HoldLimits::after_end(),
        "setup settlement took {released:?}"
    );
    same_key.abort();
    assert!(same_key.await.unwrap_err().is_cancelled());
    ordinary_worker.await.unwrap();
    let (window, waited) = indirect.await.unwrap();
    assert!(window.is_some());
    assert!(direct_elapsed < lease.attempt_bound());
    assert!(
        waited < lease.attempt_bound(),
        "renewal behind the ordinary waiter took {waited:?}"
    );
    assert!(p.validate_io(claim.fence, lease).await.unwrap());
    assert_attempt_rolled_back(pool, scope.company).await;
    tokio::time::sleep_until(tokio::time::Instant::from_std(
        *started.get().unwrap() + HoldLimits::PRODUCTION.end(),
    ))
    .await;
    quota.rollback().await.unwrap();
    let installed = frozen.service.instantiate(frozen.command()).await.unwrap();
    let replay = frozen.service.instantiate(frozen.command()).await.unwrap();
    assert_eq!(installed.company, replay.company);
    assert!(replay.replayed);
    eprintln!(
        "blueprint_apply_hold renewal: staged attempt returned after {released:?}, renewal while quota held {direct_elapsed:?}, renewal behind ordinary waiter {waited:?}"
    );
}

#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_sandbox_attempt_final_source_releases_for_renewal() {
    let (fixture, scope) = fixture().await;
    let p = fixture.persistence();
    let frozen = FrozenAttempt::create(p, scope.company).await;
    let pool = p.pool();
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let claim = p
        .settled()
        .claim_io(scope, worker(), lease)
        .await
        .unwrap()
        .unwrap();
    sqlx::raw_sql(
        "CREATE FUNCTION delay_attempt_insert_test() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN PERFORM pg_sleep(0.65); RETURN NEW; END $$;
         CREATE TRIGGER delay_attempt_insert_test BEFORE INSERT ON companies
           FOR EACH ROW WHEN (NEW.kind='eval_attempt') EXECUTE FUNCTION delay_attempt_insert_test();
         CREATE FUNCTION wait_for_install_receipt_test() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN PERFORM pg_sleep(5); RETURN NEW; END $$;
         CREATE TRIGGER wait_for_install_receipt_test BEFORE INSERT ON sandbox_setup_installs
           FOR EACH ROW EXECUTE FUNCTION wait_for_install_receipt_test();",
    )
    .execute(pool)
    .await
    .unwrap();
    let (service, command) = (frozen.service.clone(), frozen.command());
    let started = Arc::new(OnceLock::new());
    let attempt = tokio::spawn(
        ATTEMPT_WRITE_START.scope(Some(started.clone()), async move {
            service.instantiate(command).await
        }),
    );
    // Both sleep sites are in the single attempt write transaction. The first finishes
    // before publication. The second keeps the final source lock until the common deadline.
    let publisher_pid = tokio::time::timeout(HoldLimits::PRODUCTION.end(), async {
        loop {
            let publisher = sqlx::query_scalar::<_, i32>(
                "SELECT pid FROM pg_stat_activity WHERE datname=current_database()
                  AND wait_event='PgSleep' AND query LIKE 'INSERT INTO sandbox_setup_installs%'",
            )
            .fetch_optional(pool)
            .await
            .unwrap();
            if let Some(publisher) = publisher {
                break publisher;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("the real publication receipt holds the final source lock");
    let renewal = tokio::spawn({
        let p = p.clone();
        async move {
            let started = Instant::now();
            let result = p.renew_io(claim.fence, lease).await.unwrap();
            (result, started.elapsed())
        }
    });
    blocking_backend(pool, publisher_pid).await;
    assert!(attempt.await.unwrap().is_err());
    let released = started.get().unwrap().elapsed();
    assert!(
        (HoldLimits::PRODUCTION
            .end()
            .saturating_sub(Duration::from_millis(100))
            ..=HoldLimits::PRODUCTION.end() + HoldLimits::after_end())
            .contains(&released),
        "setup settlement took {released:?}"
    );
    let (window, waited) = renewal.await.unwrap();
    assert!(window.is_some());
    assert!(
        waited < lease.attempt_bound(),
        "renewal behind the ready fence took {waited:?}"
    );
    assert!(p.validate_io(claim.fence, lease).await.unwrap());
    assert_attempt_rolled_back(pool, scope.company).await;
    sqlx::raw_sql(
        "DROP TRIGGER wait_for_install_receipt_test ON sandbox_setup_installs;
         DROP TRIGGER delay_attempt_insert_test ON companies;",
    )
    .execute(pool)
    .await
    .unwrap();
    let installed = frozen.service.instantiate(frozen.command()).await.unwrap();
    assert!(!installed.replayed);
    eprintln!(
        "blueprint_apply_hold renewal: publication attempt returned after {released:?}, renewal behind the final source lock {waited:?}"
    );
}
