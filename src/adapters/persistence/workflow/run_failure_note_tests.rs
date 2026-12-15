//! `run_failure_note_` (`plan/.archive/agent-builder-debugging/04-failure-note-in-thread.md`):
//! DB-backed verification for thread failure notes:
//! - a root run with a thread that fails writes exactly one `system_event` with step and code;
//! - the last tool error appears when present and the audience may see it, and is omitted
//!   (without reading the checkpoint) otherwise;
//! - a run without a thread, and a failed child run (even on a thread), write nothing;
//! - a retry that fails again writes a second note (without stale tool errors from attempt 1),
//!   and a retry that succeeds leaves earlier notes untouched;
//! - concurrent failure settlement and cancellation (and competing failure settlements) write
//!   at most one note between them.
use tokio::sync::Barrier;

use super::channel_call_support::*;
use super::goal_trail_tests::on_thread;
use super::support::{admitted_as, lease, new_channel};
use super::*;
use crate::application::workflow::activation::{ActivationRequest, WorkflowJobId};
use crate::application::workflow::agent::AgentToolObservation;
use crate::application::workflow::channel_call::ChannelCallDispatch;
use crate::application::workflow::completion::WorkflowCompletion;
use crate::application::workflow::lease::{
    ClaimedWorkflow, FencedWorkflowResult, LeaseReleaseCause, WorkflowFailure, WorkflowLeases,
    WorkflowWorkerId,
};
use crate::domain::workflow::{FailureClass, FailureCode, RetrySafety, StepFailure};
use crate::entities::access_level::AccessLevel;
use crate::entities::agent_capability::AgentBuiltinTool;
use crate::entities::harness::HarnessKind;
use crate::entities::value_objects::ToolId;
use crate::services::harness::runs::{
    ExecutionReservation, InvocationId, ModelRequestId, ModelReservation, Mutation,
    RigExecutionPolicy, RunCheckpoint, RunIdentity, SavedModelTurn, SavedToolCall,
    TokenUsageSource,
};
use serde_json::{Value, json};

#[derive(Debug, sqlx::FromRow)]
struct NoteRow {
    entry_kind: String,
    role: String,
    direction: String,
    audience: String,
    clean_text_body: String,
    access_level: i16,
}

