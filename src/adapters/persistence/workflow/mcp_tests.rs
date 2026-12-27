//! 04.10 MCP: real publish → bind → admit → claim → `mcp.call` against a recording MCP
//! server, plus the race/recovery matrix of decision 04.10-D2/D3.
use super::action_outcome_support::*;
use super::*;
use crate::adapters::{
    mcp::{HttpMcpClient, policy::EndpointPolicy},
    persistence::credentials::CredentialCipher,
    workflow_mcp::McpRuntime,
    workflow_source::WorkflowSourceDecoder,
};
use crate::application::use_cases::mcp::{
    McpConnectionWrite, McpCredentialPersistence, McpPersistence,
};
use crate::application::workflow::{
    actions::*,
    activation::{ActivationRequest, WorkflowJobId},
    lease::*,
    mcp::*,
    polling::{PollCandidate, PollPolicy, PollWork, WorkflowStepKind},
    worker::WorkflowWorker,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::entities::mcp::{CompanyMcpConnection, McpAuth, McpDiscoveredTool};
use secrecy::SecretString;
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
use tokio_util::sync::CancellationToken;

#[path = "mcp_test_support.rs"]
pub(in crate::adapters::persistence::workflow) mod support;
use support::*;

#[path = "mcp_reconciliation_tests.rs"]
mod reconciliation_tests;

#[path = "mcp_agent_tests.rs"]
pub(super) mod agent_tests;
#[path = "mcp_idempotency_tests.rs"]
mod idempotency_tests;
#[path = "mcp_snapshot_tests.rs"]
mod snapshot_tests;

fn code(failure: &WorkflowFailure) -> &str {
    failure.failure.code().as_str()
}

#[tokio::test]
async fn sandbox_tool_wall_native_mcp_intercepts_before_the_eager_session_open() {
    Box::pin(verify_sandbox_mcp_effect(false)).await;
}

#[tokio::test]
async fn sandbox_tool_wall_integration_mcp_uses_frozen_keyless_classification() {
    Box::pin(verify_sandbox_mcp_effect(true)).await;
}

async fn verify_sandbox_mcp_effect(integration: bool) {
    use crate::{
        application::workflow::{
            binding::BindingRunAs,
            lifecycle::{
                BindingLifecycle, StatedConfiguration, WorkflowDefinitions, prepared_configuration,
                provisioned_activation,
            },
            sandbox_control::{
                SandboxController, SandboxEffectFixture, SandboxFixtureScope, SandboxFixtureStore,
                SandboxScheduleFire,
            },
        },
        entities::schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite},
        infra::workflow::WorkflowEngine,
        use_cases::schedule::SchedulePersistence,
    };

    let remote = mcp_server(Call::Json).await;
    let (fixture, seat, desk) =
        Box::pin(super::sandbox_binding_setup_tests::ready_standin_desk()).await;
    let p = &fixture.persistence;
    let company = fixture.target.company;
    let actor = fixture.target.actor;
    let native = p
        .create_mcp_connection(
            company.as_uuid(),
            p.test_root_unit(company.as_uuid()).await,
            connection_write(&remote.url),
        )
        .await
        .unwrap();
    let (connection, effect) = if integration {
        let id = Uuid::new_v4();
        let mut tx = p.pool().begin().await.unwrap();
        sqlx::query(
            "INSERT INTO company_mcp_connections(company_id,id,unit_id,slug,endpoint_url,enabled,auth_type,discovery_json,sandbox_integration_stub)
             SELECT company_id,$3,unit_id,'integration-stub',endpoint_url,enabled,'none',discovery_json,true
               FROM company_mcp_connections WHERE company_id=$1 AND id=$2",
        ).bind(company.as_uuid()).bind(native.id).bind(id).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO company_mcp_tool_grants(company_id,connection_id,tool_name)
             SELECT company_id,$3,tool_name FROM company_mcp_tool_grants WHERE company_id=$1 AND connection_id=$2",
        ).bind(company.as_uuid()).bind(native.id).bind(id).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let refusal = sqlx::query(
            "UPDATE company_mcp_connections SET sandbox_integration_stub=false
            WHERE company_id=$1 AND id=$2",
        )
        .bind(company.as_uuid())
        .bind(id)
        .execute(p.pool())
        .await
        .unwrap_err();
        assert_eq!(
            refusal
                .as_database_error()
                .and_then(|error| error.constraint()),
            Some("sandbox_integration_stub_immutable")
        );
        (id, SandboxEffectKind::Integration)
    } else {
        (native.id, SandboxEffectKind::Mcp)
    };
    p.register_mcp_operation(
        company,
        actor,
        McpOperationWrite {
            connection,
            catalog_revision: native.revision,
            expected_version: None,
            operation: operation(company),
        },
    )
    .await
    .unwrap();
    let mut definition = source();
    definition["input_schema"] = json!({"type":"object"});
    definition["steps"]["lookup"]["with"]["arguments"] =
        json!({"literal":{"customer_id":"local-example"}});
    let version = Box::pin(published_source(&fixture, connection, definition)).await;
    let bundle = p
        .selectable_version(company, version)
        .await
        .unwrap()
        .unwrap();
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    let target = BindingTarget {
        company,
        actor,
        binding,
    };
    p.save_binding(
        prepared_configuration(
            target,
            RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            None,
            bundle,
            StatedConfiguration {
                params: json!({}),
                resources: Some(BTreeMap::from([(
                    ResourceName::parse("service").unwrap(),
                    RuntimeResourceId::new(connection),
                )])),
                run_as: BindingRunAs::StandIn(seat),
                message_trigger: None,
            },
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let state = p.binding(company, binding).await.unwrap().unwrap();
    p.save_binding(provisioned_activation(actor, &state, true).unwrap())
        .await
        .unwrap();
    let schedule = SchedulePersistence::create(
        p,
        actor,
        company,
        desk,
        ScheduleWrite {
            name: "MCP fixture".into(),
            schedule_type: ScheduleType::Interval,
            interval_seconds: Some(3600),
            scheduled_at: None,
            timezone: ScheduleTimezone::utc(),
            binding_id: binding.as_uuid(),
            enabled: false,
        },
    )
    .await
    .unwrap();
    let services = WorkflowEngine::for_tests(p.clone()).services();
    let run_scope = |key| {
        let services = &services;
        async move {
            let occurrence = services
                .fire_sandbox_schedule(
                    SandboxController::Operator(actor),
                    &SandboxScheduleFire {
                        company,
                        schedule: schedule.id,
                        key: IdempotencyKey::parse(key).unwrap(),
                    },
                )
                .await
                .unwrap();
            let run: Uuid = sqlx::query_scalar(
                "SELECT run_id FROM schedule_runs WHERE company_id=$1 AND id=$2",
            )
            .bind(company.as_uuid())
            .bind(occurrence)
            .fetch_one(p.pool())
            .await
            .unwrap();
            job_scope(p, company, RunId::new(run), "lookup").await
        }
    };
    let scope = run_scope("sandbox-mcp-run").await;
    let first = claim(p, scope).await;
    let request = p.mcp_step_request(&first, &kind()).await.unwrap();
    assert_eq!(request.context.sandbox_integration, integration);
    assert!(request.context.integration.is_none());
    crate::application::workflow::mcp::assert_mcp_destination_refused(
        p.clone(),
        guarded_client(&remote.url),
        request.clone(),
    )
    .await;
    assert!(matches!(
        p.mcp_use(&request).await,
        Err(AppError::Execution(
            crate::app_error::ExecutionFailure::Sandbox(
                crate::app_error::SandboxFailure::CredentialRefused
            )
        ))
    ));
    let adapter = McpRuntime::new(p.clone(), guarded_client(&remote.url), lease());
    for _ in 0..2 {
        let refusal = adapter
            .run(&kind(), &first)
            .await
            .completed_result()
            .unwrap_err();
        assert_eq!(refusal.failure.code().as_str(), "sandbox_no_fixture");
    }
    let capture: (String, String) = sqlx::query_as(
        "SELECT operation,payload->>'outcome' FROM sandbox_intercepted_effects
          WHERE company_id=$1 AND kind=$3 AND source_execution_id=$2",
    )
    .bind(company.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(effect.as_str())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(capture, (TOOL.into(), "sandbox_no_fixture".into()));
    if integration {
        p.release_io(first.fence, lease(), LeaseReleaseCause::LocalInterruption)
            .await
            .unwrap();
        let scope = run_scope("sandbox-mcp-integration-fixture").await;
        let configured = claim(p, scope).await;
        let request = p.mcp_step_request(&configured, &kind()).await.unwrap();
        let intent = ActionService::new(p.clone())
            .prepare_step(request)
            .await
            .unwrap();
        let result = json!({"isError":false,"content":[{"type":"text","text":"Local"}],"structuredContent":{"name":"Local"}});
        p.attach_effect_fixture(
            SandboxController::Operator(actor),
            SandboxEffectFixture {
                scope: SandboxFixtureScope {
                    company,
                    run: scope.run,
                    execution: scope.execution,
                    level: crate::entities::access_level::AccessLevel::PUBLIC,
                },
                kind: effect,
                operation: TypeName::parse(TOOL).unwrap(),
                logical_key: IdempotencyKey::parse(intent.invocation.as_uuid().to_string())
                    .unwrap(),
                argument_digest: intent.approval_subject().argument_digest,
                result: result.clone(),
            },
        )
        .await
        .unwrap();
        for _ in 0..2 {
            assert_eq!(
                adapter
                    .run(&kind(), &configured)
                    .await
                    .completed_result()
                    .unwrap(),
                result
            );
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sandbox_intercepted_effects WHERE company_id=$1
              AND source_execution_id=$2 AND kind='integration' AND payload->>'outcome'='fixture'",
        )
        .bind(company.as_uuid())
        .bind(scope.execution.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert_eq!(count, 1);
        p.release_io(
            configured.fence,
            lease(),
            LeaseReleaseCause::LocalInterruption,
        )
        .await
        .unwrap();
        Box::pin(
            super::sandbox_binding_setup_tests::assert_hosted_integration_class(
                &fixture,
                seat,
                desk,
                TOOL,
                json!({"customer_id":"local-example"}),
                &remote.url,
                result,
            ),
        )
        .await;
    }
    assert!(
        remote.log().is_empty(),
        "sandbox cannot initialize or discover a live MCP session"
    );
    assert_eq!(action_counts(p).await, counts(0, 0, 0));

    let production = Box::pin(mcp_setup(Call::Json)).await;
    McpActionUse::require_mcp_destination(
        &production.fixture.persistence,
        production.fixture.target.company,
    )
    .await
    .unwrap();
    if !integration {
        // The attempt arm has no ordinary user membership. Exercise the same policy at the
        // cold and warm entry before any execution or credential gate can conceal it.
        use crate::application::ports::sandbox::{CreateSandbox, SandboxPersistence};
        let source: Uuid = sqlx::query_scalar(
            "SELECT source_company_id FROM sandbox_companies WHERE company_id=$1",
        )
        .bind(company.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        let (attempt, _) = p
            .create_sandbox(&CreateSandbox {
                source: CompanyId::new(source),
                creator: actor.user_id(),
                kind: crate::entities::company::SandboxKind::Attempt,
                label: "MCP policy attempt".into(),
                ttl: chrono::Duration::minutes(10),
                ceiling: crate::entities::access_level::AccessLevel::PUBLIC,
            })
            .await
            .unwrap();
        let mut attempt_request = request.clone();
        attempt_request.scope.company = CompanyId::new(attempt.id);
        attempt_request.contract.company_id = CompanyId::new(attempt.id);
        crate::application::workflow::mcp::assert_mcp_destination_refused(
            p.clone(),
            guarded_client(&remote.url),
            attempt_request,
        )
        .await;

        let storage = Arc::new(p.clone());
        let mcp = crate::use_cases::mcp::McpUseCases::new(
            storage.clone(),
            storage.clone(),
            storage,
            guarded_client(&remote.url),
            Arc::new(crate::use_cases::mcp::UnavailableMcpDiscovery),
        );
        assert!(matches!(mcp.refresh(
            actor.user_id(), &native,
            crate::application::integrations::VerifiedOwner::from_verified_client(crate::adapters::integrations::owner::owner_for_user(actor.user_id())),
        ).await, Err(AppError::BadRequest(reason)) if reason == "MCP destination is prohibited or unavailable"));
        assert!(remote.log().is_empty());
    }
    let claim = claimed(&production).await;
    assert!(
        production
            .runtime()
            .run(&kind(), &claim)
            .await
            .completed_result()
            .is_ok()
    );
    assert_eq!(production.server.calls(), 1);
    if !integration {
        let client = guarded_client(&production.server.url);
        let storage = Arc::new(production.fixture.persistence.clone());
        let refresh = crate::use_cases::mcp::McpUseCases::new(
            storage.clone(),
            storage.clone(),
            storage,
            client,
            Arc::new(crate::use_cases::mcp::UnavailableMcpDiscovery),
        );
        let before = production.server.log().len();
        let operator = production.fixture.target.actor.user_id();
        refresh
            .refresh(
                operator,
                &production.connection,
                crate::application::integrations::VerifiedOwner::from_verified_client(
                    crate::adapters::integrations::owner::owner_for_user(operator),
                ),
            )
            .await
            .unwrap();
        assert!(production.server.log().len() > before);
    }
}

#[tokio::test]
async fn workflow_mcp_json_and_sse_run_end_to_end_with_typed_refs() {
    for call in [Call::Json, Call::Sse] {
        let setup = Box::pin(mcp_setup(call)).await;
        let p = &setup.fixture.persistence;
        let scope = admitted(&setup, "mcp-e2e").await;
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
                    scope,
                    work: PollWork::Job,
                },
                &shutdown,
            )
            .await
            .unwrap();
        // The typed argument reference resolved from the run input; the bearer credential
        // travelled only on the wire.
        assert_eq!(
            setup.server.arguments(),
            vec![json!({"customer_id":"c-42"})]
        );
        assert!(
            setup
                .server
                .auth()
                .iter()
                .all(|auth| auth == &format!("Bearer {TOKEN}"))
        );
        assert_eq!(setup.server.calls(), 1, "{call:?}");
        let output: Value =
            sqlx::query_scalar("SELECT committed_output FROM workflow_executions WHERE id=$1")
                .bind(scope.execution.as_uuid())
                .fetch_one(p.pool())
                .await
                .unwrap();
        assert_eq!(
            output,
            json!({"content":[{"type":"text","text":"Ada"}],"structuredContent":{"name":"Ada","tier":3},"isError":false}),
            "protocol _meta is not part of the committed envelope"
        );
        let next = job_scope(p, setup.company(), scope.run, "result").await;
        let pending: bool =
            sqlx::query_scalar("SELECT status='pending' FROM background_tasks WHERE id=$1")
                .bind(next.job.0)
                .fetch_one(p.pool())
                .await
                .unwrap();
        if pending {
            worker
                .process(
                    PollCandidate {
                        scope: next,
                        work: PollWork::Job,
                    },
                    &shutdown,
                )
                .await
                .unwrap();
        }
        let (state, mapped): (String, Value) = sqlx::query_as("SELECT run.state, execution.committed_output FROM workflow_runs AS run JOIN workflow_executions AS execution ON execution.run_id=run.id AND execution.id=$2 WHERE run.id=$1")
            .bind(scope.run.as_uuid())
            .bind(next.execution.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
        assert_eq!(mapped, json!({"name":"Ada","tier":3}));
        assert_eq!(state, "succeeded");
        let stored: String =
            sqlx::query_scalar("SELECT string_agg(result::text, '') FROM workflow_action_receipts")
                .fetch_one(p.pool())
                .await
                .unwrap();
        assert!(!stored.contains(TOKEN));
    }
}

#[tokio::test]
async fn workflow_mcp_competitors_restart_and_direct_tool_share_one_call() {
    let setup = Box::pin(mcp_setup(Call::Json)).await;
    let p = &setup.fixture.persistence;
    let claim = claimed(&setup).await;
    let runtime = setup.runtime();
    let step = kind();
    let (a, b) = tokio::join!(runtime.run(&step, &claim), runtime.run(&step, &claim));
    assert!(a.completed_result().is_ok() || b.completed_result().is_ok());
    assert_eq!(
        setup.server.calls(),
        1,
        "competing claimants: one tools/call"
    );
    assert_eq!(action_counts(p).await, counts(1, 1, 1));
    let seen = setup.server.log().len();
    // Restart: a fresh runtime whose client may not even reach the endpoint.
    let restarted = McpRuntime::new(
        p.clone(),
        Arc::new(HttpMcpClient::new(EndpointPolicy::default())),
        lease(),
    );
    let saved = restarted
        .run(&kind(), &claim)
        .await
        .completed_result()
        .unwrap();
    assert_eq!(saved["structuredContent"]["name"], "Ada");
    // The same logical invocation through the direct agent tool path shares the receipt.
    let RemoteDispatchObservation::Committed(direct) = restarted
        .call_tool(claim.fence, tool_call("model-1"), &CancellationToken::new())
        .await
        .unwrap()
    else {
        panic!("committed receipt");
    };
    assert_eq!(direct.result, saved);
    assert_eq!(
        setup.server.log().len(),
        seen,
        "committed results make no MCP request"
    );
    // A changed argument set is a new invocation and needs a new model call id.
    let mut changed = tool_call("model-1");
    changed.arguments = json!({"customer_id":"c-43"});
    assert!(
        runtime
            .call_tool(claim.fence, changed, &CancellationToken::new())
            .await
            .is_err()
    );
    assert_eq!(
        setup.server.calls(),
        1,
        "reused model call id with new arguments is refused"
    );
    let mut fresh = tool_call("model-2");
    fresh.arguments = json!({"customer_id":"c-43"});
    assert!(matches!(
        runtime
            .call_tool(claim.fence, fresh, &CancellationToken::new())
            .await
            .unwrap(),
        RemoteDispatchObservation::Committed(_)
    ));
    assert_eq!(setup.server.calls(), 2);
    assert_eq!(action_counts(p).await, counts(2, 2, 2));
    let mappings: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_action_model_calls")
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(mappings, 2);
}

#[tokio::test]
async fn workflow_mcp_tool_error_commits_receipt_and_takes_final_error() {
    let setup = Box::pin(mcp_setup(Call::ToolError)).await;
    let p = &setup.fixture.persistence;
    let claim = claimed(&setup).await;
    let runtime = setup.runtime();
    let failure = runtime
        .run(&kind(), &claim)
        .await
        .completed_result()
        .unwrap_err();
    assert_eq!(code(&failure), "mcp.tool_error");
    assert_eq!(action_counts(p).await, counts(1, 1, 1));
    let receipt: Value = sqlx::query_scalar("SELECT result FROM workflow_action_receipts")
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(
        receipt,
        json!({"content":[{"type":"text","text":"customer locked"}],"isError":true}),
        "bounded diagnostics; an error carries no structured output"
    );
    // Direct-tool parity: same invocation, classified tool error, no new call.
    let RemoteDispatchObservation::Committed(direct) = runtime
        .call_tool(claim.fence, tool_call("model-1"), &CancellationToken::new())
        .await
        .unwrap()
    else {
        panic!("committed receipt");
    };
    assert!(mcp_result_is_error(&direct.result));
    assert_eq!(setup.server.calls(), 1);
    assert_eq!(
        retire(p, &claim, lease(), failure).await,
        Retired::new("failed", None, "mcp.tool_error", "terminal", "safe", 0)
    );
}

#[tokio::test]
async fn workflow_mcp_resource_links_stay_inert_and_echoed_secrets_are_redacted() {
    for call in [Call::Link, Call::Echo] {
        let setup = Box::pin(mcp_setup(call)).await;
        let p = &setup.fixture.persistence;
        let claim = claimed(&setup).await;
        let result = setup
            .runtime()
            .run(&kind(), &claim)
            .await
            .completed_result()
            .unwrap();
        match call {
            Call::Link => {
                assert_eq!(result["content"][0]["type"], "resource_link");
                assert_eq!(result["isError"], false, "absent isError is false");
                tokio::time::sleep(Duration::from_millis(100)).await;
                assert_eq!(setup.server.count("GET /linked"), 0, "never fetched");
            }
            _ => {
                let text = result.to_string();
                assert!(
                    !text.contains(TOKEN) && text.contains("[REDACTED]"),
                    "{text}"
                );
                let stored: String =
                    sqlx::query_scalar("SELECT result::text FROM workflow_action_receipts")
                        .fetch_one(p.pool())
                        .await
                        .unwrap();
                assert!(!stored.contains(TOKEN));
            }
        }
    }
}

#[tokio::test]
async fn workflow_mcp_output_violation_and_oversize_stay_unknown_without_second_call() {
    for call in [Call::BadStructured, Call::Oversize] {
        let setup = Box::pin(mcp_setup(call)).await;
        let p = &setup.fixture.persistence;
        let claim = claimed(&setup).await;
        let runtime = setup.runtime();
        let failure = runtime
            .run(&kind(), &claim)
            .await
            .completed_result()
            .unwrap_err();
        assert_eq!(code(&failure), "mcp.unresolved", "{call:?}");
        assert_eq!(action_counts(p).await, counts(1, 1, 0));
        let seen = setup.server.log().len();
        assert!(
            runtime
                .run(&kind(), &claim)
                .await
                .completed_result()
                .is_err()
        );
        assert_eq!(
            setup.server.log().len(),
            seen,
            "possible dispatch: no MCP request"
        );
        assert_eq!(
            retire(p, &claim, lease(), failure).await,
            Retired::new(
                "waiting",
                Some("reconciliation"),
                "mcp.unresolved",
                "retryable",
                "unknown",
                1
            )
        );
    }
}

#[tokio::test]
async fn workflow_mcp_drift_and_missing_tool_fail_before_any_marker() {
    let drifted =
        json!([{"name":TOOL,"inputSchema":{"type":"object"},"outputSchema":output_schema()}]);
    for tools in [drifted, json!([])] {
        let setup = Box::pin(mcp_setup(Call::Json)).await;
        let p = &setup.fixture.persistence;
        setup.server.set_tools(tools);
        let claim = claimed(&setup).await;
        let failure = setup
            .runtime()
            .run(&kind(), &claim)
            .await
            .completed_result()
            .unwrap_err();
        assert_eq!(code(&failure), "mcp.contract_changed");
        assert_eq!(setup.server.calls(), 0);
        assert_eq!(setup.server.count("POST tools/list"), 1);
        assert_eq!(action_counts(p).await, counts(0, 0, 0));
        assert_eq!(
            retire(p, &claim, lease(), failure).await,
            Retired::new(
                "failed",
                None,
                "mcp.contract_changed",
                "terminal",
                "safe",
                0
            )
        );
    }
}

#[tokio::test]
async fn workflow_mcp_unavailable_before_marker_retries_and_dispatches_once() {
    let setup = Box::pin(mcp_setup(Call::Json)).await;
    let p = &setup.fixture.persistence;
    setup.server.fail_initialize(true);
    let scope = admitted(&setup, "mcp-unavailable").await;
    let first = claim(p, scope).await;
    let failure = setup
        .runtime()
        .run(&kind(), &first)
        .await
        .completed_result()
        .unwrap_err();
    assert_eq!(code(&failure), "mcp.unavailable");
    assert_eq!(action_counts(p).await, counts(0, 0, 0));
    assert_eq!(
        retire(p, &first, lease(), failure).await,
        Retired::new("running", None, "mcp.unavailable", "retryable", "safe", 0)
    );
    setup.server.fail_initialize(false);
    let second = reclaim(p, scope).await;
    assert!(
        setup
            .runtime()
            .run(&kind(), &second)
            .await
            .completed_result()
            .is_ok()
    );
    assert_eq!(setup.server.calls(), 1);
    assert_eq!(action_counts(p).await, counts(1, 1, 1));
}

#[tokio::test]
async fn workflow_mcp_refusals_and_protection_are_terminal_without_network() {
    for change in [
        "disabled",
        "token",
        "operation",
        "grant",
        "member",
        "approval",
    ] {
        let setup = Box::pin(mcp_setup(Call::Json)).await;
        let p = &setup.fixture.persistence;
        let company = setup.company();
        let claim = claimed(&setup).await;
        let current = setup.current().await;
        match change {
            "disabled" | "grant" => {
                let mut write = connection_write(&setup.server.url);
                if change == "disabled" {
                    write.enabled = false;
                } else {
                    write.tool_grants.clear();
                }
                p.update_mcp_connection(
                    company.as_uuid(),
                    p.test_root_unit(company.as_uuid()).await,
                    current.id,
                    current.revision,
                    write,
                )
                .await
                .unwrap();
            }
            "token" => {
                p.replace_mcp_token(
                    company.as_uuid(),
                    p.test_root_unit(company.as_uuid()).await,
                    current.id,
                    current.revision,
                    None,
                )
                .await
                .unwrap();
            }
            "operation" => {
                p.revoke_mcp_operation(
                    company,
                    setup.actor(),
                    McpOperationRevoke {
                        connection: current.id,
                        catalog_revision: current.revision,
                        name: TypeName::parse(TOOL).unwrap(),
                        version: setup.operation,
                    },
                )
                .await
                .unwrap();
            }
            "approval" => {
                let mut protected = operation(company);
                protected.approval_required = true;
                p.register_mcp_operation(
                    company,
                    setup.actor(),
                    McpOperationWrite {
                        connection: current.id,
                        catalog_revision: current.revision,
                        expected_version: Some(setup.operation),
                        operation: protected,
                    },
                )
                .await
                .unwrap();
            }
            _ => {
                crate::adapters::persistence::test_support::revoke_membership_now(
                    p.pool(),
                    company.as_uuid(),
                    setup.actor().user_id(),
                )
                .await;
            }
        }
        let runtime = setup.runtime();
        // Direct-tool parity first (it changes nothing when refused or protected).
        let direct = runtime
            .call_tool(claim.fence, tool_call("model-1"), &CancellationToken::new())
            .await;
        if change == "approval" {
            assert!(matches!(
                direct,
                Ok(RemoteDispatchObservation::ApprovalRequired)
            ));
        } else {
            assert!(direct.is_err(), "{change}");
        }
        let failure = runtime
            .run(&kind(), &claim)
            .await
            .completed_result()
            .unwrap_err();
        let expected = if change == "approval" {
            "mcp.approval_required"
        } else {
            "mcp.rejected"
        };
        assert_eq!(code(&failure), expected, "{change}");
        assert!(setup.server.log().is_empty(), "{change}: no MCP request");
        assert_eq!(action_counts(p).await, counts(0, 0, 0), "{change}");
        assert_eq!(
            retire(p, &claim, lease(), failure).await,
            Retired::new("failed", None, expected, "terminal", "safe", 0),
            "{change}"
        );
    }
}

#[path = "mcp_catalog_tests.rs"]
mod catalog_tests;
#[path = "mcp_recovery_tests.rs"]
mod recovery_tests;

#[path = "mcp_authentication_tests.rs"]
mod authentication_tests;

#[path = "doop_setup_tests.rs"]
mod doop_setup_tests;

#[path = "action_approval_mcp_tests.rs"]
mod approval_tests;

#[path = "knowledge_mcp_tests.rs"]
mod knowledge_mcp_tests;

#[path = "vault_tests/mcp.rs"]
mod vault_authority_tests;

/// Plan07 01B.2: publishing a workflow refuses an MCP selection outside its managing department's
/// reach, naming the connection, tool and the step using it, and writes no version; moved up, it
/// publishes.
#[tokio::test]
async fn unit_resource_selection_publication_workflow_refuses_an_mcp_selection_out_of_reach() {
    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let (connection, _) = Box::pin(configured(&fixture, "http://127.0.0.1:9")).await;
    let p = &fixture.persistence;
    let company = fixture.target.company.as_uuid();
    let owner = fixture.target.actor.user_id();
    let definitions = DefinitionService::new(
        Preflight,
        p.clone(),
        WorkflowSourceDecoder,
        mcp::McpPublicationDirectory {
            persistence: p.clone(),
            selections: vec![mcp::McpPublicationSelection {
                connection: connection.id,
                slot: ResourceName::parse("service").unwrap(),
                tool: TypeName::parse(TOOL).unwrap(),
            }],
        },
    );
    let mut draft = fixture.save(None);
    draft.content.source = source().to_string();
    definitions.save(draft).await.unwrap();
    let billing = p.test_unit(company, "billing").await;
    p.move_mcp_connection(owner, company, connection.id, billing)
        .await
        .unwrap();
    let refused = definitions.publish(fixture.publish()).await;
    assert!(
        refused.as_ref().err().is_some_and(|error| matches!(error,
            crate::application::workflow::lifecycle::LifecycleError::Application(
                AppError::ResourceOutsideUnit(refusal))
            if refusal.code() == "publication.resource_outside_unit"
                && refusal.resource == connection.id && refusal.name.contains(TOOL)
                && refusal.name.ends_with("used by step lookup"))),
        "{:?}",
        refused.err()
    );
    let versions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workflow_versions WHERE company_id=$1")
            .bind(company)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(versions, 0, "a refused publication writes no version");
    let root = p.test_root_unit(company).await;
    p.move_mcp_connection(owner, company, connection.id, root)
        .await
        .unwrap();
    definitions.publish(fixture.publish()).await.unwrap();
}
