//! Database-backed Phase 03 tests (`plan/.archive/07-external-event-triggers/03-diff-gated-change-watchers.md`):
//! - `change_watch_worker_http_baseline_no_change_diff_skipped_removed_and_lru_prune`
//! - `change_watch_worker_per_item_mode_read_only_guard_and_sandbox_pre_fetch_block`
//! - `change_watch_worker_backoff_3_auth_auto_pause_lease_reap_and_competing_claimants`
//! - `change_watch_worker_scripted_mcp_and_integration_connected_app_event`

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::RawQuery;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::adapters::guarded_http::HttpDestinationPolicy;
use crate::adapters::integrations::owner::owner_for_user;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::integration_bindings::PostgresIntegrationBindings;
use crate::adapters::persistence::integrations::PostgresVault;
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher;
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::integrations::{
    AuthorizedInvocation, ExecutionContext, ExecutionGateway, OwnerDiscoveryContext,
    PreparedBusinessCall, ProviderData, VerifiedOwner,
    discovery::PreparedCatalog,
    execute::{AuthenticatedExecution, AuthenticatedTransports},
    grants::GrantWriter,
    management::{AccountRepository, AccountWrite},
    private::{InjectionMethod, TypedInjection},
    renewal::ResolutionResult,
};
use crate::application::ports::channel::ChannelWrite;
use crate::application::services::mcp_client::{McpCallResult, McpClient, McpSession};
use crate::application::transport::WorkerId;
use crate::application::use_cases::integration_binding::{
    BindingKind, IntegrationBindings, ProposeBinding,
};
use crate::application::workflow::change_diff::canonical_json_digest;
use crate::application::workflow::change_watch::{
    BatchedWatchPollCommit, ChangeWatchFetchRequest, ChangeWatchQueue, ChangeWatchSourceFetcher,
    ChangeWatcherFence, ChangeWatcherSettlement,
};
use crate::application::workflow::change_watch_worker::{ChangeWatchTick, ChangeWatchWorker};
use crate::application::workflow::publication::ToolSnapshot;
use crate::application::workflow::registry::ToolContract;
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, ExternalAdmissionOutcome, ExternalTriggerAdmissionRequest,
    TriggerAdmissionService,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::integrations as integration;
use crate::domain::workflow::change_watch::ResolvedWatchQuery;
use crate::domain::workflow::change_watch::WatchPollOutcome;
use crate::domain::workflow::{
    ChangeWatchSourceKind, ChangeWatcherId, CompanyId, TriggerConnectionSlug, TriggerOperationName,
    TypeName, WorkflowTriggerKind,
};
use crate::entities::mcp::{McpDiscoveredTool, McpEndpoint, McpToolName};

pub(super) type Admission = WorkflowService<
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    LifecycleAuthorizer<PostgresPersistence, PostgresPersistence, PostgresPersistence>,
>;

pub(super) fn admission(p: &PostgresPersistence) -> Admission {
    WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
    )
}

#[derive(Clone)]
struct ScriptedHttpState {
    status: Arc<Mutex<StatusCode>>,
    body: Arc<Mutex<Value>>,
    hits: Arc<AtomicUsize>,
    delay_ms: Arc<Mutex<u64>>,
    queries: Arc<Mutex<Vec<String>>>,
}

pub(super) struct ScriptedHttpServer {
    pub(super) origin: String,
    state: ScriptedHttpState,
    _shutdown: CancellationToken,
}

