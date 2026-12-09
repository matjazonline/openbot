//! Change-watcher fixes from the review of commit 8e73f7f0 (findings 03 #5, #11, #13 and #17),
//! against the real queue, fetcher and admission.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::change_watchers_tests::{
    Admission, ScriptedHttpServer, WatcherSpec, admission, channel, make_due_now, make_fetcher,
    seed_http_connection_and_op, seed_watcher,
};
use super::*;
use crate::adapters::guarded_http::HttpDestinationPolicy;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::adapters::persistence::workflow::triggers_admin::dry_run_watcher_with_fetcher;
use crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher;
use crate::application::agent::ActionEffect;
use crate::application::transport::WorkerId;
use crate::application::workflow::change_watch_worker::ChangeWatchWorker;
use crate::application::workflow::triggers_admin::TriggerAuthoringScope;
use crate::domain::workflow::{ChangeWatcherId, CompanyId};

/// A desk bound to the example workflow, with the `tracker-api` connection serving `server`.
struct Watching {
    fixture: Fixture,
    p: PostgresPersistence,
    pool: sqlx::PgPool,
    desk: Uuid,
    binding: Uuid,
    server: ScriptedHttpServer,
}

impl Watching {
    async fn new(body: Value) -> Self {
        let fixture = Fixture::new().await;
        let pool = fixture.persistence.pool().clone();
        let p =
            PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
        let server = ScriptedHttpServer::start(body).await;
        let desk = channel(&fixture, "cw-fixes").await;
        let company = fixture.target.company.as_uuid();
        let actor = fixture.target.actor.user_id();
        let version = publish(&fixture.persistence, company, actor, source(None)).await;
        let binding = bind(
            &fixture.persistence,
            company,
            actor,
            version,
            RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            None,
        )
        .await;
        seed_http_connection_and_op(
            &pool,
            company,
            "tracker-api",
            &server.origin,
            "list_items",
            ActionEffect::Read,
            false,
        )
        .await;
        Self {
            fixture,
            p,
            pool,
            desk,
            binding: binding.as_uuid(),
            server,
        }
    }

    fn company(&self) -> Uuid {
        self.fixture.target.company.as_uuid()
    }

    /// An item-collection watcher over `$.items`, one run per new item.
    async fn watcher(&self, slug: &str, max_runs_per_poll: i32) -> Uuid {
        seed_watcher(
            &self.pool,
            WatcherSpec {
                company: self.company(),
                desk: Some(self.desk),
                binding: self.binding,
                slug,
                connection_slug: "tracker-api",
                operation_name: "list_items",
                diff_mode: "item_collection",
                diff_config: json!({
                    "items_path": "$.items",
                    "item_id_path": "$.id",
                    "fingerprint_paths": ["$.title"],
                    "emit_mode": "per_item"
                }),
                seed_without_firing: true,
                emit_on_no_change: false,
                max_runs_per_poll,
                max_seen_items: 500,
            },
        )
        .await
    }

    fn worker(&self) -> Worker {
        ChangeWatchWorker::new(
            Arc::new(self.p.clone()),
            make_fetcher(&self.p, &self.server.origin),
            admission(&self.p),
            self.p.clone(),
            WorkerId::random(),
            Duration::from_secs(1),
        )
    }

