//! `run_step_tool_calls_` (`plan/.archive/agent-builder-debugging/02-step-tool-calls.md`):
//! bounded, access-checked reads of an agent step's tool calls from `task_harness_runs.checkpoint`
//! and HTML rendering on the step page.
use super::*;
use crate::adapters::http::pages::{StepBodyView, run_step_body};
use crate::application::workflow::run_views::{
    MAX_STEP_ITEMS, MAX_TOOL_CALL_FIELD_BYTES, RunReadScope, RunViews,
};
use crate::entities::access_level::AccessLevel;
use crate::entities::harness::HarnessKind;
use crate::entities::value_objects::ToolId;
use crate::services::harness::runs::{
    ExecutionReservation, InvocationId, ModelRequestId, ModelReservation, Mutation,
    RigExecutionPolicy, RunCheckpoint, RunIdentity, SavedModelTurn, SavedToolCall,
    TokenUsageSource,
};
use crate::use_cases::agent::{AgentPersistence, AgentWrite};

struct ToolCallsFixture {
    admission: AdmissionFixture,
    scope: ActivationRequest,
    fence: WorkflowFence,
    checkpoint: RunCheckpoint,
}

impl ToolCallsFixture {
    async fn new() -> Self {
        let (admission, scope) = fixture().await;
        let agent = AgentPersistence::create(
            admission.persistence(),
            scope.company.as_uuid(),
            AgentWrite {
                name: "Builder".into(),
                slug: "builder-trail".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let claim = admission
            .persistence()
            .settled()
            .claim_io(
                scope,
                worker(),
                LeasePolicy::new(Duration::from_secs(60)).unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        sqlx::query(
            "INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models) \
             VALUES($1,(SELECT id FROM departments WHERE company_id=$1 AND is_root),'openai','fixture-key','{fixture}')",
        )
        .bind(scope.company.as_uuid())
        .execute(&admission.persistence().pool)
        .await
        .unwrap();
        let checkpoint = RunCheckpoint::new(
            RunIdentity {
                company_id: scope.company.as_uuid(),
                task_id: scope.job.0,
                agent_id: agent.id,
                harness: HarnessKind::Rig,
                provider: "openai".into(),
                model: "fixture".into(),
                response_contract: None,
                capability_fingerprint: "b".repeat(64),
            },
            "create test department".into(),
            RigExecutionPolicy::default(),
        )
        .unwrap();
        let prepared = json!({
            "history": null,
            "selection": {
                "agent": {
                    "agent_id": agent.id,
                    "tools": [],
                    "skills": [],
                    "model": {"provider": "openai", "model": "fixture", "max_output_tokens": 512}
                },
                "skills": []
            }
        });
        let fence = claim.fence;
        let row = json!({
            "id": checkpoint.run_id.0,
            "company_id": scope.company.as_uuid(),
            "task_id": scope.job.0,
            "agent_id": agent.id,
            "workflow_run_id": scope.run.as_uuid(),
            "workflow_execution_id": scope.execution.as_uuid(),
            "workflow_generation": fence.generation.0,
            "workflow_worker_id": fence.worker.0,
            "workflow_attempt": fence.attempt.0,
            "workflow_prepared": prepared,
            "schema_version": 1,
            "revision": 0,
            "state": "active",
            "checkpoint": checkpoint,
            "created_at": chrono::Utc::now(),
            "updated_at": chrono::Utc::now(),
        });
        sqlx::query(
            "INSERT INTO task_harness_runs \
             SELECT (jsonb_populate_record(NULL::task_harness_runs, $1)).*",
        )
        .bind(row)
        .execute(admission.persistence().pool())
        .await
        .unwrap();
        let mut fixture = Self {
            admission,
            scope,
            fence,
            checkpoint,
        };
        fixture.checkpoint = fixture
            .checkpoint
            .apply(Mutation::Execution(ExecutionReservation {
                generation: fixture.fence.generation.0,
                allowance_ms: 60_000,
                started_at: chrono::Utc::now(),
                replayed_invocations: 0,
            }))
            .unwrap()
            .0;
        fixture.persist(None).await;
        fixture
    }

    async fn persist(&self, model_request: Option<Uuid>) {
        let (generation, worker_id, attempt) = match model_request {
            Some(_) => (
                Some(self.fence.generation.0),
                Some(self.fence.worker.0),
                Some(self.fence.attempt.0),
            ),
            None => (None, None, None),
        };
        sqlx::query(
            "UPDATE task_harness_runs \
                SET revision = $2, checkpoint = $3, \
                    model_request_id = $4, model_generation = $5, \
                    model_worker_id = $6, model_attempt = $7 \
              WHERE id = $1",
        )
        .bind(self.checkpoint.run_id.0)
        .bind(self.checkpoint.revision.0 as i64)
        .bind(serde_json::to_value(&self.checkpoint).unwrap())
        .bind(model_request)
        .bind(generation)
        .bind(worker_id)
        .bind(attempt)
        .execute(self.admission.persistence().pool())
        .await
        .unwrap();
    }

    async fn record_turn(&mut self, calls: Vec<SavedToolCall>) {
        let request_id = ModelRequestId(Uuid::new_v4());
        self.checkpoint = self
            .checkpoint
            .apply(Mutation::Reserve(ModelReservation {
                repair: None,
                request_id,
                input_tokens: 100,
                output_tokens: 50,
            }))
            .unwrap()
            .0;
        self.persist(Some(request_id.0)).await;
        self.checkpoint = self
            .checkpoint
            .apply(Mutation::Model(SavedModelTurn {
                token_usage_source: TokenUsageSource::Reported,
                invalid_response: None,
                request_id,
                text: String::new(),
                calls,
                continuation: Vec::new(),
                input_tokens: 100,
                output_tokens: 50,
            }))
            .unwrap()
            .0;
        self.persist(None).await;
    }

    async fn prepare(&mut self, invocation_id: InvocationId) {
        self.checkpoint = self
            .checkpoint
            .apply(Mutation::Prepare(invocation_id))
            .unwrap()
            .0;
        self.persist(None).await;
    }

    async fn complete(&mut self, invocation_id: InvocationId, result: Value) {
        self.prepare(invocation_id).await;
        self.checkpoint = self
            .checkpoint
            .apply(Mutation::Result(invocation_id, result))
            .unwrap()
            .0;
        self.persist(None).await;
    }

    fn owner_scope(&self) -> RunReadScope {
        RunReadScope {
            company: self.scope.company,
            run: self.scope.run,
            viewer: self.admission.binding.target.actor,
        }
    }

    async fn add_member_at_level(&self, level: AccessLevel) -> WorkflowActor {
        let user_id = Uuid::new_v4();
        let principal_id = Uuid::new_v4();
        let tag = Uuid::new_v4().simple().to_string();
        let pool = self.admission.persistence().pool();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("INSERT INTO users(id, username, email) VALUES($1, $2, $3)")
            .bind(user_id)
            .bind(format!("member-{tag}"))
            .bind(format!("member-{tag}@example.test"))
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO principals(id, company_id, kind, user_id, display_label) \
             VALUES($1, $2, 'person', $3, 'Member')",
        )
        .bind(principal_id)
        .bind(self.scope.company.as_uuid())
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO department_members(company_id, department_id, principal_id, access_level) \
             VALUES($1, (SELECT id FROM departments WHERE company_id = $1 AND is_root), $2, $3)",
        )
        .bind(self.scope.company.as_uuid())
        .bind(principal_id)
        .bind(level.as_i16())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        WorkflowActor::authenticated(user_id).unwrap()
    }
}

fn tool_call(tool_id: &str, arguments: Value) -> SavedToolCall {
    let invocation_id = InvocationId(Uuid::new_v4());
    SavedToolCall {
        invocation_id,
        call_id: format!("call-{}", invocation_id.0.simple()),
        item_id: None,
        tool_id: ToolId::from(tool_id),
        arguments,
    }
}

#[tokio::test]
async fn run_step_tool_calls_renders_ordered_trail_and_inline_errors() {
    let mut f = ToolCallsFixture::new().await;
    let hostile = concat!("<script>", "alert(1)</script>");
    let first = tool_call("read_unit_blueprint", json!({"unit": "company"}));
    let second = tool_call(
        "plan_blueprint",
        json!({"target": "company", "document": {"unit": {"slug": "test"}}}),
    );
    let third = tool_call("apply_blueprint", json!({"target": hostile}));

    f.record_turn(vec![first.clone(), second.clone()]).await;
    f.complete(
        first.invocation_id,
        json!({"document": {"unit": {"slug": "company"}}}),
    )
    .await;
    f.complete(
        second.invocation_id,
        json!({
            "error": {
                "code": "blueprint.invalid",
                "message": format!("unit.units[0].desks[0].bindings[0].template: {hostile}")
            }
        }),
    )
    .await;
    f.record_turn(vec![third.clone()]).await;
    f.complete(third.invocation_id, json!({"application": "ok"}))
        .await;

    let view = f
        .admission
        .persistence()
        .step_view(f.owner_scope(), f.scope.execution.as_uuid())
        .await
        .unwrap()
        .unwrap();
    assert!(!view.truncated);
    assert!(!view.tool_calls.truncated);
    assert_eq!(view.tool_calls.calls.len(), 3);
    assert_eq!(
        view.tool_calls
            .calls
            .iter()
            .map(|c| (c.turn, c.ordinal, c.tool_id.as_str(), c.state.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (0, 0, "read_unit_blueprint", "completed"),
            (0, 1, "plan_blueprint", "completed"),
            (1, 0, "apply_blueprint", "completed"),
        ]
    );
    assert_eq!(
        view.tool_calls.calls[1].error_code.as_deref(),
        Some("blueprint.invalid")
    );
    assert!(
        view.tool_calls.calls[1]
            .error_message
            .as_deref()
            .is_some_and(|msg| msg.contains("unit.units[0].desks[0].bindings[0].template"))
    );

    let html = run_step_body(&StepBodyView {
        company_id: f.scope.company.as_uuid(),
        run: f.scope.run.as_uuid(),
        step: &view,
        calls: &Default::default(),
    });
    let output_at = html.find("Output").expect("Output section");
    let tools_at = html.find("Tool calls").expect("Tool calls section");
    assert!(tools_at > output_at, "Tool calls should follow Output");
    let read_at = html
        .find("read_unit_blueprint")
        .expect("first tool in HTML");
    let plan_at = html.find("plan_blueprint").expect("second tool in HTML");
    let apply_at = html.find("apply_blueprint").expect("third tool in HTML");
    assert!(
        read_at < plan_at && plan_at < apply_at,
        "tool calls must render in chronological order"
    );
    // Error code and message are rendered inline in the row before the Arguments disclosure.
    let err_at = html
        .find("blueprint.invalid: unit.units[0].desks[0].bindings[0].template:")
        .expect("inline error summary");
    let second_args_at = html[err_at..]
        .find(r#"<details data-run-disclosure="tool:0:1:arguments"><summary"#)
        .expect("disclosure after inline error");
    assert!(second_args_at > 0);
    for position in ["0:0", "0:1", "1:0"] {
        for field in ["arguments", "result"] {
            assert_eq!(
                html.matches(&format!(r#"data-run-disclosure="tool:{position}:{field}""#))
                    .count(),
                1
            );
        }
    }
    assert!(!html.contains(hostile), "hostile script must be escaped");
}

#[tokio::test]
async fn run_step_tool_calls_without_result_shows_state() {
    let mut f = ToolCallsFixture::new().await;
    let prepared_call = tool_call("plan_blueprint", json!({"target": "company"}));
    let pending_call = tool_call("apply_blueprint", json!({"target": "company"}));

    f.record_turn(vec![prepared_call.clone(), pending_call.clone()])
        .await;
    f.prepare(prepared_call.invocation_id).await;

    let view = f
        .admission
        .persistence()
        .step_view(f.owner_scope(), f.scope.execution.as_uuid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.tool_calls.calls.len(), 2);
    assert_eq!(view.tool_calls.calls[0].state, "prepared");
    assert_eq!(view.tool_calls.calls[0].result, None);
    assert!(!view.tool_calls.calls[0].result_truncated);
    assert_eq!(view.tool_calls.calls[1].state, "pending");
    assert_eq!(view.tool_calls.calls[1].result, None);

    let html = run_step_body(&StepBodyView {
        company_id: f.scope.company.as_uuid(),
        run: f.scope.run.as_uuid(),
        step: &view,
        calls: &Default::default(),
    });
    assert!(html.contains("prepared"));
    assert!(html.contains("pending"));
    assert!(html.contains("No result recorded yet."));
}

#[tokio::test]
async fn run_step_tool_calls_cuts_oversized_arguments_and_result_in_sql() {
    let mut f = ToolCallsFixture::new().await;
    let large_arg = "a".repeat(MAX_TOOL_CALL_FIELD_BYTES * 2);
    let large_detail = "é".repeat(MAX_TOOL_CALL_FIELD_BYTES);
    let call = tool_call("plan_blueprint", json!({"document": large_arg}));

    f.record_turn(vec![call.clone()]).await;
    f.complete(
        call.invocation_id,
        json!({
            "error": {
                "code": "blueprint.invalid",
                "message": "missing reply"
            },
            "detail": large_detail
        }),
    )
    .await;

    let view = f
        .admission
        .persistence()
        .step_view(f.owner_scope(), f.scope.execution.as_uuid())
        .await
        .unwrap()
        .unwrap();
    assert!(view.truncated, "StepView.truncated must reflect cut fields");
    assert!(!view.tool_calls.truncated);
    assert_eq!(view.tool_calls.calls.len(), 1);
    let entry = &view.tool_calls.calls[0];
    assert!(entry.arguments_truncated);
    assert!(entry.arguments.len() <= MAX_TOOL_CALL_FIELD_BYTES);
    assert!(entry.result_truncated);
    assert!(
        entry
            .result
            .as_ref()
            .is_some_and(|text| text.len() <= MAX_TOOL_CALL_FIELD_BYTES)
    );
    assert_eq!(entry.error_code.as_deref(), Some("blueprint.invalid"));
    assert_eq!(entry.error_message.as_deref(), Some("missing reply"));

    let html = run_step_body(&StepBodyView {
        company_id: f.scope.company.as_uuid(),
        run: f.scope.run.as_uuid(),
        step: &view,
        calls: &Default::default(),
    });
    assert!(html.contains("Arguments (prefix)"));
    assert!(html.contains("Result (prefix)"));
    assert!(html.contains("Prefix shown (cut at 4 KiB)."));
    assert!(html.contains("Some tool call payloads here are cut at 4 KiB."));
    assert!(
        !html.contains("Some lists here are cut at 50 entries."),
        "payload-only truncation must not claim a list was cut at 50 entries"
    );
    assert!(html.contains("blueprint.invalid: missing reply"));
}

#[tokio::test]
async fn run_step_tool_calls_over_max_step_items_sets_truncated() {
    let mut f = ToolCallsFixture::new().await;
    let total = (MAX_STEP_ITEMS as usize) + 2;
    // 4 turns x 13 calls = 52 calls (within the DB check bounds of 16 turns and 64 invocations).
    let mut created = 0usize;
    while created < total {
        let batch_len = (total - created).min(13);
        let calls: Vec<SavedToolCall> = (0..batch_len)
            .map(|offset| {
                let idx = created + offset;
                tool_call(&format!("tool_{idx:02}"), json!({"index": idx}))
            })
            .collect();
        f.record_turn(calls.clone()).await;
        for call in calls {
            f.complete(call.invocation_id, json!({"ok": true})).await;
        }
        created += batch_len;
    }

    let view = f
        .admission
        .persistence()
        .step_view(f.owner_scope(), f.scope.execution.as_uuid())
        .await
        .unwrap()
        .unwrap();
    assert!(view.tool_calls.truncated);
    assert!(view.truncated);
    assert_eq!(view.tool_calls.calls.len(), MAX_STEP_ITEMS as usize);
    assert_eq!(view.tool_calls.calls[0].tool_id, "tool_00");
    assert_eq!(
        view.tool_calls.calls[(MAX_STEP_ITEMS - 1) as usize].tool_id,
        format!("tool_{:02}", MAX_STEP_ITEMS - 1)
    );

    let html = run_step_body(&StepBodyView {
        company_id: f.scope.company.as_uuid(),
        run: f.scope.run.as_uuid(),
        step: &view,
        calls: &Default::default(),
    });
    assert!(html.contains("Tool calls cut at 50 entries."));
}

#[tokio::test]
async fn run_step_tool_calls_restricted_viewer_gets_no_trail_and_skips_query() {
    let mut f = ToolCallsFixture::new().await;
    let call = tool_call("plan_blueprint", json!({"secret": "classified-payload"}));
    f.record_turn(vec![call.clone()]).await;
    f.complete(
        call.invocation_id,
        json!({"error": {"code": "blueprint.invalid", "message": "classified-error"}}),
    )
    .await;

    let restricted = f.add_member_at_level(AccessLevel::PUBLIC).await;
    let mut raise_tx = f.admission.persistence().pool().begin().await.unwrap();
    crate::adapters::persistence::workflow::knowledge::raise_content_level_on(
        &mut raise_tx,
        f.scope.company,
        f.scope.run,
        AccessLevel::L5,
    )
    .await
    .unwrap();
    raise_tx.commit().await.unwrap();

    let execution = f.scope.execution.as_uuid();
    let restricted_scope = RunReadScope {
        company: f.scope.company,
        run: f.scope.run,
        viewer: restricted,
    };
    let before =
        crate::adapters::persistence::workflow::run_view_calls::step_tool_calls_query_count(
            execution,
        );
    let restricted_view = f
        .admission
        .persistence()
        .step_view(restricted_scope, execution)
        .await
        .unwrap()
        .unwrap();
    let after_restricted =
        crate::adapters::persistence::workflow::run_view_calls::step_tool_calls_query_count(
            execution,
        );
    assert_eq!(
        after_restricted, before,
        "restricted step_view must not run the step_tool_calls query"
    );
    assert!(restricted_view.payload_restricted);
    assert!(restricted_view.tool_calls.calls.is_empty());
    assert!(!restricted_view.tool_calls.truncated);
    let restricted_html = run_step_body(&StepBodyView {
        company_id: f.scope.company.as_uuid(),
        run: f.scope.run.as_uuid(),
        step: &restricted_view,
        calls: &Default::default(),
    });
    assert!(restricted_html.contains("Restricted run content"));
    assert!(!restricted_html.contains("classified-payload"));
    assert!(!restricted_html.contains("classified-error"));

    // Verify the owner (unrestricted) runs the query once and loads the trail, and that
    // StepView::project clears it if visibility is later revoked mid-read.
    let mut owner_view = f
        .admission
        .persistence()
        .step_view(f.owner_scope(), execution)
        .await
        .unwrap()
        .unwrap();
    let after_owner =
        crate::adapters::persistence::workflow::run_view_calls::step_tool_calls_query_count(
            execution,
        );
    assert_eq!(after_owner, before + 1);
    assert!(!owner_view.payload_restricted);
    assert_eq!(owner_view.tool_calls.calls.len(), 1);
    owner_view.project(crate::application::knowledge::PayloadVisibility {
        viewer: AccessLevel::PUBLIC,
        content: AccessLevel::L5,
    });
    assert!(owner_view.payload_restricted);
    assert!(owner_view.tool_calls.calls.is_empty());
}
