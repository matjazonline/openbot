//! Database-backed E2E, concurrency, lease-fence, and schema-constraint tests for
//! `watch.skip_item` and change-watcher item skipping (`plan/fix-connections/03-change-watcher-skip-items.md`, `FXC-P03`).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::change_watchers_tests::{
    ScriptedHttpServer, WatcherSpec, admission, channel, make_due_now, make_fetcher,
    seed_http_connection_and_op, seed_watcher,
};
use super::*;
use crate::adapters::http::pages::{WatcherDetailProps, watcher_detail_pane};
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::workflow::child_publication::ChildPublicationDirectory;
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish};
use crate::adapters::workflow_source::WorkflowSourceDecoder;
use crate::application::agent::ActionEffect;
use crate::application::transport::WorkerId;
use crate::application::workflow::change_diff::{canonical_json_digest, format_content_digest};
use crate::application::workflow::change_watch::{
    BatchedWatchPollCommit, ChangeWatchQueue, ChangeWatcherLease,
};
use crate::application::workflow::change_watch_worker::ChangeWatchWorker;
use crate::application::workflow::lease::{LeasePolicy, WorkflowLeases, WorkflowWorkerId};
use crate::application::workflow::polling::{PollPolicy, WorkflowPolling};
use crate::application::workflow::triggers_admin::{
    CreateWebhookTriggerInput, ExternalTriggersAdminStore, TriggerAuthoringScope,
};
use crate::application::workflow::watch_skip::{
    WatchSkipError, WatchSkipRuntime, WorkflowWatchSkip,
};
use crate::application::workflow::worker::{WorkDisposition, WorkflowWorker};
use crate::domain::entities::company::Company;
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::entities::value_objects::CompanySlug;
use crate::domain::workflow::change_watch::{WatchPollOutcome, WatchSeenItemStatus};
use crate::domain::workflow::{
    ChangeWatchPollId, ChangeWatcherId, TriggerSlug, WebhookDeliveryId, WebhookVerifierKind,
};