async fn create_unit(s: &CallSetup, parent: Uuid, slug: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO departments(id, company_id, parent_id, name, slug, created_by) \
         VALUES($1, $2, $3, $4, $5, '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(id)
    .bind(s.company().as_uuid())
    .bind(parent)
    .bind(slug)
    .bind(slug)
    .execute(s.pool())
    .await
    .unwrap();
    id
}

async fn desk_in_unit(s: &CallSetup, unit: Uuid, slug: &str) -> Uuid {
    let desk = new_channel(&s.tool.fixture, slug).await;
    sqlx::query(
        "UPDATE channels SET enabled = true, access_mode = 'members', department_id = $2 WHERE id = $1",
    )
    .bind(desk)
    .bind(unit)
    .execute(s.pool())
    .await
    .unwrap();
    desk
}

async fn create_thread(s: &CallSetup, desk: Uuid, subject: &str) -> Uuid {
    let thread = Uuid::new_v4();
    sqlx::query("INSERT INTO threads(id, company_id, channel_id, subject) VALUES($1, $2, $3, $4)")
        .bind(thread)
        .bind(s.company().as_uuid())
        .bind(desk)
        .bind(subject)
        .execute(s.pool())
        .await
        .unwrap();
    thread
}

async fn add_thread_reader(
    s: &CallSetup,
    root: Uuid,
    desk: Uuid,
    thread: Uuid,
    level: AccessLevel,
) {
    let user_id = Uuid::new_v4();
    let principal_id = Uuid::new_v4();
    let tag = Uuid::new_v4().simple().to_string();
    let mut tx = s.pool().begin().await.unwrap();
    sqlx::query("INSERT INTO users(id, username, email) VALUES($1, $2, $3)")
        .bind(user_id)
        .bind(format!("fnreader-{tag}"))
        .bind(format!("fnreader-{tag}@example.test"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO principals(id, company_id, kind, user_id, display_label) \
         VALUES($1, $2, 'person', $3, 'Thread Reader')",
    )
    .bind(principal_id)
    .bind(s.company().as_uuid())
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members(company_id, department_id, principal_id, access_level) \
         VALUES($1, $2, $3, $4)",
    )
    .bind(s.company().as_uuid())
    .bind(root)
    .bind(principal_id)
    .bind(level.as_i16())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_principals(company_id, channel_id, thread_id, principal_id, role) \
         VALUES($1, $2, $3, $4, 'participant')",
    )
    .bind(s.company().as_uuid())
    .bind(desk)
    .bind(thread)
    .bind(principal_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn admit_and_claim(
    s: &CallSetup,
    association: RelatedAssociation,
    key: &str,
) -> ClaimedWorkflow {
    let scope = admitted_as(&s.tool.fixture, s.tool.target, association, key).await;
    s.p()
        .claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .unwrap()
}

async fn system_event_notes(s: &CallSetup, thread: Uuid) -> Vec<NoteRow> {
    system_event_notes_on(s.pool(), s.company(), thread).await
}

async fn system_event_notes_on(
    pool: &sqlx::PgPool,
    company: CompanyId,
    thread: Uuid,
) -> Vec<NoteRow> {
    sqlx::query_as(
        "SELECT entry.entry_kind, message.role, message.direction, message.audience, \
                message.clean_text_body, message.access_level::smallint AS access_level \
           FROM thread_messages AS entry \
           JOIN messages AS message \
             ON message.company_id = entry.company_id AND message.id = entry.message_id \
          WHERE entry.company_id = $1 \
            AND entry.thread_id = $2 \
            AND entry.entry_kind = 'system_event' \
          ORDER BY entry.created_at ASC, message.id ASC",
    )
    .bind(company.as_uuid())
    .bind(thread)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn step_id_of(s: &CallSetup, scope: ActivationRequest) -> String {
    sqlx::query_scalar(
        "SELECT step_id FROM workflow_executions WHERE company_id = $1 AND run_id = $2 AND id = $3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap()
}

async fn seed_checkpoint_tool_calls(
    s: &CallSetup,
    claim: &ClaimedWorkflow,
    calls: &[(&str, Value, Value)],
) {
    let fence = claim.fence;
    let scope = fence.scope;
    let mut checkpoint = RunCheckpoint::new(
        RunIdentity {
            company_id: scope.company.as_uuid(),
            task_id: scope.job.0,
            agent_id: s.tool.agent,
            harness: HarnessKind::Rig,
            provider: "openai".into(),
            model: "fixture".into(),
            response_contract: None,
            capability_fingerprint: "c".repeat(64),
        },
        "create test department".into(),
        RigExecutionPolicy::default(),
    )
    .unwrap();
    let prepared = json!({
        "history": null,
        "selection": {
            "agent": {
                "agent_id": s.tool.agent,
                "tools": [],
                "skills": [],
                "model": {"provider": "openai", "model": "fixture", "max_output_tokens": 512}
            },
            "skills": []
        }
    });
    let row = json!({
        "id": checkpoint.run_id.0,
        "company_id": scope.company.as_uuid(),
        "task_id": scope.job.0,
        "agent_id": s.tool.agent,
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
        "INSERT INTO task_harness_runs SELECT (jsonb_populate_record(NULL::task_harness_runs, $1)).*",
    )
    .bind(row)
    .execute(s.pool())
    .await
    .unwrap();

    let persist = |cp: &RunCheckpoint, model_req: Option<Uuid>| {
        let pool = s.pool().clone();
        let revision = cp.revision.0 as i64;
        let cp_json = serde_json::to_value(cp).unwrap();
        let run_id = cp.run_id.0;
        let (generation, worker_id, attempt) = match model_req {
            Some(_) => (
                Some(fence.generation.0),
                Some(fence.worker.0),
                Some(fence.attempt.0),
            ),
            None => (None, None, None),
        };
        async move {
            sqlx::query(
                "UPDATE task_harness_runs \
                    SET revision = $2, checkpoint = $3, model_request_id = $4, \
                        model_generation = $5, model_worker_id = $6, model_attempt = $7 \
                  WHERE id = $1",
            )
            .bind(run_id)
            .bind(revision)
            .bind(cp_json)
            .bind(model_req)
            .bind(generation)
            .bind(worker_id)
            .bind(attempt)
            .execute(&pool)
            .await
            .unwrap();
        }
    };

    checkpoint = checkpoint
        .apply(Mutation::Execution(ExecutionReservation {
            generation: fence.generation.0,
            allowance_ms: 60_000,
            started_at: chrono::Utc::now(),
            replayed_invocations: 0,
        }))
        .unwrap()
        .0;
    persist(&checkpoint, None).await;

    for (index, (tool_id, args, result)) in calls.iter().enumerate() {
        let req_id = ModelRequestId(Uuid::new_v4());
        let invocation_id = InvocationId(Uuid::new_v4());
        let call = SavedToolCall {
            invocation_id,
            call_id: format!("call_{index}_{}", invocation_id.0.simple()),
            item_id: None,
            tool_id: ToolId::from(*tool_id),
            arguments: args.clone(),
        };
        checkpoint = checkpoint
            .apply(Mutation::Reserve(ModelReservation {
                repair: None,
                request_id: req_id,
                input_tokens: 100,
                output_tokens: 40,
            }))
            .unwrap()
            .0;
        persist(&checkpoint, Some(req_id.0)).await;

        checkpoint = checkpoint
            .apply(Mutation::Model(SavedModelTurn {
                token_usage_source: TokenUsageSource::Reported,
                invalid_response: None,
                request_id: req_id,
                text: String::new(),
                calls: vec![call],
                continuation: Vec::new(),
                input_tokens: 100,
                output_tokens: 40,
            }))
            .unwrap()
            .0;
        persist(&checkpoint, None).await;

        checkpoint = checkpoint
            .apply(Mutation::Prepare(invocation_id))
            .unwrap()
            .0;
        persist(&checkpoint, None).await;

        checkpoint = checkpoint
            .apply(Mutation::Result(invocation_id, result.clone()))
            .unwrap()
            .0;
        persist(&checkpoint, None).await;
    }
}

async fn release_terminal_failure(s: &CallSetup, claim: &ClaimedWorkflow, code: &str) -> bool {
    s.p()
        .release_io(
            claim.fence,
            lease(),
            LeaseReleaseCause::Classified(WorkflowFailure {
                failure: StepFailure::new(
                    FailureClass::Terminal,
                    FailureCode::parse(code).unwrap(),
                    None,
                )
                .unwrap(),
                safety: RetrySafety::SafeToRetry,
            }),
        )
        .await
        .unwrap()
}

async fn cancel_command(s: &CallSetup, scope: ActivationRequest, key: &str) -> CancelCommand {
    let (actor_id, revision): (Uuid, i64) = sqlx::query_as(
        "SELECT actor_id, revision FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    CancelCommand {
        actor: WorkflowActor::authenticated(actor_id).unwrap(),
        command_key: IdempotencyKey::parse(key).unwrap(),
        company_id: scope.company,
        run_id: scope.run,
        expected_revision: RunRevision(u64::try_from(revision).unwrap()),
    }
}

async fn retry_command(s: &CallSetup, scope: ActivationRequest, key: &str) -> RetryCommand {
    let cancel = cancel_command(s, scope, key).await;
    RetryCommand {
        company_id: cancel.company_id,
        actor: cancel.actor,
        run_id: cancel.run_id,
        expected_revision: cancel.expected_revision,
        command_key: cancel.command_key,
    }
}

#[tokio::test]
async fn run_failure_note_root_run_with_thread_writes_one_system_event_with_step_and_code() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "note-basic").await;
    let desk = desk_in_unit(&s, unit, "note-basic-desk").await;
    let thread = create_thread(&s, desk, "Build support desk").await;

    let claim = admit_and_claim(&s, on_thread(desk, thread), "fn-root-basic").await;
    let step = step_id_of(&s, claim.fence.scope).await;
    assert!(release_terminal_failure(&s, &claim, "agent.budget").await);

    let notes = system_event_notes(&s, thread).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].entry_kind, "system_event");
    assert_eq!(notes[0].role, "system");
    assert_eq!(notes[0].direction, "outbound");
    assert_eq!(notes[0].audience, "internal_only");
    assert_eq!(notes[0].access_level, AccessLevel::PUBLIC.as_i16());
    assert_eq!(
        notes[0].clean_text_body,
        format!("Run failed at step {step}: agent.budget.")
    );
}

/// fix-review 1.6: an error the model recovered from is not why the run failed. When the final
/// model turn's call succeeded, the note names the code and no tool error.
#[tokio::test]
async fn run_failure_note_omits_an_error_the_model_recovered_from() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "note-recovered").await;
    let desk = desk_in_unit(&s, unit, "note-recovered-desk").await;
    let thread = create_thread(&s, desk, "Recovered thread").await;
    add_thread_reader(&s, root, desk, thread, AccessLevel::L2).await;

    let claim = admit_and_claim(&s, on_thread(desk, thread), "fn-recovered").await;
    let step = step_id_of(&s, claim.fence.scope).await;
    seed_checkpoint_tool_calls(
        &s,
        &claim,
        &[
            (
                "plan_blueprint",
                json!({"document": {}}),
                json!({"error": {"code": "blueprint.invalid", "message": "an early refusal"}}),
            ),
            (
                "plan_blueprint",
                json!({"document": {"unit": {}}}),
                json!({"plan": "accepted"}),
            ),
        ],
    )
    .await;
    assert!(release_terminal_failure(&s, &claim, "workflow.run_deadline").await);

    let notes = system_event_notes(&s, thread).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(
        notes[0].clean_text_body,
        format!("Run failed at step {step}: workflow.run_deadline.")
    );
}