impl ScriptedHttpServer {
    pub(super) async fn start(initial_body: Value) -> Self {
        let state = ScriptedHttpState {
            status: Arc::new(Mutex::new(StatusCode::OK)),
            body: Arc::new(Mutex::new(initial_body)),
            hits: Arc::new(AtomicUsize::new(0)),
            delay_ms: Arc::new(Mutex::new(0)),
            queries: Arc::new(Mutex::new(Vec::new())),
        };
        let app_state = state.clone();
        let app = Router::new().route(
            "/items",
            get(move |RawQuery(query): RawQuery| {
                let st = app_state.clone();
                async move {
                    st.hits.fetch_add(1, Ordering::SeqCst);
                    st.queries.lock().unwrap().push(query.unwrap_or_default());
                    let delay = *st.delay_ms.lock().unwrap();
                    if delay > 0 {
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    let status = *st.status.lock().unwrap();
                    let body = st.body.lock().unwrap().clone();
                    (status, Json(body))
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shutdown = CancellationToken::new();
        let stop = shutdown.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    stop.cancelled().await;
                })
                .await;
        });
        Self {
            origin: format!("http://127.0.0.1:{}", addr.port()),
            state,
            _shutdown: shutdown,
        }
    }

    pub(super) fn set_body(&self, body: Value) {
        *self.state.body.lock().unwrap() = body;
    }

    pub(super) fn set_status(&self, status: StatusCode) {
        *self.state.status.lock().unwrap() = status;
    }

    pub(super) fn set_delay_ms(&self, ms: u64) {
        *self.state.delay_ms.lock().unwrap() = ms;
    }

    pub(super) fn hits(&self) -> usize {
        self.state.hits.load(Ordering::SeqCst)
    }

    /// The raw query string of each request, in order.
    pub(super) fn queries(&self) -> Vec<String> {
        self.state.queries.lock().unwrap().clone()
    }
}

pub(super) struct StubMcpClient;

#[async_trait]
impl crate::application::services::mcp_client::McpClient for StubMcpClient {
    async fn shutdown(&self) -> AppResult<()> {
        Ok(())
    }
    fn validate_endpoint(&self, _endpoint: &crate::entities::mcp::McpEndpoint) -> AppResult<()> {
        Ok(())
    }
    async fn connect(
        &self,
        _endpoint: &crate::entities::mcp::McpEndpoint,
        _token: Option<secrecy::SecretString>,
    ) -> AppResult<Box<dyn crate::application::services::mcp_client::McpSession>> {
        Err(AppError::Internal("unused in HTTP watcher tests".into()))
    }
    async fn connect_prepared(
        &self,
        _endpoint: &crate::entities::mcp::McpEndpoint,
        _token: secrecy::SecretString,
        _work: crate::application::services::mcp_client::McpPreparation,
    ) -> crate::application::services::mcp_client::McpPreparationResult<
        Box<dyn crate::application::services::mcp_client::McpSession>,
    > {
        Err(crate::application::services::mcp_client::McpPreparationFailure::Unavailable)
    }
}

pub(super) async fn channel(fixture: &Fixture, slug: &str) -> Uuid {
    crate::adapters::persistence::test_support::create_channel(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        ChannelWrite {
            name: slug.to_string(),
            slug: slug.to_string(),
            enabled: false,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap()
    .id
}

async fn root_department(pool: &sqlx::PgPool, company: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root LIMIT 1")
        .bind(company)
        .fetch_one(pool)
        .await
        .unwrap()
}

pub(super) async fn seed_http_connection_and_op(
    pool: &sqlx::PgPool,
    company: Uuid,
    slug: &str,
    origin: &str,
    op_name: &str,
    effect: ActionEffect,
    approval_required: bool,
) -> Uuid {
    let unit_id = root_department(pool, company).await;
    let conn_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_http_connections \
         (id, company_id, unit_id, slug, origin, bearer, enabled) \
         VALUES ($1, $2, $3, $4, $5, false, true)",
    )
    .bind(conn_id)
    .bind(company)
    .bind(unit_id)
    .bind(slug)
    .bind(origin)
    .execute(pool)
    .await
    .unwrap();

    let snapshot = ToolSnapshot {
        workflow: None,
        company_id: CompanyId::new(company),
        contract: ToolContract {
            name: TypeName::parse(op_name).unwrap(),
            connection: None,
            input_schema: json!({"type": "object"}),
            output_schema: json!({"type": "object"}),
        },
        policy: ApprovedActionPolicy {
            capability: TypeName::parse("http.request").unwrap(),
            policy_revision: 1,
            effect,
            recovery: ActionRecovery::Reconcile,
        },
    };
    sqlx::query(
        "INSERT INTO workflow_http_operations \
         (company_id, connection_id, name, snapshot, approval_required) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(company)
    .bind(conn_id)
    .bind(op_name)
    .bind(serde_json::to_value(snapshot).unwrap())
    .bind(approval_required)
    .execute(pool)
    .await
    .unwrap();
    conn_id
}

pub(super) struct WatcherSpec<'a> {
    pub(super) company: Uuid,
    pub(super) desk: Option<Uuid>,
    pub(super) binding: Uuid,
    pub(super) slug: &'a str,
    pub(super) connection_slug: &'a str,
    pub(super) operation_name: &'a str,
    pub(super) diff_mode: &'a str,
    pub(super) diff_config: Value,
    pub(super) seed_without_firing: bool,
    pub(super) emit_on_no_change: bool,
    pub(super) max_runs_per_poll: i32,
    pub(super) max_seen_items: i32,
}

pub(super) async fn seed_watcher(pool: &sqlx::PgPool, spec: WatcherSpec<'_>) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, query_template_json, timezone, check_interval_seconds, diff_mode, \
          diff_config, seed_without_firing, emit_on_no_change, max_runs_per_poll, \
          max_seen_items, status, next_check_at) \
         VALUES ($1, $2, $3, $4, $5, 'http_operation', $6, $7, $8, 'UTC', 300, $9, $10, $11, \
                 $12, $13, $14, 'active', clock_timestamp() - interval '1 second')",
    )
    .bind(id)
    .bind(spec.company)
    .bind(spec.desk)
    .bind(spec.binding)
    .bind(spec.slug)
    .bind(spec.connection_slug)
    .bind(spec.operation_name)
    .bind(json!({"method": "GET", "path": "/items?day={{today}}"}))
    .bind(spec.diff_mode)
    .bind(spec.diff_config)
    .bind(spec.seed_without_firing)
    .bind(spec.emit_on_no_change)
    .bind(spec.max_runs_per_poll)
    .bind(spec.max_seen_items)
    .execute(pool)
    .await
    .unwrap();
    id
}

pub(super) async fn make_due_now(pool: &sqlx::PgPool, company: Uuid, watcher: Uuid) {
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(watcher)
    .execute(pool)
    .await
    .unwrap();
}

pub(super) fn make_fetcher(
    p: &PostgresPersistence,
    origin: &str,
) -> Arc<PostgresChangeWatchFetcher> {
    Arc::new(PostgresChangeWatchFetcher::new(
        p.clone(),
        HttpDestinationPolicy::new([origin.to_owned()]).unwrap(),
        Arc::new(StubMcpClient),
        Arc::new(crate::application::integrations::unavailable::UnavailableIntegrations),
    ))
}

#[derive(Clone)]
struct DenySandbox;

#[async_trait]
impl CompanyExecutionPolicy for DenySandbox {
    async fn allows_external_triggers(&self, _company: CompanyId) -> AppResult<bool> {
        Ok(false)
    }
}

#[tokio::test]
async fn change_watch_worker_http_baseline_no_change_diff_skipped_removed_and_lru_prune() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
    let server = ScriptedHttpServer::start(json!({
        "items": [
            {"id": "item-1", "title": "Alpha", "status": "open"},
            {"id": "item-2", "title": "Beta", "status": "open"}
        ]
    }))
    .await;

    let desk = channel(&fixture, "cw-main").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    seed_http_connection_and_op(
        &pool,
        fixture.target.company.as_uuid(),
        "tracker-api",
        &server.origin,
        "list_items",
        ActionEffect::Read,
        false,
    )
    .await;