fn per_item_skip_workflow(skip_key: &str) -> String {
    let wf = Uuid::new_v4();
    json!({
        "format_version": 1,
        "workflow_id": wf.to_string(),
        "input_schema": {
            "type": "object",
            "required": ["watcher_slug", "change_kind", "item_key", "content_digest"],
            "properties": {
                "watcher_slug": {"type": "string"},
                "change_kind": {"type": "string"},
                "item_key": {"type": "string"},
                "content_digest": {"type": "string"},
                "item": true
            }
        },
        "parameter_schema": true,
        "output_schema": true,
        "resources": [],
        "entry": "decide",
        "steps": {
            "decide": {
                "type": "decision.rule",
                "with": {
                    "data": {"ref": "/input/item_key"},
                    "data_schema": {"literal": {"type": "string"}}
                },
                "rule": {
                    "cases": [{
                        "when": {"eq": [{"ref": "/input/item_key"}, {"literal": skip_key}]},
                        "choice": "skip"
                    }],
                    "default": "keep"
                },
                "routes": {"choices": {"skip": "do_skip", "keep": "keep_done"}}
            },
            "do_skip": {
                "type": "watch.skip_item",
                "with": {
                    "item_key": {"ref": "/input/item_key"},
                    "content_digest": {"ref": "/input/content_digest"}
                },
                "routes": {"success": "$end"}
            },
            "keep_done": {
                "type": "data.map",
                "with": {
                    "value": {"object": {"kept": {"ref": "/input/item_key"}}},
                    "output_schema": {"literal": true}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 20, "max_context_bytes": 65536}
    })
    .to_string()
}

fn direct_skip_workflow(
    wf_id: Uuid,
    input_schema: Value,
    item_key_binding: Value,
    digest_binding: Value,
) -> String {
    json!({
        "format_version": 1,
        "workflow_id": wf_id.to_string(),
        "input_schema": input_schema,
        "parameter_schema": true,
        "output_schema": true,
        "resources": [],
        "entry": "skip",
        "steps": {
            "skip": {
                "type": "watch.skip_item",
                "with": {
                    "item_key": item_key_binding,
                    "content_digest": digest_binding
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 20, "max_context_bytes": 65536}
    })
    .to_string()
}

fn batched_parent_calling_child_workflow(child_wf: Uuid, child_ver: Uuid) -> String {
    let wf = Uuid::new_v4();
    json!({
        "format_version": 1,
        "workflow_id": wf.to_string(),
        "input_schema": true,
        "parameter_schema": true,
        "output_schema": true,
        "resources": [],
        "entry": "call_child",
        "steps": {
            "call_child": {
                "type": "workflow.call",
                "child_workflow_id": child_wf.to_string(),
                "child_version_id": child_ver.to_string(),
                "with": {
                    "input": {
                        "object": {
                            "item_key": {
                                "default": {
                                    "ref": "/input/added/0/item_key",
                                    "value": {"literal": "missing"}
                                }
                            },
                            "content_digest": {
                                "default": {
                                    "ref": "/input/added/0/content_digest",
                                    "value": {"literal": format!("sha256:{}", "0".repeat(64))}
                                }
                            }
                        }
                    }
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 20, "max_context_bytes": 65536}
    })
    .to_string()
}

struct EmptyPublication;

#[async_trait]
impl PublicationDirectory for EmptyPublication {
    async fn capture(
        &self,
        _: WorkflowActor,
        _: &CompanyWorkflowDraft,
    ) -> AppResult<PublicationDependencies> {
        Ok(PublicationDependencies {
            snapshots: DependencySnapshots::default(),
            children: vec![],
            selections: Default::default(),
        })
    }
}

async fn publish_with_children(
    p: &PostgresPersistence,
    company: Uuid,
    actor: Uuid,
    source: String,
) -> VersionId {
    let wf_id = WorkflowId::new(
        Uuid::parse_str(
            serde_json::from_str::<Value>(&source).unwrap()["workflow_id"]
                .as_str()
                .unwrap(),
        )
        .unwrap(),
    );
    let target = DefinitionTarget {
        company: CompanyId::new(company),
        workflow: wf_id,
        actor: WorkflowActor::authenticated(actor).unwrap(),
    };
    let service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        ChildPublicationDirectory {
            persistence: p.clone(),
            inner: EmptyPublication,
        },
    );
    service
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Watch skip test workflow".into(),
                description: "Tests watch.skip_item".into(),
                source,
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    service
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(1).unwrap(),
            version,
            key: IdempotencyKey::parse(format!("publish-{}", wf_id.as_uuid().simple())).unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    version
}

async fn drive_worker_until_idle(p: &PostgresPersistence) {
    let handler = WatchSkipRuntime::new(p.clone());
    let worker = WorkflowWorker {
        port: p,
        handler: &handler,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(10)).unwrap(),
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = CancellationToken::new();
    for _ in 0..64 {
        let page = p.poll_work(None, 16).await.unwrap();
        if page.candidates.is_empty() {
            break;
        }
        let mut progressed = false;
        for candidate in page.candidates {
            match worker.process(candidate, &shutdown).await.unwrap() {
                WorkDisposition::Done => progressed = true,
                WorkDisposition::Deferred => {}
                WorkDisposition::Unsupported => panic!("unexpected unsupported workflow step"),
            }
        }
        if !progressed {
            break;
        }
    }
}

async fn run_state_and_failure_code(
    pool: &sqlx::PgPool,
    company: Uuid,
    run: Uuid,
) -> (String, Option<String>) {
    sqlx::query_as(
        "SELECT r.state, a.workflow_failure_code \
         FROM workflow_runs AS r \
         JOIN workflow_executions AS e ON e.company_id = r.company_id AND e.run_id = r.id \
         JOIN background_tasks AS t ON t.company_id = e.company_id AND t.workflow_execution_id = e.id \
         JOIN task_attempts AS a ON a.task_id = t.id \
         WHERE r.company_id = $1 AND r.id = $2 \
         ORDER BY e.activation DESC, a.attempt_number DESC LIMIT 1",
    )
    .bind(company)
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn run_state_and_output(pool: &sqlx::PgPool, company: Uuid, run: Uuid) -> (String, Value) {
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(company)
            .bind(run)
            .fetch_one(pool)
            .await
            .unwrap();
    let output: Option<Value> = sqlx::query_scalar(
        "SELECT committed_output FROM workflow_executions \
         WHERE company_id = $1 AND run_id = $2 \
         ORDER BY activation DESC LIMIT 1",
    )
    .bind(company)
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap();
    (state, output.unwrap_or(Value::Null))
}

#[tokio::test]
async fn watch_skip_item_per_item_e2e_digest_change_reset_and_inspector() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
    let server = ScriptedHttpServer::start(json!({
        "items": [
            {"id": "ISS-SKIP", "title": "Noise ticket", "status": "open"},
            {"id": "ISS-KEEP", "title": "Real work", "status": "open"}
        ]
    }))
    .await;

    let desk = channel(&fixture, "cw-skip-e2e").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        per_item_skip_workflow("ISS-SKIP"),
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
            slug: "watch-per-item-skip",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "fingerprint_paths": ["$.title", "$.status"],
                "emit_mode": "per_item",
                "track_removals": true
            }),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 10,
            max_seen_items: 500,
        },
    )
    .await;

    let watch_worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        make_fetcher(&p, &server.origin),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let stop = CancellationToken::new();

    // Poll 1: admits 2 PerItem runs, each carrying `content_digest: "sha256:..."`.
    watch_worker.run_once(&stop).await.unwrap();
    let admitted_runs: Vec<(Uuid, Value)> = sqlx::query_as(
        "SELECT id, input FROM workflow_runs WHERE company_id = $1 ORDER BY created_at ASC",
    )
    .bind(fixture.target.company.as_uuid())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(admitted_runs.len(), 2);
    let skip_run_id = admitted_runs
        .iter()
        .find(|(_, input)| input["item_key"] == "ISS-SKIP")
        .map(|(id, input)| {
            let digest = input["content_digest"]
                .as_str()
                .expect("PerItem added input must carry content_digest");
            assert!(digest.starts_with("sha256:") && digest.len() == 71);
            *id
        })
        .expect("ISS-SKIP run");

    // Drive workflow worker: ISS-SKIP executes `watch.skip_item`, ISS-KEEP finishes normally.
    drive_worker_until_idle(&p).await;
    let (skip_state, skip_output) =
        run_state_and_output(&pool, fixture.target.company.as_uuid(), skip_run_id).await;
    assert_eq!(skip_state, "succeeded");
    assert_eq!(skip_output["skipped"], json!(true));
    assert_eq!(skip_output["item_key"], json!("ISS-SKIP"));

    let (status, skipped_by, recheck): (String, Option<Uuid>, bool) = sqlx::query_as(
        "SELECT status, skipped_by_run_id, recheck_pending FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'ISS-SKIP'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (status.as_str(), skipped_by, recheck),
        ("skipped", Some(skip_run_id), false)
    );

    // Poll 2: unchanged -> `no_change`, 0 new runs, `skipped_by_run_id` preserved!
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    watch_worker.run_once(&stop).await.unwrap();
    let run_count_after_poll2: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(run_count_after_poll2, 2);

    // Inspector UI lists `skipped_by_run_id` and renders link to the run.
    let scope = TriggerAuthoringScope {
        company_id: fixture.target.company,
        allow_company_wide: true,
        authorized_desk_ids: vec![desk],
    };
    let watcher_view = p
        .get_watcher(&scope, ChangeWatcherId::new(watcher_id))
        .await
        .unwrap()
        .unwrap();
    let seen_rows = p
        .list_watcher_seen_items(&scope, ChangeWatcherId::new(watcher_id), 50)
        .await
        .unwrap();
    let skipped_row = seen_rows
        .iter()
        .find(|row| row.item_key == "ISS-SKIP")
        .unwrap();
    assert_eq!(skipped_row.status, WatchSeenItemStatus::Skipped);
    assert_eq!(skipped_row.skipped_by_run_id, Some(skip_run_id));

    let company_entity = Company {
        kind: crate::entities::company::CompanyKind::Production,
        source_company_id: None,
        sandbox_display: None,
        id: fixture.target.company.as_uuid(),
        user_id: fixture.target.actor.user_id(),
        name: "Acme".into(),
        slug: CompanySlug::new("acme"),
        channel_defaults: Default::default(),
        allow_agent_procedures: false,
        avatar_url: None,
        created_at: chrono::Utc::now(),
    };
    let html = watcher_detail_pane(&WatcherDetailProps {
        company: &company_entity,
        watcher: &watcher_view,
        polls: &[],
        seen_items: &seen_rows,
        notice: None,
        error: None,
    });
    assert!(html.contains(&format!(
        "/ui/workflow-runs?company_id={}&amp;run_id={skip_run_id}",
        company_entity.id
    )));

    // Reset skipped clears `skipped_by_run_id`, sets `status = 'seen'` + `recheck_pending = true`,
    // and the VERY NEXT poll (same upstream payload!) reports ISS-SKIP again!
    let reset_count = p
        .reset_watcher_skipped_items(&scope, ChangeWatcherId::new(watcher_id), Some("ISS-SKIP"))
        .await
        .unwrap();
    assert_eq!(reset_count, 1);
    let (status_after_reset, skipped_after_reset, recheck_after_reset): (
        String,
        Option<Uuid>,
        bool,
    ) = sqlx::query_as(
        "SELECT status, skipped_by_run_id, recheck_pending FROM watch_seen_items \
             WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'ISS-SKIP'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (
            status_after_reset.as_str(),
            skipped_after_reset,
            recheck_after_reset
        ),
        ("seen", None, true)
    );

    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    watch_worker.run_once(&stop).await.unwrap();
    let run_count_after_reset_poll: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        run_count_after_reset_poll, 3,
        "Reset skipped must make the next poll report ISS-SKIP again"
    );
    let (status_re_reported, recheck_cleared): (String, bool) = sqlx::query_as(
        "SELECT status, recheck_pending FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'ISS-SKIP'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (status_re_reported.as_str(), recheck_cleared),
        ("reported", false)
    );

    // Re-skip via the newly admitted run, then mutate ISS-SKIP upstream -> next poll fires again
    // and clears `skipped_by_run_id`!
    drive_worker_until_idle(&p).await;
    let status_reskipped: String = sqlx::query_scalar(
        "SELECT status FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'ISS-SKIP'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status_reskipped, "skipped");

    server.set_body(json!({
        "items": [
            {"id": "ISS-SKIP", "title": "Now urgent!", "status": "open"},
            {"id": "ISS-KEEP", "title": "Real work", "status": "open"}
        ]
    }));
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    watch_worker.run_once(&stop).await.unwrap();
    let (status_changed, skipped_cleared): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, skipped_by_run_id FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'ISS-SKIP'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (status_changed.as_str(), skipped_cleared),
        ("reported", None)
    );
    let run_count_after_change: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(run_count_after_change, 4);
}