#[tokio::test]
async fn run_failure_note_includes_last_tool_error_when_audience_allows_and_omits_otherwise() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "note-kl").await;
    let desk = desk_in_unit(&s, unit, "note-kl-desk").await;
    let thread_allowed = create_thread(&s, desk, "Allowed thread").await;
    add_thread_reader(&s, root, desk, thread_allowed, AccessLevel::L2).await;

    // 1. Run at L2 (<= thread audience L2) with two error calls: includes only the LAST tool error
    //    and stamps access_level = L2.
    let allowed = admit_and_claim(&s, on_thread(desk, thread_allowed), "fn-kl-allowed").await;
    let step = step_id_of(&s, allowed.fence.scope).await;
    let mut rtx = s.pool().begin().await.unwrap();
    super::knowledge::raise_content_level_on(
        &mut rtx,
        s.company(),
        allowed.fence.scope.run,
        AccessLevel::L2,
    )
    .await
    .unwrap();
    rtx.commit().await.unwrap();
    seed_checkpoint_tool_calls(
        &s,
        &allowed,
        &[
            (
                "list_units",
                json!({}),
                json!({"error": {"code": "old.error", "message": "stale earlier error"}}),
            ),
            (
                "plan_blueprint",
                json!({"document": {}}),
                json!({"error": {"code": "blueprint.invalid", "message": "unit.units[0].desks[0].bindings[0].template: expected struct TemplateBindingSpec"}}),
            ),
        ],
    )
    .await;
    assert!(release_terminal_failure(&s, &allowed, "agent.budget").await);

    let notes_allowed = system_event_notes(&s, thread_allowed).await;
    assert_eq!(notes_allowed.len(), 1, "{notes_allowed:?}");
    assert_eq!(notes_allowed[0].access_level, AccessLevel::L2.as_i16());
    assert_eq!(
        notes_allowed[0].clean_text_body,
        format!(
            "Run failed at step {step}: agent.budget. Last tool error: plan_blueprint blueprint.invalid — unit.units[0].desks[0].bindings[0].template: expected struct TemplateBindingSpec."
        )
    );
    assert!(!notes_allowed[0].clean_text_body.contains("old.error"));

    // 2. Run whose content_level rises above thread audience L2 (e.g. L5 after a lower-clearance
    //    reader joins the thread): omits tool error completely, stamps Public, and skips the
    //    checkpoint query altogether.
    let thread_join = create_thread(&s, desk, "Reader joined lower").await;
    add_thread_reader(&s, root, desk, thread_join, AccessLevel::L5).await;
    let restricted = admit_and_claim(&s, on_thread(desk, thread_join), "fn-kl-restricted").await;
    let restricted_step = step_id_of(&s, restricted.fence.scope).await;
    let mut rtx = s.pool().begin().await.unwrap();
    super::knowledge::raise_content_level_on(
        &mut rtx,
        s.company(),
        restricted.fence.scope.run,
        AccessLevel::L5,
    )
    .await
    .unwrap();
    rtx.commit().await.unwrap();
    seed_checkpoint_tool_calls(
        &s,
        &restricted,
        &[(
            "plan_blueprint",
            json!({}),
            json!({"error": {"code": "secret.code", "message": "classified-secret-detail"}}),
        )],
    )
    .await;
    // Lower-clearance L2 human joins the thread before the run fails, dropping audience to L2.
    add_thread_reader(&s, root, desk, thread_join, AccessLevel::L2).await;
    assert!(release_terminal_failure(&s, &restricted, "agent.budget").await);

    let notes_restricted = system_event_notes(&s, thread_join).await;
    assert_eq!(notes_restricted.len(), 1, "{notes_restricted:?}");
    assert_eq!(
        notes_restricted[0].access_level,
        AccessLevel::PUBLIC.as_i16()
    );
    assert_eq!(
        notes_restricted[0].clean_text_body,
        format!("Run failed at step {restricted_step}: agent.budget.")
    );
    assert!(
        !notes_restricted[0]
            .clean_text_body
            .contains("classified-secret-detail")
    );
    assert_eq!(
        super::run_failure_note::test_hooks::checkpoint_query_count(
            restricted.fence.scope.run.as_uuid()
        ),
        0,
        "checkpoint must not be queried when thread audience is below run content_level"
    );
}