    let watcher_id = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "watch-issues",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "fingerprint_paths": ["$.title", "$.status"],
                "track_removals": true
            }),
            seed_without_firing: true,
            emit_on_no_change: false,
            max_runs_per_poll: 10,
            max_seen_items: 500,
        },
    )
    .await;

    let worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        make_fetcher(&p, &server.origin),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let stop = CancellationToken::new();

    // Poll 1: Baseline seed (0 workflow runs, 2 `seen` items).
    worker.run_once(&stop).await.unwrap();
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
        .bind(fixture.target.company.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(runs, 0, "baseline seed must admit 0 workflow runs");
    let last_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(last_outcome, "baseline_seeded");

    // Poll 2: Unchanged -> 0 workflow runs, `no_change`.
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    worker.run_once(&stop).await.unwrap();
    let runs2: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
        .bind(fixture.target.company.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(runs2, 0);

    // Mark `item-1` as `skipped` using the shared transactional helper; prove stale digest is refused!
    let item1_digest = canonical_json_digest(&json!({"$.title": "Alpha", "$.status": "open"}), &[]);
    let skip_run = match admission(&p)
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: fixture.target.company,
            actor: fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            trigger: TriggerRef::new(
                fixture.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: binding,
            idempotency_key: IdempotencyKey::parse("cw-skip-seed").unwrap(),
            input: json!({}),
            rerun_of: None,
            history_session: None,
            delivery_policy: DeliveryPolicy::InAppOnly,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(run_id) | AdmissionResult::Replayed(run_id) => run_id,
        other => panic!("expected admitted run for skip test, got {other:?}"),
    };
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        super::change_watchers::mark_item_skipped_on(
            &mut tx,
            fixture.target.company,
            ChangeWatcherId::new(watcher_id),
            "item-1",
            [9u8; 32],
            skip_run,
        )
        .await
        .unwrap(),
        crate::application::workflow::watch_skip::SkipItemOutcome::DigestMismatch,
        "stale digest must NOT overwrite newer seen item"
    );
    assert_eq!(
        super::change_watchers::mark_item_skipped_on(
            &mut tx,
            fixture.target.company,
            ChangeWatcherId::new(watcher_id),
            "item-1",
            item1_digest,
            skip_run,
        )
        .await
        .unwrap(),
        crate::application::workflow::watch_skip::SkipItemOutcome::Skipped
    );
    tx.commit().await.unwrap();

    // Poll 3: `item-1` unchanged (skipped), `item-2` updated, `item-3` & `item-4` added -> 1 run with exact diff!
    server.set_body(json!({
        "items": [
            {"id": "item-1", "title": "Alpha", "status": "open"},
            {"id": "item-2", "title": "Beta UPDATED", "status": "open"},
            {"id": "item-3", "title": "Gamma", "status": "open"},
            {"id": "item-4", "title": "Delta", "status": "open"}
        ]
    }));
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    worker.run_once(&stop).await.unwrap();
    let (poll_outcome, poll_run): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT outcome, admitted_run_id FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(poll_outcome, "changed");
    let run1 = poll_run.expect("changed poll must admit a run");
    let input1: Value =
        sqlx::query_scalar("SELECT input FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(fixture.target.company.as_uuid())
            .bind(run1)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        input1["diff_summary"],
        json!({"added": 2, "updated": 1, "removed": 0})
    );

    // Poll 4: Skipped `item-1` changes content -> re-admits as Updated!
    server.set_body(json!({
        "items": [
            {"id": "item-1", "title": "Alpha CHANGED", "status": "open"},
            {"id": "item-2", "title": "Beta UPDATED", "status": "open"},
            {"id": "item-3", "title": "Gamma", "status": "open"},
            {"id": "item-4", "title": "Delta", "status": "open"}
        ]
    }));
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    worker.run_once(&stop).await.unwrap();
    let run2: Uuid = sqlx::query_scalar(
        "SELECT admitted_run_id FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let input2: Value =
        sqlx::query_scalar("SELECT input FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(fixture.target.company.as_uuid())
            .bind(run2)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        input2["diff_summary"],
        json!({"added": 0, "updated": 1, "removed": 0})
    );
    assert_eq!(input2["updated"][0]["item_key"], "item-1");

    // Poll 5: `item-4` disappears -> emits Removed ONCE and deletes it; Poll 6 -> no_change!
    server.set_body(json!({
        "items": [
            {"id": "item-1", "title": "Alpha CHANGED", "status": "open"},
            {"id": "item-2", "title": "Beta UPDATED", "status": "open"},
            {"id": "item-3", "title": "Gamma", "status": "open"}
        ]
    }));
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    worker.run_once(&stop).await.unwrap();
    let removed_run: Uuid = sqlx::query_scalar(
        "SELECT admitted_run_id FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let input3: Value =
        sqlx::query_scalar("SELECT input FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(fixture.target.company.as_uuid())
            .bind(removed_run)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(input3["removed"], json!(["item-4"]));

    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    worker.run_once(&stop).await.unwrap();
    let after_remove_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        after_remove_outcome, "no_change",
        "removed item must not re-fire on subsequent poll"
    );

    // Poll 7: `emit_on_no_change = true` emits `heartbeat` run cleanly!
    sqlx::query(
        "UPDATE workflow_change_watchers SET emit_on_no_change = true, next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .execute(&pool)
    .await
    .unwrap();
    worker.run_once(&stop).await.unwrap();
    let (hb_outcome, hb_run): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT outcome, admitted_run_id FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(hb_outcome, "heartbeat");
    assert!(hb_run.is_some());

    // Poll 8 (F3, finding 03 #8): LRU pruning caps `watch_seen_items` at `max_seen_items = 500`,
    // which is never below a poll's 500-item page, so a full page prunes only older items and
    // the next poll of the same page reports no change.
    sqlx::query(
        "UPDATE workflow_change_watchers SET emit_on_no_change = false \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .execute(&pool)
    .await
    .unwrap();
    let many_items: Vec<Value> = (0..500)
        .map(|i| json!({"id": format!("bulk-{i:03}"), "title": format!("T{i}"), "status": "open"}))
        .collect();
    server.set_body(json!({"items": many_items}));
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    worker.run_once(&stop).await.unwrap();
    let seen_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        seen_count, 500,
        "LRU pruning keeps max_seen_items=500 rows: the whole current page, older items pruned"
    );
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    worker.run_once(&stop).await.unwrap();
    let repeat_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        repeat_outcome, "no_change",
        "the same page is not re-reported after pruning"
    );
}

#[tokio::test]
async fn change_watch_worker_per_item_mode_read_only_guard_and_sandbox_pre_fetch_block() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
    let server = ScriptedHttpServer::start(json!({
        "items": [
            {"id": "p1", "title": "One"},
            {"id": "p2", "title": "Two"},
            {"id": "p3", "title": "Three"}
        ]
    }))
    .await;

    let desk = channel(&fixture, "cw-peritem").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    seed_http_connection_and_op(
        &pool,
        fixture.target.company.as_uuid(),
        "per-item-api",
        &server.origin,
        "read_items",
        ActionEffect::Read,
        false,
    )
    .await;
    seed_http_connection_and_op(
        &pool,
        fixture.target.company.as_uuid(),
        "write-api",
        &server.origin,
        "mutate_items",
        ActionEffect::Write,
        false,
    )
    .await;

    // 1. PerItem mode with `max_runs_per_poll = 2` on 3 items -> 2 runs (no SourceKey conflict!),
    //    3rd overflow item remains uncommitted and admits on next poll!
    let per_item_watcher = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "watch-per-item",
            connection_slug: "per-item-api",
            operation_name: "read_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "emit_mode": "per_item"
            }),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 2,
            max_seen_items: 500,
        },
    )
    .await;

    let worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        make_fetcher(&p, &server.origin),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let stop = CancellationToken::new();

    worker.run_once(&stop).await.unwrap();
    let runs_after_first: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        runs_after_first, 2,
        "PerItem must cap at max_runs_per_poll=2 without KeyConflict"
    );

    make_due_now(&pool, fixture.target.company.as_uuid(), per_item_watcher).await;
    worker.run_once(&stop).await.unwrap();
    let runs_after_second: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        runs_after_second, 3,
        "3rd overflow item must be admitted on next poll"
    );

    // 2. Read-only guard refuses ActionEffect::Write with ZERO HTTP hits!
    let hits_before_write = server.hits();
    let write_watcher = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "watch-write-denied",
            connection_slug: "write-api",
            operation_name: "mutate_items",
            diff_mode: "whole_snapshot_hash",
            diff_config: json!({}),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 10,
            max_seen_items: 500,
        },
    )
    .await;
    worker.run_once(&stop).await.unwrap();
    assert_eq!(
        server.hits(),
        hits_before_write,
        "write op must make 0 HTTP calls"
    );
    let write_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(write_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(write_outcome, "config_error");

    // 3. Pre-fetch Sandbox wall makes ZERO HTTP calls and records `refused(sandbox_blocked)`.
    let hits_before_sandbox = server.hits();
    make_due_now(&pool, fixture.target.company.as_uuid(), per_item_watcher).await;
    let sandbox_worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        make_fetcher(&p, &server.origin),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    )
    .with_policy(DenySandbox);
    sandbox_worker.run_once(&stop).await.unwrap();
    assert_eq!(
        server.hits(),
        hits_before_sandbox,
        "sandboxed company must make 0 HTTP calls"
    );
    let (sb_outcome, sb_code): (String, Option<String>) = sqlx::query_as(
        "SELECT outcome, refusal_code FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(per_item_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(sb_outcome, "refused");
    assert_eq!(sb_code.as_deref(), Some("sandbox_blocked"));

    // 4. Pre-fetch paused binding check makes ZERO HTTP calls and records `refused(binding_paused)`.
    sqlx::query(
        "UPDATE workflow_bindings SET active = false, activated_at = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(binding.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    make_due_now(&pool, fixture.target.company.as_uuid(), per_item_watcher).await;
    let hits_before_pause = server.hits();
    worker.run_once(&stop).await.unwrap();
    assert_eq!(
        server.hits(),
        hits_before_pause,
        "paused binding must make 0 HTTP calls"
    );
    let pause_code: Option<String> = sqlx::query_scalar(
        "SELECT refusal_code FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(per_item_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pause_code.as_deref(), Some("binding_paused"));
}

#[tokio::test]
async fn change_watch_worker_backoff_3_auth_auto_pause_lease_reap_and_competing_claimants() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
    let server = ScriptedHttpServer::start(json!({"version": 1})).await;

    let desk = channel(&fixture, "cw-resilience").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    seed_http_connection_and_op(
        &pool,
        fixture.target.company.as_uuid(),
        "flaky-api",
        &server.origin,
        "poll_snapshot",
        ActionEffect::Read,
        false,
    )
    .await;

    let watcher_id = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "watch-flaky",
            connection_slug: "flaky-api",
            operation_name: "poll_snapshot",
            diff_mode: "whole_snapshot_hash",
            diff_config: json!({}),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 10,
            max_seen_items: 500,
        },
    )
    .await;

    let fetcher = make_fetcher(&p, &server.origin);
    let worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        fetcher.clone(),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let stop = CancellationToken::new();

    // 1. Upstream 503 enters `error_backoff` and auto-recovers when `backoff_until` passes!
    server.set_status(StatusCode::SERVICE_UNAVAILABLE);
    worker.run_once(&stop).await.unwrap();
    let (st_503, failures_503): (String, i32) = sqlx::query_as(
        "SELECT status, consecutive_failures FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(st_503, "error_backoff");
    assert_eq!(failures_503, 1);

    // S2: Immediate second `run_once` before `backoff_until` expires must return `Idle` with 0 HTTP hits!
    let hits_after_503 = server.hits();
    let immediate_tick = worker.run_once(&stop).await.unwrap();
    assert_eq!(immediate_tick, ChangeWatchTick::Idle);
    assert_eq!(
        server.hits(),
        hits_after_503,
        "backed-off watcher must not re-fetch before backoff_until"
    );

    // 2. Three consecutive 401 auth errors auto-pause the watcher!
    server.set_status(StatusCode::UNAUTHORIZED);
    for attempt in 1..=3 {
        sqlx::query(
            "UPDATE workflow_change_watchers \
             SET backoff_until = CASE WHEN status = 'error_backoff' THEN clock_timestamp() - interval '1 second' ELSE NULL END, \
                 next_check_at = clock_timestamp() - interval '1 second' \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(fixture.target.company.as_uuid())
        .bind(watcher_id)
        .execute(&pool)
        .await
        .unwrap();
        worker.run_once(&stop).await.unwrap();
        let (st, auth_fails, backoff_is_null, lease_is_null): (String, i32, bool, bool) =
            sqlx::query_as(
                "SELECT status, consecutive_auth_failures, backoff_until IS NULL, lease_owner_worker_id IS NULL \
                 FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
            )
            .bind(fixture.target.company.as_uuid())
            .bind(watcher_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(auth_fails, attempt);
        assert!(lease_is_null);
        if attempt < 3 {
            assert_eq!(st, "error_backoff");
            assert!(!backoff_is_null);
        } else {
            assert_eq!(st, "paused", "3rd consecutive 401 must auto-pause watcher");
            assert!(backoff_is_null);
        }
    }

    // 3. Expired watcher lease fencing -> `LeaseLost` (0 runs) + reap enters `error_backoff` + `transient_error`.
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'active', backoff_until = NULL, consecutive_failures = 0, consecutive_auth_failures = 0, \
             next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .execute(&pool)
    .await
    .unwrap();
    let claimed = p
        .claim_due(WorkerId::random(), Duration::from_secs(60), 4)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let lease = claimed[0].lease;
    sqlx::query(
        "UPDATE workflow_change_watchers SET lease_expires_at = clock_timestamp() - interval '5 seconds' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .execute(&pool)
    .await
    .unwrap();

    let svc = TriggerAdmissionService::new(admission(&p), p.clone());
    let poll_id = Uuid::new_v4();
    let outcome = svc
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: fixture.target.company,
            trigger_kind: WorkflowTriggerKind::ChangeWatch,
            trigger_row_id: watcher_id,
            firing_id: poll_id,
            idempotency_key: IdempotencyKey::parse(format!("cw:{}:0", poll_id.simple())).unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"version": 1}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: Some(Box::new(ChangeWatcherFence {
                watcher_id,
                owner_worker_id: lease.owner_worker_id.as_uuid(),
                lease_generation: lease.lease_generation,
                settlement: ChangeWatcherSettlement::BatchedCommit(Box::new(
                    BatchedWatchPollCommit {
                        poll_id,
                        outcome: WatchPollOutcome::Changed,
                        items_fetched: 1,
                        added_count: 1,
                        updated_count: 0,
                        removed_count: 0,
                        snapshot_digest: Some([1u8; 32]),
                        next_cursor: None,
                        source_watermark: chrono::Utc::now(),
                        upsert_items: Vec::new(),
                        touch_keys: Vec::new(),
                        remove_keys: Vec::new(),
                        mark_baseline_seeded: true,
                        next_check_after_secs: 300,
                    },
                )),
            })),
        })
        .await
        .unwrap();
    assert_eq!(outcome, ExternalAdmissionOutcome::LeaseLost);
    let runs_before_race: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(runs_before_race, 0);

    let reaped = p.reap_expired_leases_and_recover_backoff(16).await.unwrap();
    assert!(reaped >= 1);
    let reaped_status: String = sqlx::query_scalar(
        "SELECT status FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reaped_status, "error_backoff");
    // Finding 03 #11 (S4): recovery after a lost lease waits at least the check interval, never
    // the shorter failure backoff alone.
    let (interval, next_wait, backoff_wait): (i32, f64, f64) = sqlx::query_as(
        "SELECT check_interval_seconds, \
                EXTRACT(EPOCH FROM next_check_at - clock_timestamp())::float8, \
                EXTRACT(EPOCH FROM backoff_until - clock_timestamp())::float8 \
         FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        next_wait >= f64::from(interval) - 5.0 && backoff_wait >= f64::from(interval) - 5.0,
        "interval {interval}s, next check in {next_wait}s, backoff {backoff_wait}s"
    );

    // 4. Competing claimants: TWO ChangeWatchWorkers race concurrently on the SAME due watcher ->
    //    EXACTLY 1 upstream HTTP fetch and EXACTLY 1 admitted workflow run!
    server.set_status(StatusCode::OK);
    server.set_body(json!({"version": 42}));
    server.set_delay_ms(40);
    let hits_before_race = server.hits();
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'active', backoff_until = NULL, consecutive_failures = 0, consecutive_auth_failures = 0, \
             next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .execute(&pool)
    .await
    .unwrap();

    let w1 = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        fetcher.clone(),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let w2 = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        fetcher,
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let (r1, r2) = tokio::join!(w1.run_once(&stop), w2.run_once(&stop));
    r1.unwrap();
    r2.unwrap();

    assert_eq!(
        server.hits() - hits_before_race,
        1,
        "two racing ChangeWatchWorkers must execute EXACTLY 1 upstream fetch"
    );
    let runs_after_race: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        runs_after_race, 1,
        "two racing ChangeWatchWorkers must admit EXACTLY 1 workflow run"
    );
}

