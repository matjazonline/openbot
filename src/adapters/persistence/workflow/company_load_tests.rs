//! The operator's per-company figures, read from real runs.
use super::*;
use crate::application::company_load::*;

async fn loads(p: &PostgresPersistence, search: Option<&str>) -> Vec<CompanyLoad> {
    p.company_loads(CompanyLoadQuery {
        search: search.map(str::to_owned),
        limit: 50,
        offset: 0,
    })
    .await
    .unwrap()
}

async fn claim(p: &PostgresPersistence, scope: ActivationRequest) -> ClaimedWorkflow {
    p.settled()
        .claim_io(scope, worker(), lease())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn company_load_counts_each_company_and_lists_the_busiest_first() {
    let (f, first) = fixture().await;
    let other = tenant(&f).await;
    let p = f.persistence();
    let queued = admit(&other, "queued").await;
    admit(&f, "second").await;
    admit(&f, "third").await;
    let claimed = claim(p, first).await;
    sqlx::query("INSERT INTO workflow_company_capacity (company_id,job_limit) VALUES ($1,5)")
        .bind(first.company.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();

    let listed = loads(p, None).await;
    assert_eq!(listed[0].id, first.company.as_uuid());
    assert_eq!(listed[1].id, queued.company.as_uuid());
    let (busy, quiet) = (&listed[0], &listed[1]);
    assert_eq!(
        (busy.running_jobs, busy.ready_jobs, busy.active_runs),
        (1, 2, CappedCount(3))
    );
    assert_eq!(
        (quiet.running_jobs, quiet.ready_jobs, quiet.active_runs),
        (0, 1, CappedCount(1))
    );
    assert_eq!((busy.own_limit, quiet.own_limit), (Some(5), None));
    // One company's own read agrees with its row in the list.
    for row in &listed {
        assert_eq!(p.company_load(row.id).await.unwrap().as_ref(), Some(row));
    }
    assert_eq!(p.company_load(Uuid::new_v4()).await.unwrap(), None);
    assert_eq!(p.deployment_load().await.unwrap().running_jobs, 1);

    // A search is text, not a pattern.
    let found = loads(p, Some(&quiet.slug.to_uppercase())).await;
    assert_eq!(found, std::slice::from_ref(quiet));
    assert!(loads(p, Some("%")).await.is_empty());

    finish(p, &claimed).await;
    let activity = p.company_activity(first.company.as_uuid()).await.unwrap();
    assert_eq!((activity.succeeded_runs, activity.failed_runs), (1, 0));
    let quiet = p.company_activity(queued.company.as_uuid()).await.unwrap();
    assert_eq!(quiet.succeeded_runs, 0);
}

#[tokio::test]
async fn company_load_lists_only_that_companys_open_runs_with_their_state() {
    let (f, first) = fixture().await;
    let other = tenant(&f).await;
    let p = f.persistence();
    admit(&other, "elsewhere").await;
    let queued = admit(&f, "queued").await;
    let parked = admit(&f, "parked").await;
    let done = admit(&f, "done").await;
    let claimed = claim(p, done).await;
    finish(p, &claimed).await;
    claim(p, first).await;
    // Park one run in place: which step kind parks it is not this read's concern.
    sqlx::raw_sql("ALTER TABLE workflow_runs DISABLE TRIGGER USER")
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET state='waiting',waiting_reason='decision' WHERE id=$1")
        .bind(parked.run.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();

    let runs = p.open_runs(first.company.as_uuid()).await.unwrap();
    let seen: Vec<_> = runs.iter().map(|run| (run.id, &run.status)).collect();
    assert_eq!(
        seen,
        [
            (first.run.as_uuid(), &OpenRunStatus::Running),
            (queued.run.as_uuid(), &OpenRunStatus::Queued),
            (
                parked.run.as_uuid(),
                &OpenRunStatus::Waiting(Some("decision".into()))
            ),
        ]
    );
    assert!(runs.iter().all(|run| run.step.is_some()));
    let load = p.company_load(first.company.as_uuid()).await.unwrap();
    let load = load.unwrap();
    assert_eq!(
        (load.active_runs, load.waiting_runs, load.ready_jobs),
        (CappedCount(2), CappedCount(1), 1)
    );

    // A child of a run that already started never fills the queue other work waits for.
    let waiting_to_start = async || {
        let activity = p.company_activity(first.company.as_uuid()).await.unwrap();
        activity.waiting_to_start
    };
    assert_eq!(waiting_to_start().await, 1);
    sqlx::query(
        "WITH link AS (INSERT INTO workflow_run_parents \
           (company_id,child_run_id,parent_run_id,parent_execution_id) VALUES ($1,$2,$3,$4)) \
         UPDATE workflow_runs SET parent_run_id=$3,parent_execution_id=$4 \
          WHERE company_id=$1 AND id=$2",
    )
    .bind(first.company.as_uuid())
    .bind(queued.run.as_uuid())
    .bind(first.run.as_uuid())
    .bind(first.execution.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(waiting_to_start().await, 0);
}

#[tokio::test]
async fn company_load_counts_the_newest_slots_of_machines_that_still_report() {
    let (f, _) = fixture().await;
    let p = f.persistence();
    assert_eq!(p.deployment_load().await.unwrap().workers, None);
    for (machine, age, slots) in [
        ("a", "5 seconds", 4),
        ("a", "20 seconds", 2),
        ("b", "10 seconds", 3),
        ("gone", "5 minutes", 16),
    ] {
        sqlx::query(
            "INSERT INTO runtime_metric_samples (machine_id,sampled_at,database_acquire_duration_ms, \
             database_acquire_succeeded,pool_size,pool_idle,pool_active,workflow_worker_slots) \
             VALUES ($1,clock_timestamp()-$2::interval,1,true,1,1,0,$3)",
        )
        .bind(machine)
        .bind(age)
        .bind(slots)
        .execute(p.pool())
        .await
        .unwrap();
    }
    assert_eq!(
        p.deployment_load().await.unwrap().workers,
        Some(WorkerSlots {
            machines: 2,
            slots: 7
        })
    );
}
