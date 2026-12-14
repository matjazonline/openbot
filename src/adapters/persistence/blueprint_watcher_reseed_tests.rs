//! `blueprint_watcher_reseed_` (finding 03 #9): a Blueprint update that changes what a watcher
//! reads, or how it compares it, starts the watcher again as if new, and a poll in flight cannot
//! write the old source's state back.

use std::time::Duration;

use super::blueprint_apply::{blueprints, planned_apply, team};
use super::blueprint_carried::{indented, schedulable};
use super::*;
use crate::adapters::persistence::blueprint_test_support::http_operations_yaml;
use crate::application::blueprint::Encoding;
use crate::application::transport::WorkerId;
use crate::application::workflow::change_diff::SeenItemUpsert;
use crate::application::workflow::change_watch::{
    BatchedWatchPollCommit, ChangeWatchQueue, ChangeWatcherLease,
};
use crate::domain::workflow::ChangeWatcherId;
use crate::domain::workflow::change_watch::{WatchPollOutcome, WatchSeenItemStatus};
use crate::use_cases::agent::SpamScanning;

const WATCHER: &str = "deal-watch";

/// The watcher starts enabled, so the operations it reads are part of the document (finding 03
/// #10).
fn document(proc_id: Uuid, operation: &str, max_runs_per_poll: u32) -> String {
    format!(
        "format_version: 1\nunit:\n  slug: team\n{ops}  procedures:\n    - id: {proc_id}\n      \
         title: WatchedProc\n      source: |\n{proc}  desks:\n    - slug: team-help\n      \
         name: Team help\n      bindings:\n        - procedure: {{id: {proc_id}}}\n          \
         watchers:\n            - slug: {WATCHER}\n              source_kind: http_operation\n              \
         connection_slug: hubspot\n              operation_name: {operation}\n              \
         timezone: UTC\n              check_interval_seconds: 600\n              \
         diff_mode: item_collection\n              diff_config:\n                \
         items_path: $.results\n                item_id_path: $.id\n              \
         seed_without_firing: true\n              max_runs_per_poll: {max_runs_per_poll}\n",
        ops = http_operations_yaml(
            "hubspot",
            &[("list_deals", "GET"), ("list_deals_v2", "GET")]
        ),
        proc = indented(&schedulable(proc_id, "Handled."), 8),
    )
}

async fn watcher_id(f: &Departments) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM workflow_change_watchers WHERE company_id = $1 AND slug = $2",
    )
    .bind(f.company)
    .bind(WATCHER)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

/// Gives the watcher the state a few polls leave: a baseline, digest, cursor, watermark, two
/// seen items and a live lease. Returns the lease.
async fn seeded(f: &Departments, watcher: Uuid) -> ChangeWatcherLease {
    let owner = WorkerId::random();
    let generation = Uuid::new_v4();
    let expires_at: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "UPDATE workflow_change_watchers \
         SET baseline_seeded_at = clock_timestamp(), last_snapshot_digest = $3, \
             cursor_value = 'page-7', source_watermark_at = clock_timestamp(), \
             status = 'active', next_check_at = clock_timestamp() + interval '1 hour', \
             lease_owner_worker_id = $4, lease_generation = $5, \
             lease_expires_at = clock_timestamp() + interval '5 minutes' \
         WHERE company_id = $1 AND id = $2 \
         RETURNING lease_expires_at",
    )
    .bind(f.company)
    .bind(watcher)
    .bind(vec![7u8; 32])
    .bind(owner.as_uuid())
    .bind(generation)
    .fetch_one(f.pool())
    .await
    .unwrap();
    for key in ["deal-1", "deal-2"] {
        insert_seen(f.pool(), f.company, watcher, key).await;
    }
    ChangeWatcherLease {
        watcher_id: ChangeWatcherId::new(watcher),
        owner_worker_id: owner,
        lease_generation: generation,
        expires_at,
    }
}