#[derive(Clone)]
enum ScriptedMcpResponse {
    Ok(Value),
    ToolError,
    AuthError,
    SlowHang,
}

#[derive(Clone)]
struct ScriptedMcpState {
    tool_name: String,
    response: Arc<Mutex<ScriptedMcpResponse>>,
    connects: Arc<AtomicUsize>,
    discovers: Arc<AtomicUsize>,
    calls: Arc<AtomicUsize>,
    closes: Arc<AtomicUsize>,
}

struct ScriptedMcpClient {
    state: ScriptedMcpState,
}

struct ScriptedMcpSession {
    state: ScriptedMcpState,
}

#[async_trait]
impl McpSession for ScriptedMcpSession {
    async fn discover(&self) -> AppResult<Vec<McpDiscoveredTool>> {
        self.state.discovers.fetch_add(1, Ordering::SeqCst);
        Ok(vec![McpDiscoveredTool {
            name: McpToolName::try_from(self.state.tool_name.clone()).unwrap(),
            description: "Read items".into(),
            input_schema: json!({"type": "object"}),
            output_schema: Some(json!({"type": "object"})),
        }])
    }

    async fn call_keyed(
        &self,
        _name: &McpToolName,
        _arguments: Value,
        _idempotency_key: Option<&str>,
    ) -> AppResult<McpCallResult> {
        self.state.calls.fetch_add(1, Ordering::SeqCst);
        let mode = self.state.response.lock().unwrap().clone();
        match mode {
            ScriptedMcpResponse::Ok(val) => Ok(McpCallResult {
                content: vec![],
                structured_content: Some(val),
                is_error: false,
            }),
            ScriptedMcpResponse::ToolError => Ok(McpCallResult {
                content: vec![json!({"type": "text", "text": "upstream tool error"})],
                structured_content: None,
                is_error: true,
            }),
            ScriptedMcpResponse::AuthError => Err(AppError::McpAuthentication),
            ScriptedMcpResponse::SlowHang => {
                tokio::time::sleep(Duration::from_secs(60)).await;
                Ok(McpCallResult {
                    content: vec![],
                    structured_content: Some(json!({"items": []})),
                    is_error: false,
                })
            }
        }
    }

