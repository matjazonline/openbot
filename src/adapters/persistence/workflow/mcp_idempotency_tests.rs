//! Plan `mcp-idempotency-key`: every MCP write carries `_meta["openbot/idempotency-key"]`,
//! shared by a run and its reruns when the arguments match, new for a new run, absent on reads.
use super::*;
use crate::application::agent::ActionEffect;

/// Runs one admitted run through the production worker until it stops, and returns its state.
async fn run_through(setup: &McpSetup, scope: ActivationRequest) -> String {
    let p = &setup.fixture.persistence;
    let runtime = setup.runtime();
    let worker = WorkflowWorker {
        port: p,
        handler: &runtime,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: lease(),
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = CancellationToken::new();
    let candidate = |scope| PollCandidate {
        scope,
        work: PollWork::Job,
    };
    worker.process(candidate(scope), &shutdown).await.unwrap();
    let next: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT execution.id, job.id FROM workflow_executions AS execution \
         JOIN background_tasks AS job ON job.workflow_execution_id=execution.id \
         WHERE execution.run_id=$1 AND execution.step_id='result' AND job.status='pending'",
    )
    .bind(scope.run.as_uuid())
    .fetch_optional(p.pool())
    .await
    .unwrap();
    if let Some((execution, job)) = next {
        let next = ActivationRequest {
            company: scope.company,
            run: scope.run,
            execution: ExecutionId::new(execution),
            job: WorkflowJobId(job),
        };
        worker.process(candidate(next), &shutdown).await.unwrap();
    }
    sqlx::query_scalar("SELECT state FROM workflow_runs WHERE id=$1")
        .bind(scope.run.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap()
}

/// Reruns `run` as the fixture's owner through the run page's rerun handler.
async fn rerun_through_page(setup: &McpSetup, run: RunId, command_key: &str) -> ActivationRequest {
    let p = &setup.fixture.persistence;
    let rerun = crate::adapters::http::routes::workflows::rerun_for_tests(
        p,
        setup.actor().user_id(),
        setup.company().as_uuid(),
        run.as_uuid(),
        command_key,
    )
    .await
    .unwrap();
    job_scope(p, setup.company(), RunId::new(rerun), "lookup").await
}

async fn lineage_root(setup: &McpSetup, run: RunId) -> Uuid {
    sqlx::query_scalar(
        "SELECT lineage_root_run_id FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(setup.company().as_uuid())
    .bind(run.as_uuid())
    .fetch_one(setup.fixture.persistence.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn workflow_mcp_write_key_survives_reruns_and_changes_with_arguments_or_a_new_run() {
    // The original write's response is lost (oversize), so its effect stays unknown and
    // openbot will not resend it: a rerun is the only way to redo it.
    let setup = Box::pin(mcp_setup_with(Call::Oversize, ActionEffect::Write)).await;
    let input = json!({"customer_id":"c-42"});
    let original = admitted_with(&setup, "original", input.clone(), None).await;
    assert_eq!(
        run_through(&setup, original).await,
        "waiting",
        "an unknown effect waits for reconciliation and is never resent"
    );
    assert_eq!(setup.server.calls(), 1);
    let keys = setup.server.idempotency_keys();
    let first = keys[0].clone().expect("a write carries a key");
    assert!(first.starts_with("openbot-write:v1:"), "{first}");
    assert_dispatch_key(&setup, original.run, &first).await;
    assert_eq!(
        lineage_root(&setup, original.run).await,
        original.run.as_uuid()
    );

    setup.server.set_call(Call::Json);
    // Reruns start where the run page starts them: the production rerun handler.
    let rerun = rerun_through_page(&setup, original.run, "rerun").await;
    assert_ne!(rerun.run, original.run);
    assert_eq!(run_through(&setup, rerun).await, "succeeded");
    // A rerun of the rerun still belongs to the original's lineage.
    let again = rerun_through_page(&setup, rerun.run, "rerun-again").await;
    assert_eq!(run_through(&setup, again).await, "succeeded");
    assert_eq!(
        lineage_root(&setup, again.run).await,
        original.run.as_uuid()
    );
    // The run page reruns with the original's input; a rerun with other input is admitted
    // directly, as the API's start-with-rerun_of does.
    let changed = admitted_with(
        &setup,
        "rerun-changed",
        json!({"customer_id":"c-43"}),
        Some(original.run),
    )
    .await;
    assert_eq!(run_through(&setup, changed).await, "succeeded");
    let fresh = admitted_with(&setup, "fresh", input, None).await;
    assert_eq!(run_through(&setup, fresh).await, "succeeded");

    let keys: Vec<String> = setup
        .server
        .idempotency_keys()
        .into_iter()
        .map(|key| key.expect("every write carries a key"))
        .collect();
    assert_eq!(keys.len(), 5, "one tools/call per run");
    assert_eq!(keys[1], first, "a rerun sends the original's key");
    assert_eq!(
        keys[2], first,
        "a rerun of a rerun sends the original's key"
    );
    assert_ne!(keys[3], first, "changed arguments are a new write");
    assert_ne!(keys[4], first, "a new run is a new lineage");
    assert_ne!(keys[3], keys[4]);
}

#[tokio::test]
async fn workflow_mcp_duplicate_dispatch_sends_one_keyed_call_and_reads_send_none() {
    let setup = Box::pin(mcp_setup_with(Call::Json, ActionEffect::Write)).await;
    let claim = claimed(&setup).await;
    let runtime = setup.runtime();
    let step = kind();
    let (a, b) = tokio::join!(runtime.run(&step, &claim), runtime.run(&step, &claim));
    assert!(a.completed_result().is_ok() || b.completed_result().is_ok());
    assert_eq!(
        setup.server.calls(),
        1,
        "duplicate dispatch: one tools/call"
    );
    let keys = setup.server.idempotency_keys();
    assert!(
        keys[0]
            .as_deref()
            .is_some_and(|key| key.starts_with("openbot-write:v1:"))
    );
    // The model-call path of the same step: new arguments are a new write with its own key.
    let mut direct = tool_call("model-2");
    direct.arguments = json!({"customer_id":"c-43"});
    runtime
        .call_tool(claim.fence, direct, &CancellationToken::new())
        .await
        .unwrap();
    let keys = setup.server.idempotency_keys();
    assert_eq!(keys.len(), 2);
    assert!(keys[1].is_some() && keys[1] != keys[0]);

    let read = Box::pin(mcp_setup(Call::Json)).await;
    let claim = claimed(&read).await;
    read.runtime()
        .run(&kind(), &claim)
        .await
        .completed_result()
        .unwrap();
    assert_eq!(
        read.server.idempotency_keys(),
        vec![None],
        "reads carry no key"
    );
}

/// The fixture workflow with an author key on its `mcp.call` step (D5).
async fn authored_setup() -> McpSetup {
    let mut authored = source();
    authored["steps"]["lookup"]["with"]["idempotency_key"] =
        json!({"concat":[{"literal":"customer:"},{"ref":"/input/customer_id"}]});
    Box::pin(write_setup(authored)).await
}

/// A write operation on the scripted server, bound to `workflow`.
async fn write_setup(workflow: Value) -> McpSetup {
    let server = mcp_server(Call::Json).await;
    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let (connection, operation) =
        Box::pin(configured_with(&fixture, &server.url, ActionEffect::Write)).await;
    let version = Box::pin(published_source(&fixture, connection.id, workflow)).await;
    let target = Box::pin(bound(&fixture, connection.id, version)).await;
    let client = guarded_client(&server.url);
    McpSetup {
        fixture,
        server,
        connection,
        operation,
        version,
        target,
        client,
    }
}

#[tokio::test]
async fn workflow_mcp_author_key_deduplicates_across_separate_runs() {
    let setup = Box::pin(authored_setup()).await;
    for (key, customer) in [("first", "c-42"), ("second", "c-42"), ("third", "c-43")] {
        let scope = admitted_with(&setup, key, json!({"customer_id":customer}), None).await;
        assert_eq!(run_through(&setup, scope).await, "succeeded");
    }
    let keys: Vec<String> = setup
        .server
        .idempotency_keys()
        .into_iter()
        .map(|key| key.expect("an authored write carries a key"))
        .collect();
    assert_eq!(keys.len(), 3);
    assert_eq!(keys[0], keys[1], "two runs, one business write");
    assert_ne!(keys[0], keys[2]);
    assert!(
        keys.iter().all(|key| !key.contains("customer:")),
        "the author's text is never sent as written"
    );
}

/// Two fires of one schedule send identical arguments; each fire is its own lineage, so each
/// sends its own key.
#[tokio::test]
async fn workflow_mcp_two_schedule_fires_send_different_keys() {
    use crate::application::workflow::LifecycleAuthorizer;
    use crate::application::workflow::schedule_admission::{
        ScheduleMaterializer, ScheduleWorkerId,
    };
    use crate::domain::entities::schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite};
    let mut scheduled = source();
    scheduled["input_schema"] = json!({
        "type":"object",
        "properties":{"scheduled_for":{"type":"string"}},
        "required":["scheduled_for"],
        "additionalProperties":false
    });
    scheduled["steps"]["lookup"]["with"]["arguments"] =
        json!({"object":{"customer_id":{"literal":"c-42"}}});
    let setup = Box::pin(write_setup(scheduled)).await;
    let p = &setup.fixture.persistence;
    let (company, owner) = (setup.company(), setup.actor().user_id());
    let channel = crate::adapters::persistence::test_support::create_channel(
        p,
        company.as_uuid(),
        crate::application::ports::channel::ChannelWrite {
            name: "nightly".into(),
            slug: "nightly".into(),
            enabled: false,
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
    let schedule =
        crate::adapters::persistence::workflow::schedule_test_support::schedule_use_cases(p)
            .create_schedule(
                owner,
                company.as_uuid(),
                channel,
                ScheduleWrite {
                    name: "Hourly".into(),
                    schedule_type: ScheduleType::Interval,
                    interval_seconds: Some(3600),
                    scheduled_at: None,
                    timezone: ScheduleTimezone::utc(),
                    binding_id: setup.target.binding.as_uuid(),
                    enabled: true,
                },
            )
            .await
            .unwrap();
    let materializer = ScheduleMaterializer::new(
        p.clone(),
        WorkflowService::new(
            p.clone(),
            p.clone(),
            p.clone(),
            p.clone(),
            LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        ),
    );
    for minutes_ago in [3, 2] {
        sqlx::query("UPDATE channel_schedules SET next_run_at = now() - make_interval(mins => $2) WHERE id = $1")
            .bind(schedule.id)
            .bind(minutes_ago)
            .execute(p.pool())
            .await
            .unwrap();
        let worker = ScheduleWorkerId(Uuid::new_v4());
        let claimed = materializer.claim(worker).await.unwrap();
        assert_eq!(claimed.len(), 1, "one due fire");
        materializer.materialize(worker, &claimed[0]).await.unwrap();
    }
    let runs: Vec<Uuid> = sqlx::query_scalar(
        "SELECT run_id FROM schedule_runs WHERE schedule_id = $1 ORDER BY scheduled_for",
    )
    .bind(schedule.id)
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(runs.len(), 2);
    for run in &runs {
        let scope = job_scope(p, company, RunId::new(*run), "lookup").await;
        assert_eq!(run_through(&setup, scope).await, "succeeded");
        assert_eq!(lineage_root(&setup, RunId::new(*run)).await, *run);
    }
    let keys = setup.server.idempotency_keys();
    assert_eq!(keys.len(), 2);
    assert!(keys.iter().all(Option::is_some));
    assert_ne!(keys[0], keys[1], "each fire is a new lineage");
}

/// Drive each child through the production worker and the parent through the live wait.
async fn drive_mcp_repeat(setup: &McpSetup, parent: ActivationRequest, levels: u8) {
    if levels == 0 {
        assert_eq!(Box::pin(run_through(setup, parent)).await, "succeeded");
        return;
    }
    let p = &setup.fixture.persistence;
    let runtime = setup.runtime();
    let worker = WorkflowWorker {
        port: p,
        handler: &runtime,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: lease(),
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = CancellationToken::new();
    worker
        .process(
            PollCandidate {
                scope: parent,
                work: PollWork::Job,
            },
            &shutdown,
        )
        .await
        .unwrap();
    for ordinal in 1..=2 {
        let child: Uuid = sqlx::query_scalar(
            "SELECT child_run_id FROM workflow_waits
             WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND child_ordinal=$4",
        )
        .bind(parent.company.as_uuid())
        .bind(parent.run.as_uuid())
        .bind(parent.execution.as_uuid())
        .bind(ordinal)
        .fetch_one(p.pool())
        .await
        .unwrap();
        let child = job_scope(p, parent.company, RunId::new(child), "lookup").await;
        Box::pin(drive_mcp_repeat(setup, child, levels - 1)).await;
        worker
            .process(
                PollCandidate {
                    scope: parent,
                    work: PollWork::Wait,
                },
                &shutdown,
            )
            .await
            .unwrap();
    }
    let finish = job_scope(p, parent.company, parent.run, "result").await;
    worker
        .process(
            PollCandidate {
                scope: finish,
                work: PollWork::Job,
            },
            &shutdown,
        )
        .await
        .unwrap();
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(parent.company.as_uuid())
            .bind(parent.run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(state, "succeeded");
}

#[tokio::test]
async fn workflow_mcp_write_keys_distinguish_repeat_rounds_and_reuse_them_on_rerun() {
    let mut setup = Box::pin(write_setup(source())).await;
    setup.server.deduplicate_writes();
    let (_, version) =
        publish_mcp_repeat(&setup, setup.fixture.target.workflow, setup.version).await;
    setup.target = bound(&setup.fixture, setup.connection.id, version).await;
    let original = admitted(&setup, "repeat-original").await;
    Box::pin(drive_mcp_repeat(&setup, original, 1)).await;
    let first = setup.server.idempotency_keys();
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(Option::is_some));
    eprintln!(
        "repeat write keys {first:?}, provider effects {}",
        setup.server.applied_effects()
    );
    assert_eq!(setup.server.applied_effects(), 2, "{first:?}");
    assert_ne!(first[0], first[1]);
    let rerun = rerun_through_page(&setup, original.run, "repeat-rerun").await;
    Box::pin(drive_mcp_repeat(&setup, rerun, 1)).await;
    assert_eq!(
        setup.server.idempotency_keys(),
        [first.clone(), first].concat()
    );
    assert_eq!(setup.server.applied_effects(), 2);
}

async fn publish_mcp_repeat(
    setup: &McpSetup,
    child: WorkflowId,
    child_version: VersionId,
) -> (WorkflowId, VersionId) {
    let workflow = WorkflowId::new(Uuid::new_v4());
    let parent = json!({
        "format_version": 1,
        "workflow_id": workflow.to_string(),
        "input_schema": true, "parameter_schema": true, "output_schema": true,
        "resources": source()["resources"],
        "entry": "lookup",
        "steps": {
            "lookup": {
                "type": "flow.repeat",
                "child_workflow_id": child.to_string(),
                "child_version_id": child_version.to_string(),
                "max_iterations": 2,
                "with": {"input": {"literal":{"customer_id":"c-42"}}},
                "repeat": {
                    "next_input":{"literal":{"customer_id":"c-42"}},
                    "exit_when":{"literal":false}
                },
                "routes": {"choices":{"done":"result","exhausted":"result"}}
            },
            "result": {
                "type":"data.map",
                "with":{"value":{"literal":"done"},"output_schema":{"literal":true}},
                "routes":{"success":"$end"}
            }
        },
        "limits": {"max_steps":20,"max_context_bytes":65536,
                   "root_budget":{"activations":100,"model_calls":2,"repetitions":10}}
    });
    let version = VersionId::new(Uuid::new_v4());
    setup
        .fixture
        .publish_source(
            &setup.fixture.service(),
            workflow,
            parent.to_string(),
            version,
        )
        .await
        .unwrap();
    (workflow, version)
}

#[tokio::test]
async fn workflow_mcp_write_keys_include_every_ancestor_of_a_nested_repeat() {
    let mut setup = Box::pin(write_setup(source())).await;
    setup.server.deduplicate_writes();
    let (inner, inner_version) =
        publish_mcp_repeat(&setup, setup.fixture.target.workflow, setup.version).await;
    let (_, outer_version) = publish_mcp_repeat(&setup, inner, inner_version).await;
    setup.target = bound(&setup.fixture, setup.connection.id, outer_version).await;
    let original = admitted(&setup, "nested-repeat-original").await;
    Box::pin(drive_mcp_repeat(&setup, original, 2)).await;
    let keys = setup.server.idempotency_keys();
    assert_eq!(keys.len(), 4);
    assert!(keys.iter().all(Option::is_some));
    assert_eq!(
        keys.iter().collect::<std::collections::BTreeSet<_>>().len(),
        4
    );
    assert_eq!(setup.server.applied_effects(), 4);
    let rerun = rerun_through_page(&setup, original.run, "nested-repeat-rerun").await;
    Box::pin(drive_mcp_repeat(&setup, rerun, 2)).await;
    assert_eq!(
        setup.server.idempotency_keys(),
        [keys.clone(), keys].concat()
    );
    assert_eq!(setup.server.applied_effects(), 4);
}

#[tokio::test]
async fn workflow_mcp_write_original_and_page_rerun_can_overlap() {
    for second_result in [Call::Json, Call::ToolError] {
        let setup = Box::pin(mcp_setup_with(Call::Hang, ActionEffect::Write)).await;
        setup.server.deduplicate_writes();
        let original = admitted(&setup, "overlap-original").await;
        let mut original_work = Box::pin(run_through(&setup, original));
        tokio::select! {
            result = &mut original_work => panic!("original returned before the transport gate: {result}"),
            result = tokio::time::timeout(Duration::from_secs(10), setup.server.state.arrived.notified()) => result.unwrap(),
        }
        let rerun = rerun_through_page(&setup, original.run, "overlap-rerun").await;
        setup.server.set_call(second_result);
        if second_result == Call::ToolError {
            setup.server.set_result(
                json!({"content":[{"type":"text","text":"key in use"}],"isError":true}),
            );
        }
        let state = Box::pin(run_through(&setup, rerun)).await;
        assert_eq!(
            state,
            if second_result == Call::Json {
                "succeeded"
            } else {
                "failed"
            }
        );
        let keys = setup.server.idempotency_keys();
        assert_eq!(keys.len(), 2);
        assert!(keys[0].is_some());
        assert_eq!(keys[0], keys[1]);
        assert_eq!(setup.server.applied_effects(), 1);
        let p = &setup.fixture.persistence;
        assert_eq!(action_counts(p).await, counts(2, 2, 1));
        let receipt: Value = sqlx::query_scalar(
            "SELECT result FROM workflow_action_receipts WHERE company_id=$1 AND run_id=$2",
        )
        .bind(rerun.company.as_uuid())
        .bind(rerun.run.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert_eq!(receipt["isError"], json!(second_result == Call::ToolError));
        if second_result == Call::ToolError {
            assert_eq!(receipt["content"][0]["text"], "key in use");
        } else {
            assert_eq!(receipt["structuredContent"]["name"], "Ada");
        }
        setup.server.release_call();
        assert_eq!(original_work.await, "succeeded");
        assert_eq!(
            action_counts(&setup.fixture.persistence).await,
            counts(2, 2, 2)
        );
        for scope in [original, rerun] {
            assert_dispatch_key(&setup, scope.run, keys[0].as_deref().unwrap()).await;
        }
    }
}

async fn assert_dispatch_key(setup: &McpSetup, run: RunId, expected: &str) {
    let p = &setup.fixture.persistence;
    let recorded: String = sqlx::query_scalar(
        "SELECT provider_key FROM workflow_action_dispatches WHERE company_id=$1 AND run_id=$2",
    )
    .bind(setup.company().as_uuid())
    .bind(run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(recorded, expected);
    let html = crate::adapters::http::routes::workflows::run_page_for_tests(
        p,
        setup.actor().user_id(),
        setup.company().as_uuid(),
        run.as_uuid(),
        None,
    )
    .await
    .unwrap();
    assert!(
        html.contains(&format!(">{expected}</code>")),
        "run Actions omitted the key"
    );
}

#[tokio::test]
async fn workflow_mcp_write_two_real_claimants_on_a_page_rerun() {
    let setup = Box::pin(mcp_setup_with(Call::Json, ActionEffect::Write)).await;
    let p = &setup.fixture.persistence;
    let original = admitted(&setup, "fence-original").await;
    let rerun = rerun_through_page(&setup, original.run, "fence-rerun").await;
    let first = claim(p, rerun).await;
    setup.server.hang_list(true);
    let runtime = setup.runtime();
    let step = kind();
    let mut stale = Box::pin(runtime.run(&step, &first));
    tokio::select! {
        result = &mut stale => panic!("first claimant returned before discovery: {:?}", result.completed_result()),
        result = tokio::time::timeout(Duration::from_secs(10), setup.server.state.arrived.notified()) => result.unwrap(),
    }
    let second = super::super::jev_runtime_tests::expire_reclaim(p, &first).await;
    assert_ne!(first.fence.worker, second.fence.worker);
    assert_ne!(first.fence.attempt, second.fence.attempt);
    assert_ne!(first.fence.generation, second.fence.generation);

    setup.server.hang_list(false);
    runtime
        .run(&step, &second)
        .await
        .completed_result()
        .unwrap();
    setup.server.release_call();
    assert!(stale.await.completed_result().is_err());
    assert_eq!(setup.server.calls(), 1);
    assert_eq!(action_counts(p).await, counts(1, 1, 1));
    let key = setup.server.idempotency_keys().pop().flatten().unwrap();
    assert_dispatch_key(&setup, rerun.run, &key).await;
}