async fn insert_seen<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    company: Uuid,
    watcher: Uuid,
    key: &str,
) {
    sqlx::query(
        "INSERT INTO watch_seen_items (company_id, watcher_id, item_key, content_digest) \
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(company)
    .bind(watcher)
    .bind(key)
    .bind(vec![1u8; 32])
    .execute(executor)
    .await
    .unwrap();
}

#[derive(Debug, PartialEq)]
struct SourceState {
    baseline: bool,
    digest: bool,
    cursor: Option<String>,
    watermark: bool,
    leased: bool,
    due: bool,
    seen: i64,
}

async fn state(f: &Departments, watcher: Uuid) -> SourceState {
    let (baseline, digest, cursor, watermark, leased, due): (
        bool,
        bool,
        Option<String>,
        bool,
        bool,
        bool,
    ) = sqlx::query_as(
        "SELECT baseline_seeded_at IS NOT NULL, last_snapshot_digest IS NOT NULL, cursor_value, \
                source_watermark_at IS NOT NULL, lease_owner_worker_id IS NOT NULL, \
                next_check_at <= clock_timestamp() \
         FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(watcher)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let seen: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2",
    )
    .bind(f.company)
    .bind(watcher)
    .fetch_one(f.pool())
    .await
    .unwrap();
    SourceState {
        baseline,
        digest,
        cursor,
        watermark,
        leased,
        due,
        seen,
    }
}

const RESEEDED: SourceState = SourceState {
    baseline: false,
    digest: false,
    cursor: None,
    watermark: false,
    leased: false,
    due: true,
    seen: 0,
};

async fn preview_text(f: &Departments, team_id: DepartmentId, source: &str) -> String {
    let preview = blueprints(f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            team_id,
            source.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new());
    serde_json::to_string(&preview.operations).unwrap()
}

const CALLOUT: &str = "Redefines the source";

#[tokio::test]
async fn blueprint_watcher_reseed_on_a_new_source_and_keep_state_otherwise() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();
    planned_apply(
        &f,
        f.owner,
        team_id,
        &document(proc_id, "list_deals", 5),
        "init",
    )
    .await
    .unwrap()
    .unwrap();
    let watcher = watcher_id(&f).await;
    let lease = seeded(&f, watcher).await;

    // A change to how many runs a poll may start keeps everything the watcher learned.
    let tuned = document(proc_id, "list_deals", 7);
    assert!(!preview_text(&f, team_id, &tuned).await.contains(CALLOUT));
    planned_apply(&f, f.owner, team_id, &tuned, "tune")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        state(&f, watcher).await,
        SourceState {
            baseline: true,
            digest: true,
            cursor: Some("page-7".into()),
            watermark: true,
            leased: true,
            due: false,
            seen: 2,
        }
    );

    // Another operation is another source: the watcher starts again, and says so first.
    let redefined = document(proc_id, "list_deals_v2", 7);
    assert!(
        preview_text(&f, team_id, &redefined)
            .await
            .contains(CALLOUT)
    );
    planned_apply(&f, f.owner, team_id, &redefined, "redefine")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state(&f, watcher).await, RESEEDED);

    // The poll that held the lease cannot write the old source's state back.
    let commit = BatchedWatchPollCommit {
        poll_id: Uuid::new_v4(),
        outcome: WatchPollOutcome::NoChange,
        items_fetched: 1,
        added_count: 0,
        updated_count: 0,
        removed_count: 0,
        snapshot_digest: Some([9u8; 32]),
        next_cursor: Some("page-8".into()),
        source_watermark: chrono::Utc::now(),
        upsert_items: vec![SeenItemUpsert {
            item_key: "deal-3".into(),
            content_digest: [3u8; 32],
            status: WatchSeenItemStatus::Seen,
        }],
        touch_keys: Vec::new(),
        remove_keys: Vec::new(),
        mark_baseline_seeded: true,
        next_check_after_secs: 600,
    };
    let committed = f
        .persistence
        .commit_no_change_or_seed(CompanyId::new(f.company), lease, commit)
        .await
        .unwrap();
    assert!(!committed, "the old lease is fenced off");
    assert_eq!(state(&f, watcher).await, RESEEDED);
}

/// The competing order (D5 r2): a poll's commit holds the watcher row and has written seen items
/// when the redefining apply arrives. The apply waits for the row, then deletes what the commit
/// wrote, so nothing of the old source survives.
#[tokio::test]
async fn blueprint_watcher_reseed_waits_for_a_commit_holding_the_row_and_clears_its_items() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();
    planned_apply(
        &f,
        f.owner,
        team_id,
        &document(proc_id, "list_deals", 5),
        "init",
    )
    .await
    .unwrap()
    .unwrap();
    let watcher = watcher_id(&f).await;
    let lease = seeded(&f, watcher).await;

    // The poll's commit: the fenced watcher update first, then its seen items, not yet committed.
    let mut held = f.pool().begin().await.unwrap();
    let fenced = sqlx::query(
        "UPDATE workflow_change_watchers SET cursor_value = 'page-8', \
             lease_owner_worker_id = NULL, lease_generation = NULL, lease_expires_at = NULL \
         WHERE company_id = $1 AND id = $2 AND lease_owner_worker_id = $3 \
           AND lease_generation = $4 AND lease_expires_at > clock_timestamp()",
    )
    .bind(f.company)
    .bind(watcher)
    .bind(lease.owner_worker_id.as_uuid())
    .bind(lease.lease_generation)
    .execute(&mut *held)
    .await
    .unwrap()
    .rows_affected();
    assert_eq!(fenced, 1);
    insert_seen(&mut *held, f.company, watcher, "deal-3").await;

    let redefined = document(proc_id, "list_deals_v2", 5);
    let apply = planned_apply(&f, f.owner, team_id, &redefined, "redefine");
    let release = async {
        // The apply queues on the watcher row the commit holds; then the commit goes through.
        let mut waited = false;
        for _ in 0..200 {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock' \
                   AND query LIKE 'UPDATE workflow_change_watchers%'",
            )
            .fetch_one(f.pool())
            .await
            .unwrap();
            if waiting > 0 {
                waited = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        held.commit().await.unwrap();
        waited
    };
    let (applied, waited) = tokio::join!(apply, release);
    applied.unwrap().unwrap();
    assert!(
        waited,
        "the redefining apply waits for the row the commit holds"
    );

    assert_eq!(state(&f, watcher).await, RESEEDED);
}