    async fn close(self: Box<Self>) -> AppResult<()> {
        self.state.closes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[async_trait]
impl McpClient for ScriptedMcpClient {
    async fn shutdown(&self) -> AppResult<()> {
        Ok(())
    }

    fn validate_endpoint(&self, _endpoint: &McpEndpoint) -> AppResult<()> {
        Ok(())
    }

    async fn connect(
        &self,
        _endpoint: &McpEndpoint,
        _token: Option<SecretString>,
    ) -> AppResult<Box<dyn McpSession>> {
        self.state.connects.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(ScriptedMcpSession {
            state: self.state.clone(),
        }))
    }

    async fn connect_prepared(
        &self,
        _endpoint: &McpEndpoint,
        _token: SecretString,
        _work: crate::application::services::mcp_client::McpPreparation,
    ) -> crate::application::services::mcp_client::McpPreparationResult<Box<dyn McpSession>> {
        self.state.connects.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(ScriptedMcpSession {
            state: self.state.clone(),
        }))
    }
}

async fn seed_mcp_connection_and_op(
    pool: &sqlx::PgPool,
    company: Uuid,
    slug: &str,
    endpoint_url: &str,
    tool_name: &str,
) -> Uuid {
    let unit_id = root_department(pool, company).await;
    let conn_id = Uuid::new_v4();
    let discovery = serde_json::to_value(vec![McpDiscoveredTool {
        name: McpToolName::try_from(tool_name.to_owned()).unwrap(),
        description: "Read items".into(),
        input_schema: json!({"type": "object"}),
        output_schema: Some(json!({"type": "object"})),
    }])
    .unwrap();
    sqlx::query(
        "INSERT INTO company_mcp_connections \
         (id, company_id, unit_id, slug, endpoint_url, enabled, auth_type, discovery_json) \
         VALUES ($1, $2, $3, $4, $5, true, 'none', $6)",
    )
    .bind(conn_id)
    .bind(company)
    .bind(unit_id)
    .bind(slug)
    .bind(endpoint_url)
    .bind(discovery)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO company_mcp_tool_grants (company_id, connection_id, tool_name) \
         VALUES ($1, $2, $3)",
    )
    .bind(company)
    .bind(conn_id)
    .bind(tool_name)
    .execute(pool)
    .await
    .unwrap();

    let snapshot = ToolSnapshot {
        workflow: None,
        company_id: CompanyId::new(company),
        contract: ToolContract {
            name: TypeName::parse(tool_name).unwrap(),
            connection: None,
            input_schema: json!({"type": "object"}),
            output_schema: json!({"type": "object"}),
        },
        policy: ApprovedActionPolicy {
            capability: TypeName::parse("mcp.call").unwrap(),
            policy_revision: 1,
            effect: ActionEffect::Read,
            recovery: ActionRecovery::Reconcile,
        },
    };
    sqlx::query(
        "INSERT INTO workflow_mcp_operations \
         (company_id, connection_id, name, snapshot, approval_required, version) \
         VALUES ($1, $2, $3, $4, false, $5)",
    )
    .bind(company)
    .bind(conn_id)
    .bind(tool_name)
    .bind(serde_json::to_value(snapshot).unwrap())
    .bind(Uuid::new_v4())
    .execute(pool)
    .await
    .unwrap();
    conn_id
}