#[tokio::test]
async fn run_failure_note_skips_run_without_thread_and_failed_child_run() {
    let s = Box::pin(CallSetup::new()).await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "note-skip").await;
    let desk = desk_in_unit(&s, unit, "note-skip-desk").await;

    // 1. Root run with no thread_id writes zero system_event messages.
    let no_thread = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "fn-no-thread",
    )
    .await;
    assert!(release_terminal_failure(&s, &no_thread, "agent.budget").await);
    let system_events_after_no_thread: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages WHERE company_id = $1 AND entry_kind = 'system_event'",
    )
    .bind(s.company().as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(system_events_after_no_thread, 0);

    // 2. Real channel.call child run (parent_run_id IS NOT NULL, thread_id IS NOT NULL) that fails
    //    via deadline expiry writes nothing on its thread (reported by its parent instead).
    let parent_thread = create_thread(&s, desk, "Parent thread").await;
    let parent = admit_and_claim(&s, on_thread(desk, parent_thread), "fn-parent").await;
    let saved = s
        .tool
        .channel_call(&s.arguments("Check customer"), &parent)
        .await;
    let observation = s.p().call_channel(parent.fence, saved).await.unwrap();
    assert!(matches!(observation, AgentToolObservation::Parked(_)));

    let (child_run, child_thread, child_exec, child_job): (Uuid, Uuid, Uuid, Uuid) =
        sqlx::query_as(
            "SELECT run.id, run.thread_id, execution.id, job.id \
           FROM workflow_runs AS run \
           JOIN workflow_executions AS execution \
             ON execution.company_id = run.company_id AND execution.run_id = run.id \
           JOIN background_tasks AS job \
             ON job.company_id = execution.company_id AND job.workflow_execution_id = execution.id \
          WHERE run.company_id = $1 AND run.parent_run_id = $2",
        )
        .bind(s.company().as_uuid())
        .bind(parent.fence.scope.run.as_uuid())
        .fetch_one(s.pool())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_runs \
            SET created_at = clock_timestamp() - interval '2 minutes', \
                deadline = clock_timestamp() - interval '1 minute' \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(child_run)
    .execute(s.pool())
    .await
    .unwrap();

    let mut tx = s.pool().begin().await.unwrap();
    let expired = super::maintenance::expire_on(
        &mut tx,
        ActivationRequest {
            company: s.company(),
            run: RunId::new(child_run),
            execution: ExecutionId::new(child_exec),
            job: WorkflowJobId(child_job),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(expired, "child run must expire into failed state");

    assert!(
        system_event_notes(&s, child_thread).await.is_empty(),
        "failed child run must not write a failure note to its thread"
    );
    assert!(
        system_event_notes(&s, parent_thread).await.is_empty(),
        "parent thread must not receive a failure note while parent is still waiting"
    );
}

#[tokio::test]
async fn run_failure_note_retry_failing_again_writes_second_note_and_retry_succeeding_keeps_first()
{
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "note-retry").await;
    let desk = desk_in_unit(&s, unit, "note-retry-desk").await;
    let thread = create_thread(&s, desk, "Retry thread").await;

    let first = admit_and_claim(&s, on_thread(desk, thread), "fn-retry").await;
    let scope = first.fence.scope;
    let step = step_id_of(&s, scope).await;
    // Allow retries after operator retry_run reopens the job.
    sqlx::query("UPDATE background_tasks SET max_retries = 3 WHERE company_id = $1 AND id = $2")
        .bind(scope.company.as_uuid())
        .bind(scope.job.0)
        .execute(s.pool())
        .await
        .unwrap();

    // Attempt 1 fails with a tool error -> 1st note includes attempt 1's tool error.
    seed_checkpoint_tool_calls(
        &s,
        &first,
        &[(
            "plan_blueprint",
            json!({}),
            json!({"error": {"code": "blueprint.invalid", "message": "attempt-1-err"}}),
        )],
    )
    .await;
    assert!(release_terminal_failure(&s, &first, "provider.rejected").await);
    let after_first = system_event_notes(&s, thread).await;
    assert_eq!(after_first.len(), 1, "{after_first:?}");
    assert!(after_first[0].clean_text_body.contains("attempt-1-err"));

    // Retry #1 fails before persist_on (workflow_attempt remains 1 on the shared 1:1 execution
    // checkpoint while attempt_number is now 2): writes a 2nd note that still preserves the
    // checkpoint's last tool error.
    let retry_1 = retry_command(&s, scope, "fn-retry-cmd-1").await;
    assert!(matches!(
        s.p().retry(retry_1).await.unwrap(),
        RetryResult::Applied { .. }
    ));
    let second = s
        .p()
        .claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .expect("retried attempt 2 should claim");
    assert!(release_terminal_failure(&s, &second, "provider.rejected").await);

    let after_second = system_event_notes(&s, thread).await;
    assert_eq!(after_second.len(), 2, "{after_second:?}");
    assert_eq!(
        after_second[1].clean_text_body,
        format!(
            "Run failed at step {step}: provider.rejected. Last tool error: plan_blueprint blueprint.invalid — attempt-1-err."
        ),
        "resumed attempt failing before persist_on must preserve the step checkpoint's last tool error"
    );

    // Retry #2 succeeds -> earlier notes remain untouched (still 2).
    let retry_2 = retry_command(&s, scope, "fn-retry-cmd-2").await;
    assert!(matches!(
        s.p().retry(retry_2).await.unwrap(),
        RetryResult::Applied { .. }
    ));
    let third = s
        .p()
        .claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .expect("retried attempt 3 should claim");
    let committed = s
        .p()
        .complete_io(FencedWorkflowResult {
            fence: third.fence,
            output: json!("ok"),
            policy: lease(),
        })
        .await
        .unwrap();
    assert!(committed.is_some());

    let after_success = system_event_notes(&s, thread).await;
    assert_eq!(after_success.len(), 2, "{after_success:?}");
    assert_eq!(
        after_success[0].clean_text_body,
        after_first[0].clean_text_body
    );
    assert_eq!(
        after_success[1].clean_text_body,
        after_second[1].clean_text_body
    );
}

#[tokio::test]
async fn run_failure_note_competing_failure_settlement_and_cancellation_write_at_most_one_note() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "note-race").await;
    let desk = desk_in_unit(&s, unit, "note-race-desk").await;

    // 1. Live Barrier races between failure settlement (`release_io`) and cancellation (`cancel`).
    for round in 0..3 {
        let thread = create_thread(&s, desk, &format!("Race thread {round}")).await;
        let claim = admit_and_claim(&s, on_thread(desk, thread), &format!("fn-race-{round}")).await;
        let cmd = cancel_command(&s, claim.fence.scope, &format!("fn-cancel-{round}")).await;
        let barrier = Barrier::new(2);
        let settle_fut = async {
            barrier.wait().await;
            release_terminal_failure(&s, &claim, "agent.budget").await
        };
        let cancel_fut = async {
            barrier.wait().await;
            s.p().cancel(cmd).await.unwrap()
        };
        let (settled, cancelled) = tokio::join!(settle_fut, cancel_fut);
        let state: String =
            sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
                .bind(s.company().as_uuid())
                .bind(claim.fence.scope.run.as_uuid())
                .fetch_one(s.pool())
                .await
                .unwrap();
        let notes = system_event_notes(&s, thread).await;
        if state == "failed" {
            assert!(settled, "failed winner must have settled");
            assert!(
                !matches!(cancelled, CancelResult::Applied { .. }),
                "cancel must not apply after failure settled: {cancelled:?}"
            );
            assert_eq!(notes.len(), 1, "failed winner writes exactly 1 note");
        } else {
            assert_eq!(state, "cancelled");
            assert!(!settled, "losing failure settlement must return false");
            assert!(matches!(cancelled, CancelResult::Applied { .. }));
            assert_eq!(notes.len(), 0, "cancelled winner writes 0 failure notes");
        }
    }

    // 2. Competing failure settlements (`release_io` vs deadline `expire_on`) write strictly 1 note.
    let thread_fail_race = create_thread(&s, desk, "Dual failure race").await;
    let claim = admit_and_claim(&s, on_thread(desk, thread_fail_race), "fn-dual-fail-race").await;
    let scope = claim.fence.scope;
    sqlx::query(
        "UPDATE workflow_runs \
            SET created_at = clock_timestamp() - interval '2 minutes', \
                deadline = clock_timestamp() - interval '1 minute' \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .execute(s.pool())
    .await
    .unwrap();
    let barrier = Barrier::new(2);
    let settle_fut = async {
        barrier.wait().await;
        release_terminal_failure(&s, &claim, "agent.budget").await
    };
    let expire_fut = async {
        barrier.wait().await;
        let mut tx = s.pool().begin().await.unwrap();
        let ok = super::maintenance::expire_on(&mut tx, scope).await.unwrap();
        tx.commit().await.unwrap();
        ok
    };
    let (settled, expired) = tokio::join!(settle_fut, expire_fut);
    assert!(
        settled ^ expired,
        "exactly one failure claimant must win: settled={settled}, expired={expired}"
    );
    let notes = system_event_notes(&s, thread_fail_race).await;
    assert_eq!(
        notes.len(),
        1,
        "competing failure settlements must write strictly 1 note: {notes:?}"
    );
}