    async fn set(&self, watcher: Uuid, assignment: &str, value: Value) {
        sqlx::query(&format!(
            "UPDATE workflow_change_watchers SET {assignment} = $3 \
             WHERE company_id = $1 AND id = $2"
        ))
        .bind(self.company())
        .bind(watcher)
        .bind(value)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn times(&self, watcher: Uuid) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
        sqlx::query_as(
            "SELECT source_watermark_at, last_checked_at FROM workflow_change_watchers \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(self.company())
        .bind(watcher)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn last_outcome(&self, watcher: Uuid) -> String {
        sqlx::query_scalar(
            "SELECT outcome FROM workflow_change_watch_polls \
             WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
        )
        .bind(self.company())
        .bind(watcher)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    /// Makes the watcher due, ending any failure backoff, and runs one worker tick.
    async fn poll(&self, worker: &Worker, watcher: Uuid) {
        sqlx::query(
            "UPDATE workflow_change_watchers SET backoff_until = CASE WHEN status = 'error_backoff' \
                 THEN clock_timestamp() - interval '1 second' ELSE NULL END \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(self.company())
        .bind(watcher)
        .execute(&self.pool)
        .await
        .unwrap();
        make_due_now(&self.pool, self.company(), watcher).await;
        worker.run_once(&CancellationToken::new()).await.unwrap();
    }

    /// Each poll's outcome, refusal code, counts and error, oldest first.
    async fn history(
        &self,
        watcher: Uuid,
    ) -> Vec<(String, Option<String>, i32, i32, i32, Option<String>)> {
        sqlx::query_as(
            "SELECT outcome, refusal_code, items_fetched, added_count, runs_admitted, error_detail \
             FROM workflow_change_watch_polls WHERE company_id = $1 AND watcher_id = $2 \
             ORDER BY polled_at",
        )
        .bind(self.company())
        .bind(watcher)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    fn last_query(&self) -> String {
        self.server.queries().last().cloned().unwrap_or_default()
    }
}

type Worker = ChangeWatchWorker<
    PostgresPersistence,
    PostgresChangeWatchFetcher,
    Admission,
    PostgresPersistence,
>;

fn items(ids: &[&str]) -> Value {
    json!({"items": ids.iter().map(|id| json!({"id": id, "title": id})).collect::<Vec<_>>()})
}

/// `since=` as a raw request path carries it: UTC seconds, `Z`, `:` percent-encoded.
fn since(at: DateTime<Utc>) -> String {
    format!("since={}", at.format("%Y-%m-%dT%H%%3A%M%%3A%SZ"))
}

/// Finding 03 #5 and #13: `{{last_checked_iso}}` is the start of the last poll whose changes were
/// all recorded, and reaches the source percent-encoded. A failed poll and a poll that left
/// changes unrecorded (more than `max_runs_per_poll`) keep it, so the next poll asks for the same
/// window again; only `last_checked_at` records that they ran.
#[tokio::test]
async fn the_source_watermark_moves_only_with_recorded_polls() {
    let w = Watching::new(items(&["a", "b"])).await;
    let watcher = w.watcher("watermark", 1).await;
    w.set(
        watcher,
        "query_template_json",
        json!({"method": "GET", "path": "/items?since={{last_checked_iso}}"}),
    )
    .await;
    let worker = w.worker();

    // The seeding poll records everything; before it the watermark is the poll's own start.
    let before = Utc::now();
    w.poll(&worker, watcher).await;
    assert_eq!(w.last_outcome(watcher).await, "baseline_seeded");
    let (seeded, checked) = w.times(watcher).await;
    let seeded = seeded.expect("a recorded poll sets the watermark");
    assert!(seeded >= before - chrono::Duration::seconds(1) && seeded <= checked.unwrap());
    let first = w.last_query();
    assert!(
        first.starts_with("since=") && first.ends_with('Z') && first.contains("%3A"),
        "{first}"
    );

    // A failed poll keeps the watermark.
    w.server.set_status(StatusCode::SERVICE_UNAVAILABLE);
    w.poll(&worker, watcher).await;
    let (kept, failed_check) = w.times(watcher).await;
    assert_eq!(kept, Some(seeded));
    assert!(failed_check > checked);
    assert_eq!(w.last_query(), since(seeded));

    // Three new items, one run allowed: the rest are not recorded, so the watermark holds.
    w.server.set_status(StatusCode::OK);
    w.server.set_body(items(&["a", "b", "c", "d", "e"]));
    w.poll(&worker, watcher).await;
    assert_eq!(w.times(watcher).await.0, Some(seeded));
    assert_eq!(w.last_query(), since(seeded));

    // With room for every change the poll is recorded and the watermark moves to its start.
    sqlx::query(
        "UPDATE workflow_change_watchers SET max_runs_per_poll = 10 \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(w.company())
    .bind(watcher)
    .execute(&w.pool)
    .await
    .unwrap();
    w.poll(&worker, watcher).await;
    assert_eq!(w.last_query(), since(seeded));
    let moved = w.times(watcher).await.0.unwrap();
    assert!(moved > seeded, "{:?}", w.history(watcher).await);

    // The next poll asks from there, and as a recorded poll moves it again.
    w.poll(&worker, watcher).await;
    assert_eq!(w.last_outcome(watcher).await, "no_change");
    assert_eq!(w.last_query(), since(moved));
    let (latest, before_refusal) = w.times(watcher).await;
    assert!(latest.unwrap() > moved);

    // A refused poll keeps it.
    sqlx::query(
        "UPDATE workflow_bindings SET active = false, activated_at = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(w.company())
    .bind(w.binding)
    .execute(&w.pool)
    .await
    .unwrap();
    w.poll(&worker, watcher).await;
    assert_eq!(w.last_outcome(watcher).await, "refused");
    let (kept, refused_check) = w.times(watcher).await;
    assert_eq!(kept, latest);
    assert!(refused_check > before_refusal);
}

/// Finding 03 #11: a worker holds a lease only on the watcher it is fetching. A fetch longer than
/// the lease (kept alive by its heartbeat) leaves the next watcher unclaimed until the next tick,
/// so no lease expires unattended and neither watcher is charged a failure.
#[tokio::test]
async fn a_slow_watcher_never_holds_another_watchers_lease() {
    let w = Watching::new(items(&["a"])).await;
    let first = w.watcher("slow-one", 10).await;
    let second = w.watcher("slow-two", 10).await;
    w.server.set_delay_ms(1_500);
    let worker = w
        .worker()
        .with_lease_duration(Duration::from_secs(1))
        .with_heartbeat_interval(Duration::from_millis(200));

    worker.run_once(&CancellationToken::new()).await.unwrap();
    let state = |id: Uuid| {
        let pool = w.pool.clone();
        let company = w.company();
        async move {
            let row: (i64, bool, i32) = sqlx::query_as(
                "SELECT (SELECT COUNT(*) FROM workflow_change_watch_polls \
                         WHERE company_id = $1 AND watcher_id = $2), \
                        lease_owner_worker_id IS NOT NULL, consecutive_failures \
                 FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
            )
            .bind(company)
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
            row
        }
    };
    let (one, two) = (state(first).await, state(second).await);
    // Exactly one watcher was claimed and polled; the other was never leased.
    let polled = [one, two]
        .iter()
        .filter(|(polls, _, _)| *polls == 1)
        .count();
    assert_eq!(polled, 1, "{one:?} {two:?}");
    assert!(!one.1 && !two.1);

    worker.run_once(&CancellationToken::new()).await.unwrap();
    for id in [first, second] {
        assert_eq!(state(id).await, (1, false, 0));
        assert_eq!(w.last_outcome(id).await, "baseline_seeded");
    }
}

/// Finding 03 #17: a dry run shows a transient failure as a fixed line, never its transport or
/// database text, and the service limits how often a watcher may be dry-run.
#[tokio::test]
async fn dry_runs_hide_transient_detail_and_are_rate_limited() {
    let w = Watching::new(items(&["a"])).await;
    let watcher = ChangeWatcherId::new(w.watcher("dry-run", 10).await);
    let scope = TriggerAuthoringScope {
        company_id: CompanyId::new(w.company()),
        allow_company_wide: true,
        authorized_desk_ids: vec![w.desk],
    };
    let cancel = CancellationToken::new();
    w.server.set_status(StatusCode::BAD_GATEWAY);
    let fetcher = make_fetcher(&w.p, &w.server.origin);
    let failed = dry_run_watcher_with_fetcher(&w.p, &fetcher, &scope, watcher, &cancel)
        .await
        .unwrap_err();
    assert!(
        matches!(&failed, AppError::BadRequest(message) if message == "The upstream could not be reached"),
        "{failed:?}"
    );

    w.server.set_status(StatusCode::OK);
    let services = crate::infra::workflow::WorkflowServices::for_triggers_test(
        w.p.clone(),
        HttpDestinationPolicy::new([w.server.origin.clone()]).unwrap(),
        Arc::new(super::change_watchers_tests::StubMcpClient),
    );
    services
        .dry_run_watcher(&scope, watcher, &cancel)
        .await
        .unwrap();
    let again = services
        .dry_run_watcher(&scope, watcher, &cancel)
        .await
        .unwrap_err();
    assert!(
        matches!(&again, AppError::BadRequest(message) if message.starts_with("Wait a few seconds")),
        "{again:?}"
    );
    assert_eq!(w.server.hits(), 2, "the refused dry run made no request");
}