struct ScriptedIntegrationTransport {
    expected_secret: String,
    calls: Arc<AtomicUsize>,
    body: Arc<Mutex<Value>>,
}

struct ScriptedIntegrationCall {
    calls: Arc<AtomicUsize>,
    body: Value,
}

#[async_trait]
impl PreparedBusinessCall for ScriptedIntegrationCall {
    async fn call(&self) -> integration::IntegrationResult<ProviderData> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ProviderData::from_redacted(json!({
            "status": 200,
            "headers": {},
            "body": self.body
        }))
    }

    async fn close(&self) -> integration::IntegrationResult<()> {
        Ok(())
    }
}

#[async_trait]
impl AuthenticatedTransports for ScriptedIntegrationTransport {
    fn mcp_destination(
        &self,
        _: &integration::authority::ApprovedDestination,
    ) -> integration::IntegrationResult<()> {
        Err(integration::IntegrationError::Denied)
    }

    async fn discover_mcp(
        &self,
        _: &OwnerDiscoveryContext,
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn PreparedCatalog>> {
        Err(integration::IntegrationError::Denied.into())
    }

    async fn verify_google_spreadsheets(
        &self,
        _: &integration::authority::ApprovedDestination,
        _: &[integration::SpreadsheetId],
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Vec<integration::VerifiedSpreadsheet>> {
        Err(integration::IntegrationError::Denied.into())
    }

    fn http_url(&self, i: &AuthorizedInvocation) -> integration::IntegrationResult<url::Url> {
        let origin = crate::application::workflow::http::HttpOrigin::parse(
            i.authorization.destination.as_str(),
        )
        .map_err(|_| integration::IntegrationError::Invalid)?;
        let req = crate::application::workflow::http::HttpRequest::parse(i.arguments.value())
            .map_err(|_| integration::IntegrationError::Invalid)?;
        crate::adapters::guarded_http::request_url(&origin, &req)
            .map_err(|_| integration::IntegrationError::Invalid)
    }

    async fn prepare_http(
        &self,
        _invocation: &AuthorizedInvocation,
        _context: &ExecutionContext,
        injection: TypedInjection,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        assert_eq!(injection.value.expose_secret(), self.expected_secret);
        assert!(matches!(injection.method, InjectionMethod::Bearer));
        Ok(Box::new(ScriptedIntegrationCall {
            calls: Arc::clone(&self.calls),
            body: self.body.lock().unwrap().clone(),
        }))
    }

    async fn prepare_mcp(
        &self,
        _: &AuthorizedInvocation,
        _: &ExecutionContext,
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        Err(integration::IntegrationError::Denied.into())
    }
}

#[tokio::test]
async fn change_watch_worker_scripted_mcp_and_integration_connected_app_event() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
    let desk = channel(&fixture, "cw-mcp-intg").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;

    // -------------------------------------------------------------------------
    // Part A (F1 & F2): Scripted McpTool (connect -> discover -> call -> close)
    // -------------------------------------------------------------------------
    let mcp_state = ScriptedMcpState {
        tool_name: "list_tickets".into(),
        response: Arc::new(Mutex::new(ScriptedMcpResponse::Ok(json!({
            "items": [{"id": "T-1", "title": "Initial"}]
        })))),
        connects: Arc::new(AtomicUsize::new(0)),
        discovers: Arc::new(AtomicUsize::new(0)),
        calls: Arc::new(AtomicUsize::new(0)),
        closes: Arc::new(AtomicUsize::new(0)),
    };
    let mcp_client: Arc<dyn McpClient> = Arc::new(ScriptedMcpClient {
        state: mcp_state.clone(),
    });
    seed_mcp_connection_and_op(
        &pool,
        fixture.target.company.as_uuid(),
        "jira-mcp",
        "https://mcp.jira.example.test/rpc",
        "list_tickets",
    )
    .await;

    let mcp_watcher = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, query_template_json, check_interval_seconds, timezone, diff_mode, \
          diff_config, seed_without_firing, emit_on_no_change, max_runs_per_poll, \
          max_seen_items, retention_days, status, next_check_at) \
         VALUES ($1, $2, $3, $4, 'mcp-tickets', 'mcp_tool', 'jira-mcp', 'list_tickets', \
                 '{}'::jsonb, 300, 'UTC', 'item_collection', $5, true, false, 10, 500, 30, \
                 'active', clock_timestamp() - interval '1 second')",
    )
    .bind(mcp_watcher)
    .bind(fixture.target.company.as_uuid())
    .bind(desk)
    .bind(binding.as_uuid())
    .bind(json!({"items_path": "$.items", "item_id_path": "$.id"}))
    .execute(&pool)
    .await
    .unwrap();

    // -------------------------------------------------------------------------
    // Part B (F1): Real Integration-backed ConnectedAppEvent via PostgresVault +
    // ExecutionGateway + WatcherDispatchAuthority::check!
    // -------------------------------------------------------------------------
    let server = ScriptedHttpServer::start(json!({
        "items": [{"id": "CRM-1", "stage": "new"}]
    }))
    .await;
    let http_policy = HttpDestinationPolicy::new([server.origin.clone()]).unwrap();

    let vault = PostgresVault::new(p.clone());
    let intg_calls = Arc::new(AtomicUsize::new(0));
    let intg_transport = Arc::new(ScriptedIntegrationTransport {
        expected_secret: "vault-crm-secret-token".into(),
        calls: Arc::clone(&intg_calls),
        body: Arc::new(Mutex::new(json!({
            "items": [{"id": "CRM-1", "stage": "new"}]
        }))),
    });
    let gateway: Arc<dyn ExecutionGateway> = Arc::new(AuthenticatedExecution {
        registry: vault.registry.clone(),
        credentials: Arc::new(vault.clone()),
        transports: intg_transport,
    });

    let fetcher = Arc::new(PostgresChangeWatchFetcher::new(
        p.clone(),
        http_policy,
        mcp_client,
        gateway,
    ));
    let worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        fetcher.clone(),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let stop = CancellationToken::new();

    // A1: First MCP poll seeds baseline (0 runs) and calls connect/discover/call/close.
    worker.run_once(&stop).await.unwrap();
    assert_eq!(mcp_state.connects.load(Ordering::SeqCst), 1);
    assert_eq!(mcp_state.discovers.load(Ordering::SeqCst), 1);
    assert_eq!(mcp_state.calls.load(Ordering::SeqCst), 1);
    assert_eq!(mcp_state.closes.load(Ordering::SeqCst), 1);

    // A2: Second MCP poll with new ticket admits 1 run and closes session!
    *mcp_state.response.lock().unwrap() = ScriptedMcpResponse::Ok(json!({
        "items": [
            {"id": "T-1", "title": "Initial"},
            {"id": "T-2", "title": "Escalated"}
        ]
    }));
    make_due_now(&pool, fixture.target.company.as_uuid(), mcp_watcher).await;
    worker.run_once(&stop).await.unwrap();
    assert_eq!(mcp_state.closes.load(Ordering::SeqCst), 2);
    let mcp_runs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(mcp_runs, 1);

    // A3: MCP isError=true -> transient_error backoff AND session.close() called!
    *mcp_state.response.lock().unwrap() = ScriptedMcpResponse::ToolError;
    make_due_now(&pool, fixture.target.company.as_uuid(), mcp_watcher).await;
    worker.run_once(&stop).await.unwrap();
    assert_eq!(mcp_state.closes.load(Ordering::SeqCst), 3);
    let err_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(mcp_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(err_outcome, "transient_error");

    // A4: MCP McpAuthentication -> auth_error AND session.close() called!
    *mcp_state.response.lock().unwrap() = ScriptedMcpResponse::AuthError;
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'active', backoff_until = NULL, next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(mcp_watcher)
    .execute(&pool)
    .await
    .unwrap();
    worker.run_once(&stop).await.unwrap();
    assert_eq!(mcp_state.closes.load(Ordering::SeqCst), 4);
    let auth_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(mcp_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(auth_outcome, "auth_error");

    // A5 (F2): Cancellation mid-call MUST still run session.close().await!
    *mcp_state.response.lock().unwrap() = ScriptedMcpResponse::SlowHang;
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'active', backoff_until = NULL, next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(mcp_watcher)
    .execute(&pool)
    .await
    .unwrap();
    let claimed = p
        .claim_due(WorkerId::random(), Duration::from_secs(60), 4)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let mcp_cancel = CancellationToken::new();
    let cancel_trigger = mcp_cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_trigger.cancel();
    });
    let cancelled_res = fetcher
        .fetch(
            &ChangeWatchFetchRequest {
                company_id: fixture.target.company,
                watcher_id: ChangeWatcherId::new(mcp_watcher),
                channel_id: Some(desk),
                run_as: fixture.target.actor,
                lease: claimed[0].lease,
                source_kind: ChangeWatchSourceKind::McpTool,
                connection_slug: TriggerConnectionSlug::parse("jira-mcp").unwrap(),
                operation_name: TriggerOperationName::parse("list_tickets").unwrap(),
                resolved_query: ResolvedWatchQuery {
                    values: json!({}),
                    raw_request: json!({}),
                },
            },
            &mcp_cancel,
        )
        .await;
    assert!(matches!(
        cancelled_res,
        Err(crate::application::workflow::change_watch::ChangeWatchFetchError::Cancelled)
    ));
    assert_eq!(
        mcp_state.closes.load(Ordering::SeqCst),
        5,
        "cancelled MCP fetch must still await session.close()"
    );
    // Pause MCP watcher so only ConnectedAppEvent watchers run in Part B.
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'paused', lease_owner_worker_id = NULL, lease_generation = NULL, lease_expires_at = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(mcp_watcher)
    .execute(&pool)
    .await
    .unwrap();

    // B1: ConnectedAppEvent on a non-integration HTTP connection is refused (config_error, 0 hits).
    seed_http_connection_and_op(
        &pool,
        fixture.target.company.as_uuid(),
        "plain-http",
        &server.origin,
        "list_crm",
        ActionEffect::Read,
        false,
    )
    .await;
    let bad_app_watcher = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, query_template_json, check_interval_seconds, timezone, diff_mode, \
          diff_config, seed_without_firing, emit_on_no_change, max_runs_per_poll, \
          max_seen_items, retention_days, status, next_check_at) \
         VALUES ($1, $2, $3, $4, 'bad-app-event', 'connected_app_event', 'plain-http', 'list_crm', \
                 '{\"method\":\"GET\",\"path\":\"/items\"}'::jsonb, 300, 'UTC', 'item_collection', $5, \
                 false, false, 10, 500, 30, 'active', clock_timestamp() - interval '1 second')",
    )
    .bind(bad_app_watcher)
    .bind(fixture.target.company.as_uuid())
    .bind(desk)
    .bind(binding.as_uuid())
    .bind(json!({"items_path": "$.items", "item_id_path": "$.id"}))
    .execute(&pool)
    .await
    .unwrap();

    worker.run_once(&stop).await.unwrap();
    assert_eq!(
        server.hits(),
        0,
        "non-integration ConnectedAppEvent must make 0 HTTP hits"
    );
    let bad_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(bad_app_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(bad_outcome, "config_error");

    // B2: Real integration-backed HTTP connection bound via PostgresVault + PostgresIntegrationBindings!
    let intg_conn_id = seed_http_connection_and_op(
        &pool,
        fixture.target.company.as_uuid(),
        "crm-connected",
        "https://crm.example.test",
        "list_crm",
        ActionEffect::Read,
        false,
    )
    .await;
    let account = vault
        .create(
            &owner_for_user(fixture.target.actor.user_id()),
            AccountWrite {
                key: integration::AccountKey::parse("crm-vault-key").unwrap(),
                provider: integration::ProviderId::parse("static-bearer").unwrap(),
                config: integration::AuthConfigId::parse("static-bearer").unwrap(),
                method: integration::AuthMethod::StaticSecret,
                schema: integration::CredentialSchema::parse("static-v1").unwrap(),
                identity: None,
                metadata: integration::AccountMetadata::new("CRM Vault".into(), None).unwrap(),
                payload: SecretString::from("vault-crm-secret-token"),
            },
        )
        .await
        .unwrap();
    let host_bindings = PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    };
    let proposal = host_bindings
        .propose(
            fixture.target.actor.user_id(),
            ProposeBinding {
                company: fixture.target.company.as_uuid(),
                connection: intg_conn_id,
                kind: BindingKind::Http,
                app: integration::AppId::parse("static-bearer").unwrap(),
                expected_revision: 1,
            },
        )
        .await
        .unwrap();
    let grant = host_bindings
        .confirm(
            VerifiedOwner::from_verified_client(account.owner.clone()),
            proposal.id,
            account.id,
            account.authorization_revision,
        )
        .await
        .unwrap();

    let app_watcher = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, query_template_json, check_interval_seconds, timezone, diff_mode, \
          diff_config, seed_without_firing, emit_on_no_change, max_runs_per_poll, \
          max_seen_items, retention_days, status, next_check_at) \
         VALUES ($1, $2, $3, $4, 'crm-app-event', 'connected_app_event', 'crm-connected', 'list_crm', \
                 '{\"method\":\"GET\",\"path\":\"/items\"}'::jsonb, 300, 'UTC', 'item_collection', $5, \
                 false, false, 10, 500, 30, 'active', clock_timestamp() - interval '1 second')",
    )
    .bind(app_watcher)
    .bind(fixture.target.company.as_uuid())
    .bind(desk)
    .bind(binding.as_uuid())
    .bind(json!({"items_path": "$.items", "item_id_path": "$.id"}))
    .execute(&pool)
    .await
    .unwrap();

    worker.run_once(&stop).await.unwrap();
    assert_eq!(
        intg_calls.load(Ordering::SeqCst),
        1,
        "ConnectedAppEvent must execute 1 vault-authenticated poll through WatcherDispatchAuthority::check"
    );
    let app_outcome: String = sqlx::query_scalar(
        "SELECT outcome FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(app_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(app_outcome, "changed");

    // B3: Revoking the vault grant fails closed with 0 additional integration calls!
    vault
        .revoke(&grant.owner, grant.id, grant.revision)
        .await
        .unwrap();
    make_due_now(&pool, fixture.target.company.as_uuid(), app_watcher).await;
    worker.run_once(&stop).await.unwrap();
    assert_eq!(
        intg_calls.load(Ordering::SeqCst),
        1,
        "revoked vault grant must make 0 upstream calls"
    );
}