#[tokio::test]
async fn run_failure_note_private_agent_direct_thread_commits_outbound_system_event() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let agent_principal = crate::entities::transport::PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
            .bind(s.company().as_uuid())
            .bind(s.tool.agent)
            .fetch_one(s.pool())
            .await
            .unwrap(),
    );
    // Explicitly confirm the target agent principal is private (open_to_public = false), which is
    // the exact shape guarded by private_agent_notice_message_guard on inbound system messages.
    sqlx::query("UPDATE principals SET open_to_public = false WHERE company_id = $1 AND id = $2")
        .bind(s.company().as_uuid())
        .bind(agent_principal.as_uuid())
        .execute(s.pool())
        .await
        .unwrap();

    let thread = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads(id, company_id, principal_id, subject) VALUES($1, $2, $3, 'Private direct')",
    )
    .bind(thread)
    .bind(s.company().as_uuid())
    .bind(agent_principal.as_uuid())
    .execute(s.pool())
    .await
    .unwrap();

    let assoc = RelatedAssociation::Thread {
        target: crate::entities::address::AddressTarget::Principal(agent_principal),
        thread_id: RelatedThreadId::new(thread),
    };
    let claim = admit_and_claim(&s, assoc, "fn-private-direct").await;
    let step = step_id_of(&s, claim.fence.scope).await;
    assert!(release_terminal_failure(&s, &claim, "agent.budget").await);

    let notes = system_event_notes(&s, thread).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].entry_kind, "system_event");
    assert_eq!(notes[0].role, "system");
    assert_eq!(notes[0].direction, "outbound");
    assert_eq!(
        notes[0].clean_text_body,
        format!("Run failed at step {step}: agent.budget.")
    );
}