#[tokio::test]
async fn watch_skip_item_batched_child_run_mismatch_missing_and_fencing() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
    let server = ScriptedHttpServer::start(json!({
        "items": [
            {"id": "B-1", "title": "Skip via child", "status": "open"},
            {"id": "B-2", "title": "Untouched sibling", "status": "open"}
        ]
    }))
    .await;

    let desk = channel(&fixture, "cw-skip-batched").await;
    let child_wf = Uuid::new_v4();
    let item_and_digest_schema = json!({
        "type": "object",
        "required": ["item_key", "content_digest"],
        "properties": {
            "item_key": {"type": "string"},
            "content_digest": {"type": "string"}
        }
    });
    let child_ver = publish_with_children(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        direct_skip_workflow(
            child_wf,
            item_and_digest_schema.clone(),
            json!({"ref": "/input/item_key"}),
            json!({"ref": "/input/content_digest"}),
        ),
    )
    .await;
    let parent_ver = publish_with_children(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        batched_parent_calling_child_workflow(child_wf, child_ver.as_uuid()),
    )
    .await;
    let parent_binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        parent_ver,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    let direct_binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        child_ver,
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

    // Watcher A (Batched): parent calls child workflow which runs `watch.skip_item` on added[0].
    let watcher_a = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: parent_binding.as_uuid(),
            slug: "watch-batched-a",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "fingerprint_paths": ["$.title", "$.status"],
                "emit_mode": "batched"
            }),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 10,
            max_seen_items: 500,
        },
    )
    .await;

    // Watcher B: separate watcher holding the exact same `B-1` key and digest (cross-watcher fence!).
    let watcher_b = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: direct_binding.as_uuid(),
            slug: "watch-other-b",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "fingerprint_paths": ["$.title", "$.status"],
                "emit_mode": "per_item"
            }),
            seed_without_firing: true,
            emit_on_no_change: false,
            max_runs_per_poll: 10,
            max_seen_items: 500,
        },
    )
    .await;
    // Pause watcher_b so the worker only polls watcher_a first, and seed `B-1` on watcher_b.
    sqlx::query(
        "UPDATE workflow_change_watchers SET status = 'paused' WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_b)
    .execute(&pool)
    .await
    .unwrap();
    let b1_digest = canonical_json_digest(
        &json!({"$.title": "Skip via child", "$.status": "open"}),
        &[],
    );
    sqlx::query(
        "INSERT INTO watch_seen_items (company_id, watcher_id, item_key, content_digest, status) \
         VALUES ($1, $2, 'B-1', $3, 'reported')",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_b)
    .bind(b1_digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();

    let watch_worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        make_fetcher(&p, &server.origin),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let stop = CancellationToken::new();
    watch_worker.run_once(&stop).await.unwrap();
    drive_worker_until_idle(&p).await;

    // Parent & child both succeeded; B-1 skipped on watcher_a ONLY, B-2 reported, watcher_b untouched!
    let (a_b1_status, a_b1_run): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, skipped_by_run_id FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'B-1'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(a_b1_status, "skipped");
    let child_run_id = a_b1_run.expect("child run recorded as skipped_by_run_id");
    let child_parent: Option<Uuid> = sqlx::query_scalar(
        "SELECT parent_run_id FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(child_run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        child_parent.is_some(),
        "skip was performed by the child run"
    );

    let a_b2_status: String = sqlx::query_scalar(
        "SELECT status FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'B-2'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(a_b2_status, "reported");

    let b_b1_status: String = sqlx::query_scalar(
        "SELECT status FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'B-1'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_b)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        b_b1_status, "reported",
        "watcher_a run must NEVER mutate watcher_b's item"
    );

    // Pause watcher_a so subsequent polls only target dedicated test watchers.
    sqlx::query(
        "UPDATE workflow_change_watchers SET status = 'paused' WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_a)
    .execute(&pool)
    .await
    .unwrap();

    // 2. Digest mismatch & item_not_found return `{skipped: false, reason: ...}` cleanly (run succeeds).
    let mismatch_wf = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        direct_skip_workflow(
            Uuid::new_v4(),
            json!({
                "type": "object",
                "required": ["item_key"],
                "properties": {"item_key": {"type": "string"}}
            }),
            json!({"ref": "/input/item_key"}),
            json!({"literal": format_content_digest(&[0x11_u8; 32])}),
        ),
    )
    .await;
    let mismatch_binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        mismatch_wf,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    let mismatch_watcher = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: mismatch_binding.as_uuid(),
            slug: "watch-mismatch",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "emit_mode": "per_item"
            }),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 1,
            max_seen_items: 500,
        },
    )
    .await;
    watch_worker.run_once(&stop).await.unwrap();
    let mismatch_run: Uuid = sqlx::query_scalar(
        "SELECT admitted_run_id FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(mismatch_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    drive_worker_until_idle(&p).await;
    let (mm_state, mm_output) =
        run_state_and_output(&pool, fixture.target.company.as_uuid(), mismatch_run).await;
    assert_eq!(mm_state, "succeeded");
    assert_eq!(mm_output["skipped"], json!(false));
    assert_eq!(mm_output["reason"], json!("digest_mismatch"));
    sqlx::query(
        "UPDATE workflow_change_watchers SET status = 'paused' WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(mismatch_watcher)
    .execute(&pool)
    .await
    .unwrap();

    // Missing item (`item_not_found`) — also tests cross-watcher isolation when key only exists on watcher_b!
    let missing_wf = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        direct_skip_workflow(
            Uuid::new_v4(),
            json!(true),
            json!({"literal": "ONLY-ON-OTHER-WATCHER"}),
            json!({"literal": format_content_digest(&b1_digest)}),
        ),
    )
    .await;
    let missing_binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        missing_wf,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    let missing_watcher = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: missing_binding.as_uuid(),
            slug: "watch-missing",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "emit_mode": "per_item"
            }),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 1,
            max_seen_items: 500,
        },
    )
    .await;
    sqlx::query(
        "INSERT INTO watch_seen_items (company_id, watcher_id, item_key, content_digest, status) \
         VALUES ($1, $2, 'ONLY-ON-OTHER-WATCHER', $3, 'reported')",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_b)
    .bind(b1_digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    watch_worker.run_once(&stop).await.unwrap();
    let missing_run: Uuid = sqlx::query_scalar(
        "SELECT admitted_run_id FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(missing_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    drive_worker_until_idle(&p).await;
    let (miss_state, miss_output) =
        run_state_and_output(&pool, fixture.target.company.as_uuid(), missing_run).await;
    assert_eq!(miss_state, "succeeded");
    assert_eq!(miss_output["skipped"], json!(false));
    assert_eq!(miss_output["reason"], json!("item_not_found"));
    let other_status: String = sqlx::query_scalar(
        "SELECT status FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'ONLY-ON-OTHER-WATCHER'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_b)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(other_status, "reported");
    let phantom_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'ONLY-ON-OTHER-WATCHER'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(missing_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        phantom_rows, 0,
        "item_not_found must not insert a synthetic row"
    );
    sqlx::query(
        "UPDATE workflow_change_watchers SET status = 'paused' WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(missing_watcher)
    .execute(&pool)
    .await
    .unwrap();

    // 3. Manual, Webhook, and WholeSnapshotHash runs fail terminally with `watch.not_watcher_run`.
    let manual_run = match admission(&p)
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
            binding_id: direct_binding,
            idempotency_key: IdempotencyKey::parse("manual-skip-refuse").unwrap(),
            input: json!({
                "item_key": "B-1",
                "content_digest": format_content_digest(&b1_digest)
            }),
            rerun_of: None,
            history_session: None,
            delivery_policy: DeliveryPolicy::InAppOnly,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(id) | AdmissionResult::Replayed(id) => id,
        other => panic!("expected admitted manual run, got {other:?}"),
    };
    drive_worker_until_idle(&p).await;
    let (manual_state, manual_code) = run_state_and_failure_code(
        &pool,
        fixture.target.company.as_uuid(),
        manual_run.as_uuid(),
    )
    .await;
    assert_eq!(manual_state, "failed");
    assert_eq!(manual_code.as_deref(), Some("watch.not_watcher_run"));

    // WholeSnapshotHash watcher run fails terminally with `watch.not_watcher_run` (FXC-P03-G1-S1).
    let snap_watcher = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: missing_binding.as_uuid(),
            slug: "watch-snap-refuse",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "whole_snapshot_hash",
            diff_config: json!({}),
            seed_without_firing: false,
            emit_on_no_change: false,
            max_runs_per_poll: 1,
            max_seen_items: 500,
        },
    )
    .await;
    watch_worker.run_once(&stop).await.unwrap();
    let snap_run: Uuid = sqlx::query_scalar(
        "SELECT admitted_run_id FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 ORDER BY polled_at DESC LIMIT 1",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(snap_watcher)
    .fetch_one(&pool)
    .await
    .unwrap();
    drive_worker_until_idle(&p).await;
    let (snap_state, snap_code) =
        run_state_and_failure_code(&pool, fixture.target.company.as_uuid(), snap_run).await;
    assert_eq!(snap_state, "failed");
    assert_eq!(snap_code.as_deref(), Some("watch.not_watcher_run"));

    // Webhook-triggered run also fails terminally with `watch.not_watcher_run`.
    let scope = TriggerAuthoringScope {
        company_id: fixture.target.company,
        allow_company_wide: true,
        authorized_desk_ids: vec![desk],
    };
    let created_webhook = p
        .create_webhook(
            &scope,
            CreateWebhookTriggerInput {
                workflow_binding_id: direct_binding,
                slug: TriggerSlug::parse("hook-skip-refuse").unwrap(),
                verifier_kind: WebhookVerifierKind::GenericHmacSha256,
                verifier_config: json!({"signature_header": "x-signature"}),
                filter_rules: json!([]),
                input_projection: json!({}),
                idempotency_key_path: None,
                max_runs_per_minute: 60,
            },
        )
        .await
        .unwrap();
    let webhook_id = created_webhook.trigger.id;
    let webhook_run = match admission(&p)
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: fixture.target.company,
            actor: fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            trigger: TriggerRef::new(
                fixture.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Webhook {
                    trigger_id: webhook_id,
                    delivery_id: WebhookDeliveryId::new(Uuid::new_v4()),
                },
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: direct_binding,
            idempotency_key: IdempotencyKey::parse("webhook-skip-refuse").unwrap(),
            input: json!({
                "item_key": "B-1",
                "content_digest": format_content_digest(&b1_digest)
            }),
            rerun_of: None,
            history_session: None,
            delivery_policy: DeliveryPolicy::InAppOnly,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(id) | AdmissionResult::Replayed(id) => id,
        other => panic!("expected admitted webhook run, got {other:?}"),
    };
    drive_worker_until_idle(&p).await;
    let (wh_state, wh_code) = run_state_and_failure_code(
        &pool,
        fixture.target.company.as_uuid(),
        webhook_run.as_uuid(),
    )
    .await;
    assert_eq!(wh_state, "failed");
    assert_eq!(wh_code.as_deref(), Some("watch.not_watcher_run"));
}

#[tokio::test]
async fn watch_skip_item_schema_constraints_concurrency_and_lease_fence() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
    let desk = channel(&fixture, "cw-skip-guards").await;
    let wf_ver = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        direct_skip_workflow(
            Uuid::new_v4(),
            json!({
                "type": "object",
                "required": ["item_key", "content_digest"],
                "properties": {
                    "item_key": {"type": "string"},
                    "content_digest": {"type": "string"}
                }
            }),
            json!({"ref": "/input/item_key"}),
            json!({"ref": "/input/content_digest"}),
        ),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        wf_ver,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    let watcher_id = seed_watcher(
        &pool,
        WatcherSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "watch-guards",
            connection_slug: "tracker-api",
            operation_name: "list_items",
            diff_mode: "item_collection",
            diff_config: json!({
                "items_path": "$.items",
                "item_id_path": "$.id",
                "emit_mode": "per_item"
            }),
            seed_without_firing: true,
            emit_on_no_change: false,
            max_runs_per_poll: 10,
            max_seen_items: 500,
        },
    )
    .await;

    let digest = [0x42_u8; 32];
    let run_id = match admission(&p)
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: fixture.target.company,
            actor: fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            trigger: TriggerRef::new(
                fixture.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::ChangeWatch {
                    watcher_id: ChangeWatcherId::new(watcher_id),
                    poll_id: ChangeWatchPollId::new(Uuid::new_v4()),
                },
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: binding,
            idempotency_key: IdempotencyKey::parse("cw-guards-run").unwrap(),
            input: json!({
                "item_key": "G-1",
                "content_digest": format_content_digest(&digest)
            }),
            rerun_of: None,
            history_session: None,
            delivery_policy: DeliveryPolicy::InAppOnly,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(id) | AdmissionResult::Replayed(id) => id,
        other => panic!("expected admitted run, got {other:?}"),
    };

    // 1. Schema CHECK constraints & cross-company FK (FXC-P03-G1-S3).
    let bad_skipped_by = sqlx::query(
        "INSERT INTO watch_seen_items \
         (company_id, watcher_id, item_key, content_digest, status, skipped_by_run_id) \
         VALUES ($1, $2, 'BAD-1', $3, 'seen', $4)",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .bind(digest.as_slice())
    .bind(run_id.as_uuid())
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        bad_skipped_by
            .as_database_error()
            .unwrap()
            .code()
            .as_deref(),
        Some("23514")
    );

    let bad_recheck = sqlx::query(
        "INSERT INTO watch_seen_items \
         (company_id, watcher_id, item_key, content_digest, status, recheck_pending) \
         VALUES ($1, $2, 'BAD-2', $3, 'skipped', true)",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        bad_recheck.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );

    let bad_fk = sqlx::query(
        "INSERT INTO watch_seen_items \
         (company_id, watcher_id, item_key, content_digest, status, skipped_by_run_id) \
         VALUES ($1, $2, 'BAD-3', $3, 'skipped', $4)",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .bind(digest.as_slice())
    .bind(Uuid::new_v4())
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        bad_fk.as_database_error().unwrap().code().as_deref(),
        Some("23503")
    );

    // 2. Lease fence: expired lock rolls back with `WatchSkipError::LeaseLost` (FXC-P03-G1-F3).
    sqlx::query(
        "INSERT INTO watch_seen_items (company_id, watcher_id, item_key, content_digest, status) \
         VALUES ($1, $2, 'G-1', $3, 'reported')",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();

    let page = p.poll_work(None, 16).await.unwrap();
    let candidate = page
        .candidates
        .into_iter()
        .find(|c| c.scope.run == run_id)
        .unwrap();
    let claim = p
        .claim_io(
            candidate.scope,
            WorkflowWorkerId(Uuid::new_v4()),
            LeasePolicy::new(Duration::from_secs(10)).unwrap(),
        )
        .await
        .unwrap()
        .expect("expected claimed execution");
    sqlx::query(
        "UPDATE background_tasks \
         SET locked_at = clock_timestamp() - interval '15 seconds', \
             lock_expires_at = clock_timestamp() - interval '5 seconds' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(claim.fence.scope.job.0)
    .execute(&pool)
    .await
    .unwrap();
    let lease_err = p.skip_item(&claim).await.unwrap_err();
    assert!(
        matches!(lease_err, WatchSkipError::LeaseLost),
        "expired lease must fail with LeaseLost, got {lease_err:?}"
    );
    let status_after_lost: String = sqlx::query_scalar(
        "SELECT status FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'G-1'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        status_after_lost, "reported",
        "LeaseLost must not mutate watch_seen_items"
    );

    // 3. Concurrency: in-flight unchanged poll (`touch_keys`) preserves BOTH concurrent
    //    `reset_watcher_skipped_items` AND concurrent `watch.skip_item` (FXC-P03-G1-F1).
    let mut tx = pool.begin().await.unwrap();
    super::change_watchers::mark_item_skipped_on(
        &mut tx,
        fixture.target.company,
        ChangeWatcherId::new(watcher_id),
        "G-1",
        digest,
        run_id,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Claim watcher lease simulating an in-flight poll that saw G-1 unchanged (`touch_keys`).
    let worker_id = WorkerId::random();
    let claimed = p
        .claim_due(worker_id, Duration::from_secs(60), 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let lease: ChangeWatcherLease = claimed[0].lease;

    // Operator concurrently clicks Reset skipped BEFORE the poll commits!
    let scope = TriggerAuthoringScope {
        company_id: fixture.target.company,
        allow_company_wide: true,
        authorized_desk_ids: vec![desk],
    };
    assert_eq!(
        p.reset_watcher_skipped_items(&scope, ChangeWatcherId::new(watcher_id), Some("G-1"))
            .await
            .unwrap(),
        1
    );

    // In-flight unchanged poll now commits `touch_keys: ["G-1"]`.
    assert!(
        p.commit_no_change_or_seed(
            fixture.target.company,
            lease,
            BatchedWatchPollCommit {
                poll_id: Uuid::new_v4(),
                outcome: WatchPollOutcome::NoChange,
                items_fetched: 1,
                added_count: 0,
                updated_count: 0,
                removed_count: 0,
                snapshot_digest: None,
                next_cursor: None,
                source_watermark: chrono::Utc::now(),
                upsert_items: Vec::new(),
                touch_keys: vec!["G-1".into()],
                remove_keys: Vec::new(),
                mark_baseline_seeded: false,
                next_check_after_secs: 300,
            },
        )
        .await
        .unwrap()
    );
    let (st_reset, run_reset, recheck_reset): (String, Option<Uuid>, bool) = sqlx::query_as(
        "SELECT status, skipped_by_run_id, recheck_pending FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'G-1'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (st_reset.as_str(), run_reset, recheck_reset),
        ("seen", None, true),
        "in-flight unchanged poll touch must NOT clobber concurrent reset_watcher_skipped_items"
    );

    // Now test concurrent `watch.skip_item` vs in-flight unchanged poll touch!
    make_due_now(&pool, fixture.target.company.as_uuid(), watcher_id).await;
    let claimed2 = p
        .claim_due(worker_id, Duration::from_secs(60), 10)
        .await
        .unwrap();
    let lease2 = claimed2[0].lease;

    let mut tx2 = pool.begin().await.unwrap();
    super::change_watchers::mark_item_skipped_on(
        &mut tx2,
        fixture.target.company,
        ChangeWatcherId::new(watcher_id),
        "G-1",
        digest,
        run_id,
    )
    .await
    .unwrap();
    tx2.commit().await.unwrap();

    assert!(
        p.commit_no_change_or_seed(
            fixture.target.company,
            lease2,
            BatchedWatchPollCommit {
                poll_id: Uuid::new_v4(),
                outcome: WatchPollOutcome::NoChange,
                items_fetched: 1,
                added_count: 0,
                updated_count: 0,
                removed_count: 0,
                snapshot_digest: None,
                next_cursor: None,
                source_watermark: chrono::Utc::now(),
                upsert_items: Vec::new(),
                touch_keys: vec!["G-1".into()],
                remove_keys: Vec::new(),
                mark_baseline_seeded: false,
                next_check_after_secs: 300,
            },
        )
        .await
        .unwrap()
    );
    let (st_skip, run_skip, recheck_skip): (String, Option<Uuid>, bool) = sqlx::query_as(
        "SELECT status, skipped_by_run_id, recheck_pending FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'G-1'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (st_skip.as_str(), run_skip, recheck_skip),
        ("skipped", Some(run_id.as_uuid()), false),
        "in-flight unchanged poll touch must NOT clobber concurrent watch.skip_item"
    );

    // 3b. The same pair raced for real (fix-review 3.8): the skip and the unchanged poll's commit
    //     run as concurrent tasks, ten rounds, and the skip survives every ordering.
    let company = fixture.target.company;
    for round in 0..10 {
        sqlx::query(
            "UPDATE watch_seen_items SET status = 'reported', skipped_by_run_id = NULL, \
                    recheck_pending = false \
              WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'G-1'",
        )
        .bind(company.as_uuid())
        .bind(watcher_id)
        .execute(&pool)
        .await
        .unwrap();
        make_due_now(&pool, company.as_uuid(), watcher_id).await;
        let lease = p
            .claim_due(worker_id, Duration::from_secs(60), 10)
            .await
            .unwrap()[0]
            .lease;
        let skip = {
            let pool = pool.clone();
            tokio::spawn(async move {
                let mut tx = pool.begin().await.unwrap();
                super::change_watchers::mark_item_skipped_on(
                    &mut tx,
                    company,
                    ChangeWatcherId::new(watcher_id),
                    "G-1",
                    digest,
                    run_id,
                )
                .await
                .unwrap();
                tx.commit().await.unwrap();
            })
        };
        let poll = {
            let p = p.clone();
            tokio::spawn(async move {
                p.commit_no_change_or_seed(
                    company,
                    lease,
                    BatchedWatchPollCommit {
                        poll_id: Uuid::new_v4(),
                        outcome: WatchPollOutcome::NoChange,
                        items_fetched: 1,
                        added_count: 0,
                        updated_count: 0,
                        removed_count: 0,
                        snapshot_digest: None,
                        next_cursor: None,
                        source_watermark: chrono::Utc::now(),
                        upsert_items: Vec::new(),
                        touch_keys: vec!["G-1".into()],
                        remove_keys: Vec::new(),
                        mark_baseline_seeded: false,
                        next_check_after_secs: 300,
                    },
                )
                .await
                .unwrap()
            })
        };
        let (skipped, polled) = tokio::join!(skip, poll);
        skipped.unwrap();
        assert!(polled.unwrap(), "round {round}: the poll commits");
        let raced: (String, Option<Uuid>, bool) = sqlx::query_as(
            "SELECT status, skipped_by_run_id, recheck_pending FROM watch_seen_items \
             WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'G-1'",
        )
        .bind(company.as_uuid())
        .bind(watcher_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            (raced.0.as_str(), raced.1, raced.2),
            ("skipped", Some(run_id.as_uuid()), false),
            "round {round}: a racing unchanged poll must not clobber watch.skip_item"
        );
    }

    // 4. `ON DELETE SET NULL (skipped_by_run_id)` preserves `status = 'skipped'` (FXC-P03-G1-S3).
    sqlx::query(
        "DELETE FROM background_tasks \
         WHERE company_id = $1 AND workflow_execution_id IN ( \
             SELECT id FROM workflow_executions WHERE company_id = $1 AND run_id = $2 \
         )",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(run_id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM workflow_runs WHERE company_id = $1 AND id = $2")
        .bind(fixture.target.company.as_uuid())
        .bind(run_id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (st_after_del, run_after_del): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, skipped_by_run_id FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'G-1'",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(watcher_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (st_after_del.as_str(), run_after_del),
        ("skipped", None),
        "deleting the skipping run must null skipped_by_run_id while preserving status = 'skipped'"
    );
}