#[tokio::test]
async fn run_failure_note_final_error_end_route_writes_note_without_escalation() {
    use crate::adapters::persistence::workflow::tests::binding_tests::BindingFixture;

    let mut source: Value =
        serde_json::from_str(&registry::example("context.history").unwrap().source).unwrap();
    source["input_schema"] = json!(true);
    source["steps"]["start"]["with"]["max_tokens"] = json!({"literal": 512});
    source["steps"]["start"]["routes"]["error"] = json!("$end");

    let binding = BindingFixture::from_source(source).await;
    let configured = binding
        .service()
        .configure(binding.request(None))
        .await
        .unwrap();
    binding
        .service()
        .activate(SetBindingActivity {
            target: binding.target,
            expected: configured.revision,
        })
        .await
        .unwrap();
    let p = &binding.fixture.persistence;
    let company = binding.target.company;
    let desk = new_channel(&binding.fixture, "final-err-desk").await;
    let thread = Uuid::new_v4();
    sqlx::query("INSERT INTO threads(id, company_id, channel_id, subject) VALUES($1, $2, $3, 'Final error $end')")
        .bind(thread)
        .bind(company.as_uuid())
        .bind(desk)
        .execute(p.pool())
        .await
        .unwrap();

    let scope = admitted_as(
        &binding.fixture,
        binding.target,
        on_thread(desk, thread),
        "fn-final-err-end",
    )
    .await;
    let claim = p
        .claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .expect("claim should succeed");

    let released = p
        .release_io(
            claim.fence,
            lease(),
            LeaseReleaseCause::Classified(WorkflowFailure {
                failure: StepFailure::new(
                    FailureClass::Terminal,
                    FailureCode::parse("provider.rejected").unwrap(),
                    None,
                )
                .unwrap(),
                safety: RetrySafety::SafeToRetry,
            }),
        )
        .await
        .unwrap();
    assert!(released);

    let (run_state, committed_route): (String, Option<String>) = sqlx::query_as(
        "SELECT run.state, execution.committed_route \
           FROM workflow_runs AS run \
           JOIN workflow_executions AS execution \
             ON execution.company_id = run.company_id AND execution.id = run.terminal_execution_id \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(run_state, "failed");
    assert_eq!(committed_route.as_deref(), Some("final_error"));

    let notes = system_event_notes_on(p.pool(), company, thread).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(
        notes[0].clean_text_body,
        "Run failed at step start: provider.rejected."
    );
    let escalations: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_escalation_cases WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        escalations, 0,
        "final_error: $end must continue to suppress the escalation ladder"
    );
}

#[tokio::test]
async fn run_failure_note_pending_expiry_after_retryable_attempt_uses_terminal_code() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "note-pending-exp").await;
    let desk = desk_in_unit(&s, unit, "note-pending-exp-desk").await;
    let thread = create_thread(&s, desk, "Pending expiry after retryable").await;

    let first = admit_and_claim(&s, on_thread(desk, thread), "fn-pending-exp").await;
    let scope = first.fence.scope;
    let step = step_id_of(&s, scope).await;
    sqlx::query("UPDATE background_tasks SET max_retries = 3 WHERE company_id = $1 AND id = $2")
        .bind(scope.company.as_uuid())
        .bind(scope.job.0)
        .execute(s.pool())
        .await
        .unwrap();

    // Attempt 1 fails with a retryable code, returning the job to pending (run still running).
    let released = s
        .p()
        .release_io(
            first.fence,
            lease(),
            LeaseReleaseCause::Classified(WorkflowFailure {
                failure: StepFailure::new(
                    FailureClass::Retryable,
                    FailureCode::parse("workflow.operation_deadline").unwrap(),
                    None,
                )
                .unwrap(),
                safety: RetrySafety::SafeToRetry,
            }),
        )
        .await
        .unwrap();
    assert!(released);
    assert!(system_event_notes(&s, thread).await.is_empty());

    // Now the run expires while the job is pending -> must report workflow.run_deadline, NOT
    // attempt 1's stale retryable workflow.operation_deadline.
    sqlx::query(
        "UPDATE workflow_runs \
            SET created_at = clock_timestamp() - interval '2 minutes', \
                deadline = clock_timestamp() - interval '1 minute' \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .execute(s.pool())
    .await
    .unwrap();
    let mut tx = s.pool().begin().await.unwrap();
    let expired = super::maintenance::expire_on(&mut tx, scope).await.unwrap();
    tx.commit().await.unwrap();
    assert!(expired);

    let notes = system_event_notes(&s, thread).await;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(
        notes[0].clean_text_body,
        format!("Run failed at step {step}: workflow.run_deadline.")
    );
}
