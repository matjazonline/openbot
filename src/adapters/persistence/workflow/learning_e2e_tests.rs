//! Phase `p06` (`plan/.archive/feedback-learning/06-integration-and-release.md`) end-to-end journeys.
//!
//! Each journey drives production entry points with the scripted model: decision submission with
//! a teach mark, the agent's `propose_learning` tool, the department's provisioned
//! `learning-review` pass, reviewer decisions, publication with `practice_moves`, skill restore,
//! and the next `agent.run`/`ai.classify` preparation read back from the request the model received
//! and from `run_practices`.
use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::{
    sync::oneshot,
    time::{Instant, timeout},
};
use uuid::Uuid;

use super::learning_fold_tests::{FoldFixture, RUN_WATCH_LIMIT};
use crate::{
    application::{
        agent::{AgentPublicationKey, AgentPublicationScope, AgentPublications, PublishAgent},
        learning::{AddLearning, limits},
        ports::department::DepartmentRoleAssignment,
        use_cases::{
            agent::{AgentPersistence, AgentWrite},
            skill::SkillWrite,
        },
        workflow::{
            IdempotencyKey, RelatedAssociation, RelatedChannelId,
            agent::AgentPreparation,
            checkpoints::WorkflowCheckpointStore,
            decisions::*,
            lease::{LeasePolicy, LeaseReleaseCause, WorkflowLeases, WorkflowWorkerId},
            lifecycle::{
                BindingTarget, ConfigureBinding, DefinitionTarget, DraftContent, PracticeMove,
                PublishDraft, SaveDraft, SetBindingActivity,
            },
            run_views::{RunReadScope, RunViews},
            storage::{RetentionRoot, WorkflowStorageMaintenance},
        },
    },
    domain::{
        entities::{
            access_level::AccessLevel,
            agent_capability::{AgentBuiltinTool, AgentId, AgentToolBinding},
            department::DepartmentRole,
            learning::{
                FoldLearningsInput, FoldTarget, LearningId, LearningKind, LearningMode,
                LearningScope,
            },
            skill::LayerSkillTarget,
        },
        workflow::{DraftRevision, RunId, VersionId, WorkflowBindingId},
    },
    services::test_support::{
        LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, ScriptedExchange, ScriptedLlm, ScriptedRequest,
        ScriptedResponse, register_scripted_agent_base_url, scripted_llm, scripted_scenario,
    },
};

type PracticeRow = (Option<Uuid>, Option<Uuid>, String);

fn workflow(entry: &str, steps: Value) -> Value {
    json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "integer"},
        "resources": [],
        "entry": entry,
        "steps": steps,
        "limits": {"max_steps": 10, "max_context_bytes": 65536}
    })
}

fn agent_run(agent: &str, message: &str, next: &str) -> Value {
    json!({
        "type": "agent.run",
        "with": {
            "agent": {"literal": agent},
            "context": {"literal": {"message": message}},
            "output_schema": {"literal": {"type": "string"}}
        },
        "routes": {"success": next}
    })
}

fn classify(agent: &str, next: &str) -> Value {
    json!({
        "type": "ai.classify",
        "with": {
            "agent": {"literal": agent},
            "context": {"literal": {"message": "Where is my invoice?"}},
            "output_schema": {"literal": {"type": "string", "enum": ["billing", "support"]}}
        },
        "routes": {"success": next}
    })
}

fn human_review(reviewer: Uuid) -> Value {
    json!({
        "type": "decision.human",
        "with": {
            "proposal": {"literal": {"summary": "Review the drafted reply"}},
            "reviewers": {"literal": [{"kind": "principal", "id": reviewer}]},
            "deadline": {"literal": (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339()},
            "data_schema": {"literal": {"type": "string", "maxLength": 64}}
        },
        "routes": {"choices": {"approve": "finish", "reject": "finish"}}
    })
}

fn finish() -> Value {
    json!({
        "type": "data.map",
        "with": {"value": {"literal": 1}, "output_schema": {"literal": {"type": "integer"}}},
        "routes": {"success": "$end"}
    })
}

/// The analyst's one `propose` turn: `changes` and `folds` exactly as given.
fn analyst_turn(changes: Value, folds: Value) -> LlmTurn {
    LlmTurn::text(
        json!({
            "choice": "propose_changes",
            "data": {"changes": changes, "folds": folds, "handled": [], "notes": []}
        })
        .to_string(),
    )
}

/// A reviewer keeps one proposed change exactly as submitted in `item`.
fn kept(mut item: Value) -> Value {
    item["keep"] = json!(true);
    item
}

/// Everything the model was sent for one call: the prepared preamble, tools and context.
fn prompt(request: &Value) -> String {
    serde_json::to_string(&request["messages"]).unwrap()
}

async fn scripted(agent: Uuid, turns: Vec<LlmTurn>) -> ScriptedLlm {
    let llm = scripted_llm(turns).await;
    register_scripted_agent_base_url(agent, &llm.base_url);
    llm
}

async fn owner_principal(f: &FoldFixture) -> Uuid {
    sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
        .bind(f.company.as_uuid())
        .bind(f.owner)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn decision_of(f: &FoldFixture, run: RunId) -> Uuid {
    sqlx::query_scalar("SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2")
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn signal_of_kind(f: &FoldFixture, kind: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM learning_signals WHERE company_id = $1 AND kind = $2")
        .bind(f.company.as_uuid())
        .bind(kind)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn content_level(f: &FoldFixture, run: RunId) -> i16 {
    sqlx::query_scalar(
        "SELECT content_level::smallint FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

/// `run_practices` rows of one step: `(learning, skill revision, layer)`.
async fn practices(f: &FoldFixture, run: RunId, step: &str) -> BTreeSet<PracticeRow> {
    let rows: Vec<PracticeRow> = sqlx::query_as(
        "SELECT practice.learning_id, practice.skill_revision_id, practice.layer \
           FROM run_practices AS practice \
           JOIN workflow_executions AS execution \
             ON execution.company_id = practice.company_id AND execution.id = practice.execution_id \
          WHERE practice.company_id = $1 AND practice.run_id = $2 AND execution.step_id = $3",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .bind(step)
    .fetch_all(f.pool())
    .await
    .unwrap();
    rows.into_iter().collect()
}

async fn learning_by_text(f: &FoldFixture, text: &str) -> (Uuid, String, String) {
    sqlx::query_as(
        "SELECT id, origin, scope FROM learnings \
          WHERE company_id = $1 AND text = $2 AND state = 'active'",
    )
    .bind(f.company.as_uuid())
    .bind(text)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

async fn submit(
    f: &FoldFixture,
    decision: Uuid,
    key: &str,
    choice: &str,
    data: Value,
    feedback: &str,
    teach: Option<TeachMark>,
) -> DecisionSubmission {
    let actor = f.actor(f.owner);
    let view = f
        .persistence
        .read_decision(f.company, actor, DecisionId(decision))
        .await
        .unwrap();
    f.persistence
        .submit_decision(SubmitDecision {
            company: f.company,
            actor,
            decision: DecisionId(decision),
            command_key: DecisionCommandKey::parse(key).unwrap(),
            expected_revision: view.revision,
            expected_artifact: view.artifact_digest,
            choice: choice.into(),
            feedback: feedback.into(),
            data,
            teach,
        })
        .await
        .unwrap()
}

/// Run the department's provisioned pass, approve every proposed change as `items` (folds as
/// `folds`) when it parks for review, and return the finished pass run.
async fn retire_managed_pass(f: &FoldFixture, run: RunId) {
    let old = chrono::Utc::now() - chrono::Duration::days(100);
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET finished_at = $3 WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .bind(old)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(
        f.persistence
            .retire_tree(RetentionRoot {
                finished_at: old,
                company: f.company,
                run,
            })
            .await
            .unwrap()
            .is_some()
    );
    let retained: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_runs WHERE company_id = $1 AND id = $2)
             OR EXISTS(SELECT 1 FROM workflow_executions WHERE company_id = $1 AND run_id = $2)
             OR EXISTS(SELECT 1 FROM learning_step_receipts WHERE company_id = $1 AND run_id = $2)
             OR EXISTS(SELECT 1 FROM workflow_decisions WHERE company_id = $1 AND run_id = $2)",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        !retained,
        "pass run, execution payload, receipts and decisions are retired together"
    );
}

async fn reviewed_pass(
    f: &FoldFixture,
    dept: crate::domain::entities::department::DepartmentId,
    key: &str,
    items: Vec<Value>,
    folds: Vec<Value>,
) -> RunId {
    let pass = f.admit_pass(f.owner, dept, key).await;
    assert_eq!(f.drive_run_until(pass, &["waiting"]).await, "waiting");
    let decision = decision_of(f, pass).await;
    let disposition = submit(
        f,
        decision,
        &format!("{key}-approve"),
        "approve",
        json!({"items": items, "folds": folds}),
        "",
        None,
    )
    .await
    .disposition;
    assert_eq!(disposition, DecisionDisposition::Applied);
    assert_eq!(f.drive_run_until(pass, &["succeeded"]).await, "succeeded");
    pass
}

/// A company agent that may call `propose_learning`, published as the desk runs it.
async fn proposing_agent(f: &FoldFixture) -> (Uuid, String) {
    let slug = "quoting-assistant";
    let agent = AgentPersistence::create(
        &f.persistence,
        f.company.as_uuid(),
        AgentWrite {
            name: "Quoting Assistant".into(),
            slug: slug.into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Answer quote requests for the desk.".into()),
            tool_bindings: Some(vec![AgentToolBinding::builtin(
                AgentBuiltinTool::ProposeLearning,
            )]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    publish_fixture_agent(f, agent.id, "proposing").await;
    (agent.id, slug.into())
}

async fn publish_fixture_agent(f: &FoldFixture, agent: Uuid, label: &str) {
    let request = fixture_agent_publication(f, agent, label).await;
    AgentPublications::publish_agent(&f.persistence, request)
        .await
        .unwrap();
}

async fn fixture_agent_publication(f: &FoldFixture, agent: Uuid, label: &str) -> PublishAgent {
    let scope = AgentPublicationScope {
        company: f.company,
        actor: f.actor(f.owner),
        agent: AgentId::new(agent),
    };
    let preview = AgentPublications::preview_agent(&f.persistence, scope)
        .await
        .unwrap();
    PublishAgent {
        scope,
        expected_draft_revision: preview.draft_revision,
        expected_active_revision: preview.active_revision,
        key: AgentPublicationKey::parse(format!("e2e:{agent}:{label}")).unwrap(),
    }
}

/// Bind an already published `version` actively on `desk`, running as `run_as`.
async fn bind_version(
    f: &FoldFixture,
    desk: Uuid,
    version: VersionId,
    run_as: Uuid,
) -> WorkflowBindingId {
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    let target = BindingTarget {
        company: f.company,
        actor: f.actor(f.owner),
        binding,
    };
    let bindings = f.engine.services().bindings();
    let configured = bindings
        .configure(ConfigureBinding {
            target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: Some(f.actor(run_as)),
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    bindings
        .activate(SetBindingActivity {
            target,
            expected: configured.revision,
        })
        .await
        .unwrap();
    binding
}

fn lease() -> LeasePolicy {
    LeasePolicy::new(Duration::from_secs(30)).unwrap()
}

/// 1. Auto on a members-only desk: a reviewer's teach mark becomes an automatic desk learning
/// that the next `agent.run` on that desk follows, and a sibling desk does not.
#[tokio::test]
async fn learning_e2e_auto_desk_learning_from_teach_reaches_only_its_desk() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Refunds", "refunds", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.create_desk(dept.id, "Refund Desk", false).await;
    let sibling = f.create_desk(dept.id, "Billing Desk", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let source = workflow(
        "draft",
        json!({
            "draft": agent_run(&key, "Customer asks for a refund.", "review"),
            "review": human_review(owner_principal(&f).await),
            "finish": finish()
        }),
    );
    let (_, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source.clone(), f.owner)
        .await;

    // Manual input is inexact and takes the starter's ceiling. A level-zero start
    // exercises the automatic public-level teaching path.
    let (starter, principal) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .add_member(f.owner, f.company.as_uuid(), dept.id, principal)
        .await
        .unwrap();
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let llm = scripted(analyst, vec![LlmTurn::text("\"Refund approved.\"")]).await;
    let first = f
        .admit_binding(starter, binding, desk, json!({}), "j1-first")
        .await;
    f.drive_run_until(first, &["waiting"]).await;
    assert_eq!(llm.finish().await.unwrap(), 1);
    let rule = "Always CC finance on refunds.";
    submit(
        &f,
        decision_of(&f, first).await,
        "j1-reject",
        "reject",
        json!("rejected"),
        "Finance was not copied.",
        Some(TeachMark {
            scope: TeachScope::Desk,
            step_key: None,
            expected_label: None,
            note: rule.into(),
        }),
    )
    .await;
    f.drive_run_until(first, &["succeeded"]).await;
    let signal = signal_of_kind(&f, "teach").await;

    let llm = scripted(
        analyst,
        vec![analyst_turn(
            json!([{
                "op": "add",
                "scope": {"kind": "desk", "channel_id": desk},
                "kind": "rule",
                "text": rule,
                "level": 0,
                "sources": [signal],
                "rationale": "Reviewer teach mark on a refund draft."
            }]),
            json!([]),
        )],
    )
    .await;
    let pass = f.admit_pass(f.owner, dept.id, "j1-pass").await;
    assert_eq!(f.drive_run_until(pass, &["succeeded"]).await, "succeeded");
    assert_eq!(llm.finish().await.unwrap(), 1);
    let (learning, origin, scope) = learning_by_text(&f, rule).await;
    assert_eq!((origin.as_str(), scope.as_str()), ("automatic", "desk"));

    let mut llm = scripted(
        analyst,
        vec![LlmTurn::text("\"Refund approved, finance CC'd.\"")],
    )
    .await;
    let next = f
        .admit_binding(f.owner, binding, desk, json!({}), "j1-next")
        .await;
    f.drive_run_until(next, &["waiting"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(
        prompt(&requests[0]).contains(rule),
        "{}",
        prompt(&requests[0])
    );
    assert_eq!(
        practices(&f, next, "draft").await,
        BTreeSet::from([(Some(learning), None, "desk".to_owned())])
    );

    let (_, _, sibling_binding) = f
        .publish_and_bind(f.owner, dept.id, sibling, source, f.owner)
        .await;
    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Refund approved.\"")]).await;
    let other = f
        .admit_binding(f.owner, sibling_binding, sibling, json!({}), "j1-sibling")
        .await;
    f.drive_run_until(other, &["waiting"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(!prompt(&requests[0]).contains(rule));
    assert!(practices(&f, other, "draft").await.is_empty());
}

/// 2. The outsider rule on a public desk: even in an `auto` department the pass parks a review
/// decision, and exactly the reviewer's edited text is applied with origin `reviewed`.
#[tokio::test]
async fn learning_e2e_public_desk_feedback_is_reviewed_and_edited_text_applied() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Front Desk", "front", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.create_desk(dept.id, "Public Inbox", true).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let source = workflow(
        "draft",
        json!({
            "draft": agent_run(&key, "Customer asks for a refund.", "review"),
            "review": human_review(owner_principal(&f).await),
            "finish": finish()
        }),
    );
    let (_, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;
    let llm = scripted(analyst, vec![LlmTurn::text("\"Refund approved.\"")]).await;
    let first = f
        .admit_binding(f.owner, binding, desk, json!({}), "j2-first")
        .await;
    f.drive_run_until(first, &["waiting"]).await;
    assert_eq!(llm.finish().await.unwrap(), 1);
    submit(
        &f,
        decision_of(&f, first).await,
        "j2-reject",
        "reject",
        json!("rejected"),
        "Finance was not copied.",
        Some(TeachMark {
            scope: TeachScope::Desk,
            step_key: None,
            expected_label: None,
            note: "Always CC finance on refunds.".into(),
        }),
    )
    .await;
    f.drive_run_until(first, &["succeeded"]).await;
    let signal = signal_of_kind(&f, "teach").await;

    let proposed = json!({
        "op": "add",
        "scope": {"kind": "desk", "channel_id": desk},
        "kind": "rule",
        "text": "Always CC finance on refunds.",
        "level": 0,
        "sources": [signal],
        "rationale": "Reviewer teach mark on a refund draft."
    });
    let llm = scripted(analyst, vec![analyst_turn(json!([proposed]), json!([]))]).await;
    let edited = "CC finance@ on every refund over 50 EUR.";
    let mut item = proposed.clone();
    item["text"] = json!(edited);
    let pass = reviewed_pass(&f, dept.id, "j2-pass", vec![kept(item)], vec![]).await;
    assert_eq!(llm.finish().await.unwrap(), 1);
    let auto = f.step_output(pass, "apply_auto").await.unwrap();
    assert_eq!(auto["applied"].as_array().unwrap().len(), 0, "{auto}");
    let (_, origin, scope) = learning_by_text(&f, edited).await;
    assert_eq!((origin.as_str(), scope.as_str()), ("reviewed", "desk"));
    let proposed_text: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM learnings WHERE company_id = $1 AND text = 'Always CC finance on refunds.'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(proposed_text, 0, "only the edited text is applied");
}

/// 3. A classifier correction: a teach mark naming the `route` step and the right label becomes,
/// after review, an example in the classify step's prompt and never in the desk's `agent.run`.
#[tokio::test]
async fn learning_e2e_classifier_correction_reaches_classify_not_agent_run() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Support Desk", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let source = workflow(
        "route",
        json!({
            "route": classify(&key, "draft"),
            "draft": agent_run(&key, "Answer the customer.", "review"),
            "review": human_review(owner_principal(&f).await),
            "finish": finish()
        }),
    );
    let (wf, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;
    let llm = scripted(
        analyst,
        vec![
            LlmTurn::text("\"support\""),
            LlmTurn::text("\"Support will reply.\""),
        ],
    )
    .await;
    let first = f
        .admit_binding(f.owner, binding, desk, json!({}), "j3-first")
        .await;
    f.drive_run_until(first, &["waiting"]).await;
    assert_eq!(llm.finish().await.unwrap(), 2);
    submit(
        &f,
        decision_of(&f, first).await,
        "j3-reject",
        "reject",
        json!("misrouted"),
        "Invoices are billing.",
        Some(TeachMark {
            scope: TeachScope::Step,
            step_key: Some("route".into()),
            expected_label: Some("billing".into()),
            note: "Invoice questions belong to billing.".into(),
        }),
    )
    .await;
    f.drive_run_until(first, &["succeeded"]).await;
    let signal = signal_of_kind(&f, "teach").await;

    let example = "Where is my invoice? -> billing";
    let proposed = json!({
        "op": "add",
        "scope": {"kind": "step", "workflow_id": wf.as_uuid(), "step_key": "route"},
        "kind": "example",
        "text": example,
        "label": "billing",
        "level": 0,
        "sources": [signal],
        "rationale": "Reviewer corrected the route label."
    });
    let llm = scripted(analyst, vec![analyst_turn(json!([proposed]), json!([]))]).await;
    reviewed_pass(&f, dept.id, "j3-pass", vec![kept(proposed)], vec![]).await;
    assert_eq!(llm.finish().await.unwrap(), 1);
    let (learning, origin, scope) = learning_by_text(&f, example).await;
    assert_eq!((origin.as_str(), scope.as_str()), ("reviewed", "step"));

    let mut llm = scripted(
        analyst,
        vec![
            LlmTurn::text("\"billing\""),
            LlmTurn::text("\"Billing will reply.\""),
        ],
    )
    .await;
    let next = f
        .admit_binding(f.owner, binding, desk, json!({}), "j3-next")
        .await;
    f.drive_run_until(next, &["waiting"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 2);
    assert!(
        prompt(&requests[0]).contains(example),
        "{}",
        prompt(&requests[0])
    );
    assert!(!prompt(&requests[1]).contains(example));
    assert_eq!(
        practices(&f, next, "route").await,
        BTreeSet::from([(Some(learning), None, "step".to_owned())])
    );
    assert!(practices(&f, next, "draft").await.is_empty());
}

/// 4. An agent suggestion: on a members-only desk the agent calls `propose_learning` after a
/// member's instruction; the pass proposes it, review approves, and the next run follows it.
#[tokio::test]
async fn learning_e2e_agent_suggestion_is_proposed_reviewed_and_followed() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Sales", "sales", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Quotes", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (agent, agent_key) = proposing_agent(&f).await;
    let source = workflow(
        "draft",
        json!({
            "draft": agent_run(&agent_key, "From now on quote in EUR.", "finish"),
            "finish": finish()
        }),
    );
    let (_, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;
    let rule = "Quote prices in EUR.";
    let llm = scripted(
        agent,
        vec![
            LlmTurn::tool_call(
                "propose_learning",
                json!({"text": rule, "scope": "desk", "reason": "A member asked for EUR quotes from now on."}),
            ),
            LlmTurn::text("\"Noted, quoting in EUR.\""),
        ],
    )
    .await;
    let first = f
        .admit_binding(f.owner, binding, desk, json!({}), "j4-first")
        .await;
    f.drive_run_until(first, &["succeeded"]).await;
    assert_eq!(llm.finish().await.unwrap(), 2);
    let (signal, author, external, level, exact): (Uuid, Value, bool, i16, bool) = sqlx::query_as(
        "SELECT id, author, external, access_level::smallint, content_exact FROM learning_signals WHERE company_id = $1 AND kind = 'suggestion'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(author["actor_type"], "agent");
    assert!(!external);
    assert_eq!((level, exact), (9, false));

    let proposed = json!({
        "op": "add",
        "scope": {"kind": "desk", "channel_id": desk},
        "kind": "rule",
        "text": rule,
        "level": 0,
        "sources": [signal],
        "rationale": "Agent suggestion from a member's instruction."
    });
    let llm = scripted(analyst, vec![analyst_turn(json!([proposed]), json!([]))]).await;
    let pass = reviewed_pass(&f, dept.id, "j4-pass", vec![kept(proposed)], vec![]).await;
    let gather = f.step_output(pass, "gather").await.unwrap();
    let captured = gather["signals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(signal))
        .unwrap();
    assert_eq!(captured["access_level"], 9);
    assert_eq!(captured["content_exact"], false);
    assert_eq!(llm.finish().await.unwrap(), 1);
    let (learning, origin, _) = learning_by_text(&f, rule).await;
    assert_eq!(origin, "reviewed");

    let mut llm = scripted(agent, vec![LlmTurn::text("\"Quote: 120 EUR.\"")]).await;
    let next = f
        .admit_binding(f.owner, binding, desk, json!({}), "j4-next")
        .await;
    f.drive_run_until(next, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(prompt(&requests[0]).contains(rule));
    assert_eq!(
        practices(&f, next, "draft").await,
        BTreeSet::from([(Some(learning), None, "desk".to_owned())])
    );
}

/// 5. Inheritance and order: root, department and desk learnings reach a desk two levels down in
/// that order, and the step's learning comes last.
#[tokio::test]
async fn learning_e2e_inherited_learnings_reach_a_nested_desk_in_order() {
    let f = Box::pin(FoldFixture::new()).await;
    let parent = f.create_dept("Operations", "operations", None).await;
    let dept = f
        .create_dept("Logistics", "logistics", Some(parent.id))
        .await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Shipping Desk", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let source = workflow(
        "draft",
        json!({"draft": agent_run(&key, "Ship order 42.", "finish"), "finish": finish()}),
    );
    let (wf, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;
    let add = |scope: LearningScope, text: &'static str| {
        f.learning.add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope,
                kind: LearningKind::Rule,
                text: text.into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
    };
    let texts = [
        "ROOT: sign every reply with the company name.",
        "PARENT: operations replies within one business day.",
        "DEPT: logistics quotes tracking numbers.",
        "DESK: shipping desk confirms the address.",
        "STEP: the draft step names the carrier.",
    ];
    let ids = [
        add(
            LearningScope::Department {
                department_id: f.root,
            },
            texts[0],
        )
        .await
        .unwrap()
        .id,
        add(
            LearningScope::Department {
                department_id: parent.id,
            },
            texts[1],
        )
        .await
        .unwrap()
        .id,
        add(
            LearningScope::Department {
                department_id: dept.id,
            },
            texts[2],
        )
        .await
        .unwrap()
        .id,
        add(LearningScope::Desk { channel_id: desk }, texts[3])
            .await
            .unwrap()
            .id,
        add(
            LearningScope::Step {
                workflow_id: wf,
                step_key: "draft".into(),
            },
            texts[4],
        )
        .await
        .unwrap()
        .id,
    ];

    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Shipped.\"")]).await;
    let run = f
        .admit_binding(f.owner, binding, desk, json!({}), "j5-run")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    let sent = prompt(&requests[0]);
    let positions: Vec<usize> = texts
        .iter()
        .map(|text| {
            sent.find(text)
                .unwrap_or_else(|| panic!("{text} missing: {sent}"))
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "root, parent, department, desk, step order: {positions:?}"
    );
    let layers = ["department", "department", "department", "desk", "step"];
    assert_eq!(
        practices(&f, run, "draft").await,
        ids.iter()
            .zip(layers)
            .map(|(id, layer)| (Some(id.as_uuid()), None, layer.to_owned()))
            .collect::<BTreeSet<_>>()
    );
}

/// 6. Levels: a level-6 learning is absent for a run that may only release level 0, and present
/// for a level-6 run, whose content level it raises.
#[tokio::test]
async fn learning_e2e_level_six_learning_respects_the_run_level() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Legal", "legal", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Contracts", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let rule = "Merger code name is HERON.";
    let secret = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: rule.into(),
                label: None,
                access_level: AccessLevel::L6,
            },
        )
        .await
        .unwrap();
    let source = workflow(
        "draft",
        json!({"draft": agent_run(&key, "Draft the memo.", "finish"), "finish": finish()}),
    );
    let (_, version, high_binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;
    // A level-0 lead of the department: the binding's run-as must manage its unit.
    let (low_user, low_principal) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: low_principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let low_binding = bind_version(&f, desk, version, low_user).await;

    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Memo.\"")]).await;
    let low = f
        // A manual run's read ceiling is its starter's level, so a level-0 person starts it.
        .admit_binding(low_user, low_binding, desk, json!({}), "j6-low")
        .await;
    f.drive_run_until(low, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(!prompt(&requests[0]).contains(rule));
    assert!(practices(&f, low, "draft").await.is_empty());
    assert_eq!(content_level(&f, low).await, 0);

    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Memo.\"")]).await;
    let high = f
        .admit_binding(f.owner, high_binding, desk, json!({}), "j6-high")
        .await;
    f.drive_run_until(high, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(prompt(&requests[0]).contains(rule));
    assert_eq!(
        practices(&f, high, "draft").await,
        BTreeSet::from([(Some(secret.id.as_uuid()), None, "department".to_owned())])
    );
    assert_eq!(content_level(&f, high).await, 6);
}

/// 7. A fold: a desk at 75% of its cap gets a fold proposal from a signal-free pass; approval
/// writes a skill revision attached to the desk, retires the absorbed learnings, and the next run
/// lists the skill revision instead of them.
#[tokio::test]
async fn learning_e2e_fold_replaces_absorbed_learnings_with_a_desk_skill() {
    use crate::adapters::persistence::test_support::company_agents;
    use crate::application::use_cases::agent::AgentPlacement;

    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Returns", "returns", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Returns Desk", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let near_cap = limits::MAX_DESK_RULES * 3 / 4;
    assert!(limits::is_fold_due(near_cap, limits::MAX_DESK_RULES));
    let mut rules = Vec::new();
    for index in 0..near_cap {
        let text = format!("Returns rule {index}: check item {index}.");
        let learning = f
            .learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk { channel_id: desk },
                    kind: LearningKind::Rule,
                    text: text.clone(),
                    label: None,
                    access_level: if index == 3 {
                        AccessLevel::L6
                    } else {
                        AccessLevel::PUBLIC
                    },
                },
            )
            .await
            .unwrap();
        rules.push((learning.id.as_uuid(), text));
    }
    let absorbed: Vec<Uuid> = rules.iter().take(3).map(|(id, _)| *id).collect();
    let instructions =
        "Returns checklist: check items 0, 1 and 2 and verify item 3 before accepting a return.";
    let fold = json!({
        "scope": {"kind": "desk", "channel_id": desk},
        "target": {
            "kind": "new",
            "slug": "returns-checklist",
            "name": "Returns checklist",
            "description": "Item checks for returns"
        },
        "instructions": instructions,
        "absorbs": absorbed,
        "rationale": "Three item checks belong together."
    });
    let llm = scripted(analyst, vec![analyst_turn(json!([]), json!([fold]))]).await;
    let mut approved = fold.clone();
    approved["keep"] = json!(true);
    let fold_pass = reviewed_pass(&f, dept.id, "j7-pass", vec![], vec![approved]).await;
    assert_eq!(
        llm.finish().await.unwrap(),
        1,
        "a fold-due desk is analysed with no signals"
    );

    retire_managed_pass(&f, fold_pass).await;

    let (skill, revision): (Uuid, Uuid) = sqlx::query_as(
        "SELECT skill.id, skill.current_revision_id FROM skills AS skill \
           JOIN layer_skills AS layer ON layer.company_id = skill.company_id AND layer.skill_id = skill.id \
          WHERE skill.company_id = $1 AND skill.slug = 'returns-checklist' \
            AND layer.layer = 'desk' AND layer.channel_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(desk)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let folded_level: i16 = sqlx::query_scalar(
        "SELECT COALESCE((to_jsonb(revision)->>'access_level')::smallint, 0::smallint)
           FROM skill_revisions AS revision WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(revision)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(folded_level, AccessLevel::L6.as_i16());
    let folded: Vec<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT retired_reason, folded_into FROM learnings WHERE company_id = $1 AND id = ANY($2)",
    )
    .bind(f.company.as_uuid())
    .bind(&absorbed)
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(folded, vec![("folded".to_owned(), Some(revision)); 3]);
    // The remaining high input proved the fold's classification floor. Retire it before
    // running the consumer so the folded skill is its sole level-six input.
    f.learning
        .retire_manual(f.owner, f.company, LearningId::new(rules[3].0), None)
        .await
        .unwrap();
    // The consumer lives in Returns so it can publish a pin to the folded desk skill.
    let consumer = company_agents(&f.persistence)
        .create(
            f.actor(f.owner),
            f.company,
            AgentWrite {
                name: "Returns agent".into(),
                slug: "returns-agent".into(),
                ..Default::default()
            },
            Some(AgentPlacement {
                department: dept.id,
                role: None,
            }),
        )
        .await
        .unwrap()
        .agent;
    let source = workflow(
        "draft",
        json!({"draft": agent_run(&consumer.slug, "Can I return this?", "finish"), "finish": finish()}),
    );
    let (_, version, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;
    let mut llm = scripted(consumer.id, vec![LlmTurn::text("\"Yes.\"")]).await;
    let run = f
        .admit_binding(f.owner, binding, desk, json!({}), "j7-run")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    let sent = prompt(&requests[0]);
    assert!(
        sent.contains(instructions) || sent.contains("Returns checklist"),
        "{sent}"
    );
    for (_, text) in rules.iter().take(3) {
        assert!(!sent.contains(text.as_str()), "{text} was folded");
    }
    let rows = practices(&f, run, "draft").await;
    assert!(
        rows.contains(&(None, Some(revision), "desk".to_owned())),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .all(|(learning, ..)| learning.is_none_or(|id| !absorbed.contains(&id))),
        "{rows:?}"
    );
    assert_eq!(rows.len(), near_cap - 4 + 1, "{rows:?}");
    assert_eq!(content_level(&f, run).await, 6);

    let (low_user, low_principal) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: low_principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let low_binding = bind_version(&f, desk, version, low_user).await;
    let mut llm = scripted(consumer.id, vec![LlmTurn::text("\"Yes.\"")]).await;
    let low_run = f
        .admit_binding(low_user, low_binding, desk, json!({}), "j7-low")
        .await;
    assert_eq!(
        f.drive_run_until(low_run, &["succeeded"]).await,
        "succeeded"
    );
    let observed = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(!prompt(&observed[0]).contains(instructions));
    assert!(!prompt(&observed[0]).contains("Returns checklist"));
    let rows = practices(&f, low_run, "draft").await;
    assert!(rows.iter().all(|(_, skill, _)| skill.is_none()));
    assert_eq!(content_level(&f, low_run).await, 0);
    let folded = Box::pin(pin_before_competing_fold(
        &f,
        consumer.id,
        skill,
        FoldLearningsInput {
            scope: LearningScope::Desk { channel_id: desk },
            target: FoldTarget::Existing {
                skill_id: skill,
                expected_revision_id: revision,
            },
            instructions: "Later restricted fold text.".into(),
            absorbs: vec![LearningId::new(rules[4].0)],
        },
        revision,
        instructions,
    ))
    .await;
    Box::pin(verify_folded_pin_after_public_layer(
        &f,
        FoldedSkillConsumer {
            agent: consumer.id,
            skill,
            pinned_revision: revision,
            layer_revision: folded.revision_id,
            department: dept.id,
            desk,
            binding,
            low_binding,
            low_user,
            instructions,
        },
    ))
    .await;
}

async fn pin_before_competing_fold(
    f: &FoldFixture,
    agent_id: Uuid,
    skill: Uuid,
    fold: FoldLearningsInput,
    revision: Uuid,
    instructions: &str,
) -> crate::domain::entities::learning::FoldResult {
    use crate::adapters::persistence::test_support::wait_until_blocked_by;
    let agent = AgentPersistence::get_by_id(&f.persistence, agent_id)
        .await
        .unwrap()
        .unwrap();
    AgentPersistence::update(
        &f.persistence,
        agent_id,
        AgentWrite {
            name: agent.name,
            slug: agent.slug,
            provider: agent.provider,
            model: agent.model,
            system_prompt: agent.system_prompt,
            skill_ids: vec![skill],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let publish = fixture_agent_publication(f, agent_id, "pinned").await;
    let (blocker, blocker_pid) = lock_fixture_skill(f, skill).await;
    let (published, (folded, ())) = tokio::join!(
        AgentPublications::publish_agent(&f.persistence, publish),
        async {
            let publisher = wait_until_blocked_by(f.pool(), blocker_pid).await;
            tokio::join!(f.learning.fold_manual(f.owner, f.company, fold), async {
                wait_until_blocked_by(f.pool(), publisher).await;
                blocker.rollback().await.unwrap();
            })
        }
    );
    let published = published.unwrap();
    let pinned = &published.definition.skills[0].skill;
    assert_eq!(pinned.skill_id, skill);
    assert_eq!(pinned.revision_id, revision);
    assert_eq!(pinned.instructions, instructions);
    let folded = folded.unwrap();
    assert_eq!(folded.skill_id, skill);
    assert_ne!(folded.revision_id, revision);
    folded
}

struct FoldedSkillConsumer<'a> {
    agent: Uuid,
    skill: Uuid,
    pinned_revision: Uuid,
    layer_revision: Uuid,
    department: crate::domain::entities::department::DepartmentId,
    desk: Uuid,
    binding: WorkflowBindingId,
    low_binding: WorkflowBindingId,
    low_user: Uuid,
    instructions: &'a str,
}

async fn verify_folded_pin_after_public_layer(f: &FoldFixture, consumer: FoldedSkillConsumer<'_>) {
    use crate::domain::entities::skill::INLINE_SKILL_BYTES;
    let public = f
        .skills
        .update_company(
            f.owner,
            f.company.as_uuid(),
            consumer.skill,
            consumer.layer_revision,
            SkillWrite {
                slug: "returns-checklist".into(),
                name: "Returns checklist".into(),
                description: "Public replacement summary.".into(),
                instructions: "Public layer replacement text.".into(),
                access_level: Some(AccessLevel::PUBLIC),
                files: None,
                required_tools: None,
                created_by: None,
            },
        )
        .await
        .unwrap();
    let (padding, _) = f
        .create_skill(
            consumer.department,
            "on-demand-guide",
            &"x".repeat(INLINE_SKILL_BYTES + 1),
        )
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Desk {
                channel_id: consumer.desk,
            },
            padding,
        )
        .await
        .unwrap();

    for (actor, binding, permitted, key) in [
        (f.owner, consumer.binding, true, "returns-on-demand"),
        (
            consumer.low_user,
            consumer.low_binding,
            false,
            "returns-on-demand-low",
        ),
    ] {
        let run = f
            .admit_binding(actor, binding, consumer.desk, json!({}), key)
            .await;
        if permitted {
            let claim = f.first_claim(run).await;
            let launch = f
                .persistence
                .clone()
                .with_app_domain("agents.test")
                .prepare_agent(&claim, lease())
                .await
                .unwrap()
                .expect_ready();
            assert!(
                launch
                    .prepared
                    .skills()
                    .items
                    .iter()
                    .any(|entry| entry.revision_id == consumer.pinned_revision)
            );
            f.persistence
                .release_io(claim.fence, lease(), LeaseReleaseCause::LocalInterruption)
                .await
                .unwrap();
        }
        let mut llm = scripted(
            consumer.agent,
            vec![
                LlmTurn::tool_call(
                    "read_skill",
                    json!({"revision_id": consumer.pinned_revision}),
                ),
                LlmTurn::text("\"Done.\""),
            ],
        )
        .await;
        f.drive_run_until(run, &["succeeded"]).await;
        let requests = llm.observed();
        assert_eq!(llm.finish().await.unwrap(), 2);
        assert_eq!(
            prompt(&requests[0]).contains("Item checks for returns"),
            permitted
        );
        assert!(!prompt(&requests[0]).contains(consumer.instructions));
        let tool_result = requests[1].to_string();
        assert_eq!(tool_result.contains(consumer.instructions), permitted);
        assert_eq!(tool_result.contains("unknown_skill"), !permitted);
        assert!(!tool_result.contains("Public layer replacement text."));
        let rows = practices(f, run, "draft").await;
        assert_eq!(
            rows.contains(&(None, Some(consumer.pinned_revision), "agent".into())),
            permitted
        );
        assert!(
            rows.iter()
                .all(|(_, skill, _)| *skill != Some(public.current_revision_id))
        );
        assert_eq!(content_level(f, run).await, if permitted { 6 } else { 0 });
        if !permitted {
            check_pinned_skill_provenance(f, run, actor, consumer.skill).await;
        }
    }
}

async fn check_pinned_skill_provenance(f: &FoldFixture, run: RunId, low_user: Uuid, skill: Uuid) {
    let execution: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND step_id='draft'",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    for (viewer, expected) in [
        (low_user, "Restricted skill"),
        (f.owner, "returns-checklist"),
    ] {
        let scope = RunReadScope {
            company: f.company,
            run,
            viewer: f.actor(viewer),
        };
        let run_view = f.persistence.run_view(scope).await.unwrap().unwrap();
        let step_view = f
            .persistence
            .step_view(scope, execution)
            .await
            .unwrap()
            .unwrap();
        assert!(!run_view.payload_restricted);
        assert!(!step_view.payload_restricted);
        let mut agents = run_view.dependencies.unwrap().agents;
        agents.push(step_view.agent.unwrap());
        assert_eq!(agents.len(), 2);
        for agent in agents {
            assert_eq!(agent.skills, [expected]);
            assert_eq!(agent.assignments.len(), 1);
            assert_eq!(agent.assignments[0].skill, skill);
            assert_eq!(agent.assignments[0].name, expected);
        }
    }
}

/// 8. Restoring a skill: the next run uses the restored text, while a run that froze its
/// preparation before the restore keeps the text it had when it resumes.
#[tokio::test]
async fn learning_e2e_manual_and_reviewed_fold_race_forks_a_shared_target_once() {
    use crate::domain::entities::learning::{FoldLearningsInput, FoldTarget};
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Support desk", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let scope = LearningScope::Desk { channel_id: desk };
    let (skill, revision) = f
        .create_skill(dept.id, "shared-checklist", "Original checklist.")
        .await;
    let restricted = f
        .skills
        .update_company(
            f.owner,
            f.company.as_uuid(),
            skill,
            revision,
            SkillWrite {
                slug: "shared-checklist".into(),
                name: "Restricted shared checklist".into(),
                description: "Restricted checklist for support.".into(),
                instructions: "Original restricted checklist.".into(),
                access_level: Some(AccessLevel::L6),
                files: None,
                required_tools: None,
                created_by: None,
            },
        )
        .await
        .unwrap();
    let revision = restricted.current_revision_id;
    let (low_lead, lead_principal) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: lead_principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Desk { channel_id: desk },
            skill,
        )
        .await
        .unwrap();
    let mut ids = Vec::new();
    for index in 0..limits::MAX_DESK_RULES * 3 / 4 {
        let rule = f
            .learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: scope.clone(),
                    kind: LearningKind::Rule,
                    text: format!("Verify request field {index}."),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        ids.push(rule.id);
    }
    let absorbs = ids[..2].to_vec();
    let proposed = json!({
        "scope": {"kind":"desk","channel_id":desk},
        "target": {"kind":"existing","skill_id":skill,"expected_revision_id":revision},
        "instructions": "Verify the first two fields.",
        "absorbs": absorbs.iter().map(|id| id.as_uuid()).collect::<Vec<_>>(),
        "rationale": "Combine two field checks.",
    });
    let llm = scripted(
        analyst,
        vec![analyst_turn(json!([]), json!([proposed.clone()]))],
    )
    .await;
    let run = f.admit_pass(f.owner, dept.id, "racing-fold-pass").await;
    assert_eq!(f.drive_run_until(run, &["waiting"]).await, "waiting");
    assert_eq!(llm.finish().await.unwrap(), 1);
    let decision = decision_of(&f, run).await;
    let low_view = f
        .engine
        .services()
        .learning_review(f.company, f.actor(low_lead), DecisionId(decision))
        .await
        .unwrap();
    assert!(low_view.is_none());
    let owner_view = f
        .engine
        .services()
        .learning_review(f.company, f.actor(f.owner), DecisionId(decision))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(owner_view.folds[0].attachments.len(), 1);
    assert_eq!(
        owner_view.folds[0].attachments[0].target_label,
        "Support desk"
    );
    assert_eq!(
        submit(
            &f,
            decision,
            "racing-fold-approval",
            "approve",
            json!({"items":[], "folds":[kept(proposed)]}),
            "",
            None,
        )
        .await
        .disposition,
        DecisionDisposition::Applied
    );

    let (state, manual) = Box::pin(compete_with_second_attachment(
        &f,
        dept.id.as_uuid(),
        skill,
        run,
        FoldLearningsInput {
            scope,
            target: FoldTarget::Existing {
                skill_id: skill,
                expected_revision_id: revision,
            },
            instructions: "Manually verify the first two fields.".into(),
            absorbs: absorbs.clone(),
        },
    ))
    .await;
    assert_eq!(state, "succeeded");
    let output = f.step_output(run, "apply_review").await.unwrap();
    assert!(manual.is_ok(), "{manual:?}");
    assert_eq!(output["applied_folds"].as_array().unwrap().len(), 0);
    assert_eq!(output["refused_folds"][0]["code"], "learning.changed");
    let layers: Vec<(String, Uuid, Uuid)> = sqlx::query_as(
        "SELECT layer.layer, skill.id, skill.current_revision_id FROM layer_skills AS layer
           JOIN skills AS skill ON skill.company_id=layer.company_id AND skill.id=layer.skill_id
          WHERE layer.company_id=$1 AND (layer.department_id=$2 OR layer.channel_id=$3)
          ORDER BY layer.layer",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .bind(desk)
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0], ("department".into(), skill, revision));
    assert_eq!(layers[1].0, "desk");
    assert_ne!(layers[1].1, skill);
    let fork_level: i16 = sqlx::query_scalar(
        "SELECT access_level::smallint FROM skill_revisions WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(layers[1].2)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(fork_level, AccessLevel::L6.as_i16());
    let folded: Vec<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT state, folded_into FROM learnings WHERE company_id=$1 AND id=ANY($2)",
    )
    .bind(f.company.as_uuid())
    .bind(absorbs.iter().map(|id| id.as_uuid()).collect::<Vec<_>>())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(
        folded,
        vec![("retired".into(), Some(layers[1].2)); absorbs.len()]
    );
}

async fn compete_with_second_attachment(
    f: &FoldFixture,
    department: Uuid,
    skill: Uuid,
    pass: RunId,
    fold: crate::domain::entities::learning::FoldLearningsInput,
) -> (
    String,
    crate::app_error::AppResult<crate::domain::entities::learning::FoldResult>,
) {
    use crate::adapters::persistence::test_support::wait_until_blocked_by;

    let (blocker, blocker_pid) = lock_fixture_skill(f, skill).await;

    let (attached, (state, manual)) = tokio::join!(
        f.skills.attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: department,
            },
            skill,
        ),
        async {
            let attachment_writer = wait_until_blocked_by(f.pool(), blocker_pid).await;
            let start_reviewed_fold = tokio::sync::Notify::new();
            let (manual, (), state) = tokio::join!(
                f.learning.fold_manual(f.owner, f.company, fold),
                async {
                    let manual_writer = wait_until_blocked_by(f.pool(), attachment_writer).await;
                    start_reviewed_fold.notify_one();
                    wait_until_blocked_by(f.pool(), manual_writer).await;
                    blocker.rollback().await.unwrap();
                },
                async {
                    start_reviewed_fold.notified().await;
                    f.drive_run_until(pass, &["succeeded"]).await
                },
            );
            (state, manual)
        },
    );
    attached.expect("the second attachment commits before the waiting fold");
    (state, manual)
}

async fn lock_fixture_skill(
    f: &FoldFixture,
    skill: Uuid,
) -> (sqlx::Transaction<'static, sqlx::Postgres>, i32) {
    let mut blocker = f.pool().begin().await.unwrap();
    let blocker_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM skills WHERE company_id=$1 AND id=$2 FOR NO KEY UPDATE")
        .bind(f.company.as_uuid())
        .bind(skill)
        .execute(&mut *blocker)
        .await
        .unwrap();

    (blocker, blocker_pid)
}

#[tokio::test]
async fn learning_e2e_restricted_department_fold_refuses_a_public_descendant_desk() {
    use crate::domain::entities::learning::{FoldLearningsInput, FoldTarget};
    let f = Box::pin(FoldFixture::new()).await;
    let department = f.create_dept("Support", "support", None).await;
    let descendant = f
        .create_dept("Front line", "front", Some(department.id))
        .await;
    f.create_desk(descendant.id, "Public desk", true).await;
    let scope = LearningScope::Department {
        department_id: department.id,
    };
    let source = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: scope.clone(),
                kind: LearningKind::Rule,
                text: "Restricted department guidance.".into(),
                label: None,
                access_level: AccessLevel::L6,
            },
        )
        .await
        .unwrap();
    let result = f
        .learning
        .fold_manual(
            f.owner,
            f.company,
            FoldLearningsInput {
                scope,
                target: FoldTarget::New {
                    slug: "restricted-department-guide".into(),
                    name: "Department guide".into(),
                    description: "Folded department guidance.".into(),
                },
                instructions: "Restricted department guidance.".into(),
                absorbs: vec![source.id],
            },
        )
        .await;
    assert!(
        matches!(result, Err(crate::app_error::AppError::Forbidden(message)) if message.contains("public desk"))
    );
    let state: String =
        sqlx::query_scalar("SELECT state FROM learnings WHERE company_id=$1 AND id=$2")
            .bind(f.company.as_uuid())
            .bind(source.id.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(state, "active");
}

#[tokio::test]
async fn learning_e2e_publish_move_checks_model_only_steps_on_still_bound_versions() {
    use crate::domain::entities::skill::{LayerSkillTarget, MAX_MODEL_ONLY_STEP_SKILL_BYTES};
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let initial = workflow(
        "target",
        json!({
            "target": classify(&key, "finish"), "finish": finish(),
        }),
    );
    let (definition, bound_version, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, initial, f.owner)
        .await;
    let (original_skill, original_revision) = f
        .create_skill(dept.id, "classifier-guide", "Frozen billing guidance.")
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Step {
                workflow_id: definition.as_uuid(),
                step_key: "target".into(),
            },
            original_skill,
        )
        .await
        .unwrap();
    let frozen_run = f
        .admit_binding(f.owner, binding, desk, json!({}), "classifier-before-move")
        .await;
    let claim = f.first_claim(frozen_run).await;
    let prepared = f
        .persistence
        .prepare_agent(&claim, lease())
        .await
        .unwrap()
        .expect_ready();
    assert_eq!(
        prepared.prepared.skills().items[0].revision_id,
        original_revision
    );
    let frozen = prepared.prepared.spec(claim.fence).unwrap();
    f.persistence
        .open_workflow_checkpoint(claim.fence, &frozen, lease())
        .await
        .unwrap();
    f.persistence
        .release_io(claim.fence, lease(), LeaseReleaseCause::LocalInterruption)
        .await
        .unwrap();
    let target = DefinitionTarget {
        company: f.company,
        actor: f.actor(f.owner),
        workflow: definition,
    };
    let definitions = f.engine.services().definitions(vec![], vec![]);
    let mut next = workflow(
        "old",
        json!({
            "old": agent_run(&key, "Collect the details.", "target"),
            "target": agent_run(&key, "Review the details.", "finish"),
            "finish": finish(),
        }),
    );
    next["workflow_id"] = json!(definition.as_uuid());
    definitions
        .save(SaveDraft {
            target,
            expected: Some(DraftRevision::new(1).unwrap()),
            content: DraftContent {
                title: "Agent steps".into(),
                description: String::new(),
                source: next.to_string(),
            },
        })
        .await
        .unwrap();
    definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(2).unwrap(),
            version: VersionId::new(Uuid::new_v4()),
            key: IdempotencyKey::parse("publish-agent-steps").unwrap(),
            practice_moves: vec![],
        })
        .await
        .unwrap();
    let (skill, _) = f
        .create_skill(
            dept.id,
            "oversized-step-guide",
            &"x".repeat(MAX_MODEL_ONLY_STEP_SKILL_BYTES + 1),
        )
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Step {
                workflow_id: definition.as_uuid(),
                step_key: "old".into(),
            },
            skill,
        )
        .await
        .unwrap();
    let still_bound: Uuid = sqlx::query_scalar(
        "SELECT config.version_id FROM workflow_bindings AS binding
          JOIN workflow_binding_revisions AS config ON config.company_id=binding.company_id
           AND config.binding_id=binding.id AND config.revision=binding.configuration_revision
         WHERE binding.company_id=$1 AND binding.id=$2 AND binding.active",
    )
    .bind(f.company.as_uuid())
    .bind(binding.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(still_bound, bound_version.as_uuid());

    next["entry"] = json!("target");
    next["steps"].as_object_mut().unwrap().remove("old");
    definitions
        .save(SaveDraft {
            target,
            expected: Some(DraftRevision::new(2).unwrap()),
            content: DraftContent {
                title: "Moved step".into(),
                description: String::new(),
                source: next.to_string(),
            },
        })
        .await
        .unwrap();
    let published = definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(3).unwrap(),
            version: VersionId::new(Uuid::new_v4()),
            key: IdempotencyKey::parse("publish-moved-guide").unwrap(),
            practice_moves: vec![PracticeMove::move_to("old", "target")],
        })
        .await;
    assert!(
        matches!(published, Err(crate::application::workflow::lifecycle::LifecycleError::Application(
            crate::app_error::AppError::BadRequest(message)
        )) if message.contains("skill.too_large_for_step"))
    );
    let step_key: String = sqlx::query_scalar(
        "SELECT step_key FROM layer_skills WHERE company_id=$1 AND workflow_id=$2 AND skill_id=$3",
    )
    .bind(f.company.as_uuid())
    .bind(definition.as_uuid())
    .bind(skill)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(step_key, "old");
    f.skills
        .update_company(
            f.owner,
            f.company.as_uuid(),
            original_skill,
            original_revision,
            SkillWrite {
                slug: "classifier-guide".into(),
                name: "Classifier guide".into(),
                description: "Current classifier guide.".into(),
                instructions: "Live replacement after the attempted move.".into(),
                access_level: None,
                files: None,
                required_tools: None,
                created_by: None,
            },
        )
        .await
        .unwrap();
    let retry = f.first_claim(frozen_run).await;
    assert_ne!(retry.fence.worker, claim.fence.worker);
    let replayed = f
        .persistence
        .prepare_agent(&retry, lease())
        .await
        .unwrap()
        .expect_ready();
    assert_eq!(
        replayed.prepared.skills().items[0].revision_id,
        original_revision
    );
    assert_eq!(
        replayed.prepared.spec(retry.fence).unwrap().prepared,
        frozen.prepared
    );
    f.persistence
        .release_io(retry.fence, lease(), LeaseReleaseCause::LocalInterruption)
        .await
        .unwrap();

    let mut llm = scripted(analyst, vec![LlmTurn::text("\"billing\"")]).await;
    f.drive_run_until(frozen_run, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    let sent = prompt(&requests[0]);
    assert!(sent.contains("Frozen billing guidance."));
    assert!(!sent.contains("Live replacement after the attempted move."));
}

#[tokio::test]
async fn learning_e2e_restored_skill_reaches_next_run_and_resumed_run_keeps_its_text() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Claims", "claims", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Claims Desk", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let original = "CLAIMS-V1: ask for the policy number first.";
    let edited = "CLAIMS-V2: ask for photos first.";
    let (skill, first_revision) = f.create_skill(dept.id, "claims-intake", original).await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Desk { channel_id: desk },
            skill,
        )
        .await
        .unwrap();
    let second = f
        .skills
        .update_company(
            f.owner,
            f.company.as_uuid(),
            skill,
            first_revision,
            SkillWrite {
                access_level: None,
                slug: "claims-intake".into(),
                name: "Skill claims-intake".into(),
                description: "Description for claims-intake".into(),
                instructions: edited.into(),
                files: None,
                required_tools: None,
                created_by: None,
            },
        )
        .await
        .unwrap();
    let source = workflow(
        "draft",
        json!({"draft": agent_run(&key, "New claim.", "finish"), "finish": finish()}),
    );
    let (_, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;

    // Freeze the second revision into a run's preparation, then give the lease back.
    let resumed = f
        .admit_binding(f.owner, binding, desk, json!({}), "j8-resumed")
        .await;
    let claim = f.first_claim(resumed).await;
    // As the engine's worker prepares it (`WorkflowEngine::for_tests` serves `agents.test`).
    let frozen = f
        .persistence
        .clone()
        .with_app_domain("agents.test")
        .prepare_agent(&claim, lease())
        .await
        .unwrap()
        .expect_ready();
    assert!(frozen.prepared.preamble().contains(edited));
    f.persistence
        .release_io(claim.fence, lease(), LeaseReleaseCause::LocalInterruption)
        .await
        .unwrap();

    let restored = f
        .skills
        .restore_company(
            f.owner,
            f.company.as_uuid(),
            skill,
            second.current_revision_id,
            first_revision,
        )
        .await
        .unwrap();
    assert_ne!(restored.current_revision_id, first_revision);

    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Resumed.\"")]).await;
    f.drive_run_until(resumed, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    let sent = prompt(&requests[0]);
    assert!(sent.contains(edited) && !sent.contains(original), "{sent}");
    assert_eq!(
        practices(&f, resumed, "draft").await,
        BTreeSet::from([(None, Some(second.current_revision_id), "desk".to_owned())])
    );

    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Next.\"")]).await;
    let next = f
        .admit_binding(f.owner, binding, desk, json!({}), "j8-next")
        .await;
    f.drive_run_until(next, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    let sent = prompt(&requests[0]);
    assert!(sent.contains(original) && !sent.contains(edited), "{sent}");
    assert_eq!(
        practices(&f, next, "draft").await,
        BTreeSet::from([(None, Some(restored.current_revision_id), "desk".to_owned())])
    );
}

/// 9. A renamed step: a new version renames `draft` to `compose` with a move; the step's
/// learnings follow, nothing is orphaned, and the renamed step follows them.
#[tokio::test]
async fn learning_e2e_renamed_step_moves_its_learnings() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Marketing", "marketing", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Campaigns", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
    let v1 = workflow(
        "draft",
        json!({"draft": agent_run(&key, "Write the newsletter.", "finish"), "finish": finish()}),
    );
    let (wf, _, _) = f
        .publish_and_bind(f.owner, dept.id, desk, v1, f.owner)
        .await;
    let rule = "Keep subject lines under 60 characters.";
    let learning = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: wf,
                    step_key: "draft".into(),
                },
                kind: LearningKind::Rule,
                text: rule.into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();

    let mut v2 = workflow(
        "compose",
        json!({"compose": agent_run(&key, "Write the newsletter.", "finish"), "finish": finish()}),
    );
    v2["workflow_id"] = json!(wf.as_uuid().to_string());
    let target = DefinitionTarget {
        company: f.company,
        actor: f.actor(f.owner),
        workflow: wf,
    };
    let definitions = f.engine.services().definitions(vec![], vec![]);
    definitions
        .save(SaveDraft {
            target,
            expected: Some(DraftRevision::new(1).unwrap()),
            content: DraftContent {
                title: "Newsletter".into(),
                description: String::new(),
                source: v2.to_string(),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(2).unwrap(),
            version,
            key: IdempotencyKey::parse("j9-rename").unwrap(),
            practice_moves: vec![PracticeMove::move_to("draft", "compose")],
        })
        .await
        .unwrap();
    let steps: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id, step_key, state FROM learnings WHERE company_id = $1 AND workflow_id = $2 \
          ORDER BY created_at",
    )
    .bind(f.company.as_uuid())
    .bind(wf.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    let active: Vec<_> = steps
        .iter()
        .filter(|(_, _, state)| state == "active")
        .collect();
    assert_eq!(active.len(), 1, "{steps:?}");
    assert_eq!(active[0].1, "compose");
    assert!(
        !steps
            .iter()
            .any(|(_, step, state)| step == "draft" && state == "active"),
        "nothing is left on the removed step: {steps:?}"
    );
    let moved = active[0].0;
    let _ = learning;

    let binding = bind_version(&f, desk, version, f.owner).await;
    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Newsletter.\"")]).await;
    let run = f
        .admit_binding(f.owner, binding, desk, json!({}), "j9-run")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(prompt(&requests[0]).contains(rule));
    assert_eq!(
        practices(&f, run, "compose").await,
        BTreeSet::from([(Some(moved), None, "step".to_owned())])
    );
}

/// 10. A quiet pass: with no signals and no scope near its cap the pass ends with zero model
/// calls.
#[tokio::test]
async fn learning_e2e_quiet_pass_makes_no_model_calls() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Calm", "calm", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let llm = scripted(analyst, vec![]).await;
    let pass = f.admit_pass(f.owner, dept.id, "j10-pass").await;
    assert_eq!(f.drive_run_until(pass, &["succeeded"]).await, "succeeded");
    assert_eq!(llm.finish().await.unwrap(), 0);
    let gather = f.step_output(pass, "gather").await.unwrap();
    assert_eq!(gather["state"], "empty", "{gather}");
}

#[tokio::test]
async fn learning_e2e_mixed_pass_reviews_internal_citations_and_sourceless_retire() {
    let f = Box::pin(FoldFixture::new()).await;
    let parent = f.create_dept("Operations", "operations", None).await;
    let dept = f.create_dept("Support", "support", Some(parent.id)).await;
    let (_, lead) = f.add_member(AccessLevel::L9).await;
    let (sponsor, sponsor_principal) = f.add_member(AccessLevel::L9).await;
    for (principal, role) in [
        (lead, DepartmentRole::Lead),
        (sponsor_principal, DepartmentRole::Sponsor),
    ] {
        f.departments
            .add_member(f.owner, f.company.as_uuid(), dept.id, principal)
            .await
            .unwrap();
        f.departments
            .assign_role(
                f.owner,
                f.company.as_uuid(),
                dept.id,
                DepartmentRoleAssignment {
                    principal,
                    role,
                    decider: role == DepartmentRole::Sponsor,
                },
            )
            .await
            .unwrap();
    }
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (_, source) = f.create_source_run(dept.id, desk, "mixed-source").await;
    let cited = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "The greeting is too formal.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let outsider = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "Keep the original refund limit.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    sqlx::query("UPDATE learning_signals SET external = true WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(outsider)
        .execute(f.pool())
        .await
        .unwrap();
    let target = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Verify high-value refunds.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let edit_target = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Use a formal greeting.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let scope = json!({"kind": "department", "department_id": dept.id});
    let proposed = json!([
        {"op": "edit", "scope": scope, "kind": "rule", "target": edit_target.id.as_uuid(),
         "text": "Use a short greeting.", "sources": [cited], "rationale": "Internal feedback"},
        {"op": "retire", "scope": scope, "kind": "rule", "target": target.id.as_uuid(),
         "sources": [], "rationale": "The rule may be obsolete"},
        {"op": "move_up", "scope": scope, "kind": "rule", "text": "Use a short greeting.",
         "sources": [cited], "rationale": "Operations also greets customers"}
    ]);
    let review = [kept(proposed[1].clone()), kept(proposed[2].clone())];
    let llm = scripted(analyst, vec![analyst_turn(proposed, json!([]))]).await;
    let run = f.admit_pass(f.owner, dept.id, "mixed-pass").await;
    assert_eq!(f.drive_run_until(run, &["waiting"]).await, "waiting");
    assert_eq!(llm.finish().await.unwrap(), 1);
    let gather = f.step_output(run, "gather").await.unwrap();
    let signals = gather["signals"].as_array().unwrap();
    assert!(signals.iter().any(|signal| signal["id"] == json!(cited)));
    assert!(signals.iter().any(|signal| signal["id"] == json!(outsider)));
    let apply = f.step_output(run, "apply_auto").await.unwrap();
    assert_eq!(apply["applied"], json!([]));
    let queued = apply["needs_review"].as_array().unwrap();
    assert_eq!(queued.len(), 3, "{apply}");
    assert_eq!(queued[0]["text"], "Use a short greeting.");
    assert_eq!(queued[1]["op"], "retire");
    let decision = decision_of(&f, run).await;
    let initial = f
        .persistence
        .read_decision(f.company, f.actor(f.owner), DecisionId(decision))
        .await
        .unwrap();
    assert!(initial.reviewers.contains(&lead.as_uuid()));
    assert!(initial.reviewers.contains(&sponsor_principal.as_uuid()));
    f.departments
        .clear_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            crate::application::ports::department::DepartmentRoleRemoval {
                role: DepartmentRole::Lead,
                principal: lead,
                successor: None,
            },
        )
        .await
        .unwrap();
    let reassigned = f
        .persistence
        .read_decision(f.company, f.actor(sponsor), DecisionId(decision))
        .await
        .unwrap();
    assert!(!reassigned.reviewers.contains(&lead.as_uuid()));
    assert!(reassigned.reviewers.contains(&sponsor_principal.as_uuid()));
    let submitted = f
        .submit_decision_as(
            sponsor,
            decision,
            "mixed-retire",
            "approve",
            json!({"items": review, "folds": []}),
        )
        .await
        .unwrap();
    assert_eq!(submitted.disposition, DecisionDisposition::Applied);
    f.drive_run_until(run, &["succeeded"]).await;
    let retirement: (String, Option<Uuid>) = sqlx::query_as(
        "SELECT retired_reason, retired_pass_run_id FROM learnings WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(target.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        retirement,
        ("pass_reviewed".to_owned(), Some(run.as_uuid()))
    );
    let parent_external: bool = sqlx::query_scalar(
        "SELECT external FROM learning_signals WHERE company_id=$1 AND run_id=$2 AND department_id=$3",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .bind(parent.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(parent_external);
    let cleanup = scripted(
        analyst,
        vec![LlmTurn::text(
            json!({
                "choice": "nothing_to_change",
                "data": {"changes": [], "folds": [], "handled": [], "notes": []},
            })
            .to_string(),
        )],
    )
    .await;
    let followup = f.admit_pass(f.owner, dept.id, "move-up-followup").await;
    assert_eq!(
        f.drive_run_until(followup, &["succeeded"]).await,
        "succeeded"
    );
    assert_eq!(cleanup.finish().await.unwrap(), 1);

    retire_managed_pass(&f, run).await;
    let overview = f
        .learning
        .department_overview(f.owner, f.company, dept.id)
        .await
        .unwrap();
    assert!(overview.retired.items.iter().any(|row| row.id == target.id));
}

fn copied_gather() -> Value {
    let mut copy = workflow(
        "gather",
        json!({
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}},
                "routes": {"success": "finish"}},
            "finish": finish()
        }),
    );
    copy["limits"]["max_context_bytes"] = json!(524288);
    copy
}

fn copied_apply() -> Value {
    let mut apply_copy = workflow(
        "apply",
        json!({"apply": {"type": "learning.apply",
                        "with": {"changes": {"literal": []}, "handled": {"literal": []}},
                        "routes": {"success": "$end"}}}),
    );
    apply_copy["output_schema"] = json!({"type": "object"});
    apply_copy
}

#[derive(Clone, Debug, PartialEq, Eq, sqlx::FromRow)]
struct PassClaim {
    job_id: Uuid,
    step_id: String,
    worker_id: Uuid,
    execution_generation: Uuid,
    lock_expires_at: chrono::DateTime<chrono::Utc>,
}

async fn live_pass_claim(f: &FoldFixture, run: RunId) -> Result<Option<PassClaim>, sqlx::Error> {
    sqlx::query_as(
        "SELECT job.id AS job_id, execution.step_id, job.worker_id,
                job.execution_generation, job.lock_expires_at
         FROM background_tasks AS job
         JOIN workflow_executions AS execution
           ON job.company_id = execution.company_id AND job.workflow_execution_id = execution.id
         WHERE execution.company_id = $1 AND execution.run_id = $2
           AND job.status = 'processing' AND job.lock_expires_at > clock_timestamp()",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(f.pool())
    .await
}

#[tokio::test]
async fn learning_e2e_concurrent_pass_worker_progress() {
    Box::pin(concurrent_pass_worker_progress(PassOrder::CompletionFirst)).await;
    Box::pin(concurrent_pass_worker_progress(PassOrder::WatcherFirst)).await;
}

async fn concurrent_pass_worker_progress(order: PassOrder) {
    let f = Box::pin(FoldFixture::new()).await;
    let (pass, llm) = Box::pin(prepare_competing_pass(&f, order, check_pass_request)).await;
    let states = Box::pin(pass.drive(wait_for_proposal))
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(states.iter().filter(|state| *state == "failed").count(), 1);
    assert_eq!(
        states.iter().filter(|state| *state == "completed").count(),
        1
    );
    assert_eq!(llm.finish().await.unwrap(), 1);
}

fn check_pass_request(request: &ScriptedRequest) -> Result<(), &'static str> {
    if request.method == "POST"
        && request.path == "/chat/completions"
        && request.body["model"] == SCRIPTED_MODEL
    {
        Ok(())
    } else {
        Err("expected analyst Chat Completions request")
    }
}

async fn prepare_competing_pass(
    f: &FoldFixture,
    order: PassOrder,
    check_request: fn(&ScriptedRequest) -> Result<(), &'static str>,
) -> (CompetingPass<'_>, ScriptedLlm) {
    let dept = f.create_dept("Concurrent pass", "concurrent", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (_, source) = f
        .create_source_run(dept.id, desk, "concurrent-source")
        .await;
    let signal = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "Check the recipient.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let (_, _, gather) = f
        .publish_and_bind(f.owner, dept.id, desk, copied_gather(), f.owner)
        .await;
    let managed = f.admit_pass(f.owner, dept.id, "concurrent-managed").await;
    let (arrived, at_model) = oneshot::channel();
    let (release_model, release) = oneshot::channel();
    let turn = LlmTurn::text(
        json!({
            "choice": "nothing_to_change",
            "data": {"changes": [], "folds": [], "handled": [signal], "notes": []}
        })
        .to_string(),
    );
    let mut response = ScriptedResponse::turn(turn, 0);
    response.barrier = Some((arrived, release));
    let llm = scripted_scenario(vec![ScriptedExchange::new(check_request, response)]).await;
    register_scripted_agent_base_url(analyst, &llm.base_url);
    (
        CompetingPass {
            fixture: f,
            desk,
            copy_binding: gather,
            managed,
            at_model,
            release_model,
            order,
        },
        llm,
    )
}

async fn assert_no_copied_runs(f: &FoldFixture, binding: WorkflowBindingId) {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(binding.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn learning_e2e_concurrent_pass_worker_failed_watch_drains() {
    let f = Box::pin(FoldFixture::new()).await;
    let (pass, llm) = Box::pin(prepare_competing_pass(
        &f,
        PassOrder::CompletionFirst,
        check_pass_request,
    ))
    .await;
    let copy_binding = pass.copy_binding;
    let result = timeout(
        RUN_WATCH_LIMIT,
        Box::pin(pass.drive(async |f, mut claim: PassClaim| {
            wait_for_proposal(f, claim.clone()).await?;
            // Simulate a first observer reading the wrong generation after the real model completes.
            claim.execution_generation = Uuid::new_v4();
            wait_for_proposal(f, claim).await
        })),
    )
    .await
    .expect("workers must drain after a failed proposal watch");
    assert_eq!(result.unwrap_err(), sqlx::Error::RowNotFound.to_string());
    assert_no_copied_runs(&f, copy_binding).await;
    assert_eq!(llm.finish().await.unwrap(), 1);
}

#[tokio::test]
async fn learning_e2e_concurrent_pass_worker_broken_barrier_drains() {
    let f = Box::pin(FoldFixture::new()).await;
    let (pass, llm) = Box::pin(prepare_competing_pass(
        &f,
        PassOrder::CompletionFirst,
        |request| {
            check_pass_request(request)?;
            Err("injected model barrier failure")
        },
    ))
    .await;
    let copy_binding = pass.copy_binding;
    let result = timeout(RUN_WATCH_LIMIT, Box::pin(pass.drive(wait_for_proposal)))
        .await
        .expect("workers must drain after the model barrier closes");
    assert_eq!(result.unwrap_err(), "managed proposal model arrival closed");
    assert_no_copied_runs(&f, copy_binding).await;
    assert_eq!(
        llm.finish().await.unwrap_err(),
        "request mismatch: injected model barrier failure"
    );
}

#[tokio::test]
async fn learning_e2e_concurrent_pass_worker_missing_run_drains() {
    let f = Box::pin(FoldFixture::new()).await;
    let missing = RunId::new(Uuid::new_v4());
    let result = timeout(
        RUN_WATCH_LIMIT,
        Box::pin(f.drive_run_watches(
            [(
                WorkflowWorkerId(Uuid::new_v4()),
                f.wait_for_run(missing, &["failed"]),
            )],
            async { Ok(()) },
        )),
    )
    .await
    .expect("workers must drain after a run status read fails");
    let error = result.unwrap_err();
    assert!(error.contains(&missing.as_uuid().to_string()), "{error}");
    assert!(
        error.contains(&sqlx::Error::RowNotFound.to_string()),
        "{error}"
    );
}

#[derive(Debug)]
enum PassOrder {
    CompletionFirst,
    WatcherFirst,
}

enum PassTarget {
    CopiedRun(RunId),
    Proposal(PassClaim),
}

struct PassWatch {
    target: PassTarget,
    confirmed: oneshot::Sender<()>,
}

impl PassTarget {
    fn assign(self, watch: oneshot::Sender<PassWatch>) -> Result<oneshot::Receiver<()>, String> {
        let (confirmed, completion) = oneshot::channel();
        watch
            .send(PassWatch {
                target: self,
                confirmed,
            })
            .map_err(|_| "pass watch closed before assignment".to_owned())?;
        Ok(completion)
    }
}

async fn wait_for_pass_watch(
    confirmed: oneshot::Receiver<()>,
    limit: Duration,
    label: &str,
) -> Result<(), String> {
    timeout(limit, confirmed)
        .await
        .map_err(|_| format!("timed out waiting for {label}"))?
        .map_err(|_| format!("{label} watch closed before confirmation"))
}

async fn wait_for_proposal(f: &FoldFixture, claim: PassClaim) -> Result<String, String> {
    timeout(RUN_WATCH_LIMIT, async {
        loop {
            let status: String = sqlx::query_scalar(
                "SELECT attempt.status
                 FROM task_attempts AS attempt
                 JOIN background_tasks AS job ON job.id = attempt.task_id
                 WHERE job.company_id = $1 AND attempt.task_id = $2
                   AND attempt.execution_generation = $3 AND attempt.worker_id = $4",
            )
            .bind(f.company.as_uuid())
            .bind(claim.job_id)
            .bind(claim.execution_generation)
            .bind(claim.worker_id)
            .fetch_one(f.pool())
            .await
            .map_err(|error| error.to_string())?;
            match status.as_str() {
                "completed" => return Ok(status),
                "processing" => tokio::time::sleep(Duration::from_millis(20)).await,
                _ => return Err(format!("managed proposal stopped with {status}")),
            }
        }
    })
    .await
    .map_err(|_| {
        format!(
            "timed out waiting for managed proposal generation {}",
            claim.execution_generation
        )
    })?
}

struct CompetingPass<'a> {
    fixture: &'a FoldFixture,
    desk: Uuid,
    copy_binding: WorkflowBindingId,
    managed: RunId,
    at_model: oneshot::Receiver<()>,
    release_model: oneshot::Sender<()>,
    order: PassOrder,
}

impl CompetingPass<'_> {
    async fn drive(
        self,
        watch_proposal: impl AsyncFn(&FoldFixture, PassClaim) -> Result<String, String>,
    ) -> Result<Vec<String>, String> {
        let f = self.fixture;
        let managed = self.managed;
        let start = Instant::now();
        let workers = [(); 2].map(|()| WorkflowWorkerId(Uuid::new_v4()));
        let [(target_a, watch_a), (target_b, watch_b)] = workers.map(|worker| {
            let (send, target) = oneshot::channel::<PassWatch>();
            let watch_proposal = &watch_proposal;
            let watch = async move {
                let PassWatch { target, confirmed } = target
                    .await
                    .map_err(|_| "pass watch target closed".to_owned())?;
                let (subject, state) = match target {
                    PassTarget::CopiedRun(run) => {
                        (run.as_uuid(), f.wait_for_run(run, &["failed"]).await)
                    }
                    PassTarget::Proposal(claim) => {
                        (claim.execution_generation, watch_proposal(f, claim).await)
                    }
                };
                eprintln!(
                    "{:?} worker {} settled {}: {}",
                    start.elapsed(),
                    worker.0,
                    subject,
                    state.as_deref().unwrap_or("error"),
                );
                let state = state?;
                // In watcher-first order the schedule finishes after releasing the model.
                let _ = confirmed.send(());
                Ok(state)
            };
            (send, (worker, watch))
        });
        let states = Box::pin(f.drive_run_watches(
            [watch_a, watch_b],
            self.schedule(workers, [target_a, target_b], start),
        ))
        .await?;
        eprintln!(
            "{:?} final managed live claim: {:?}",
            start.elapsed(),
            live_pass_claim(f, managed).await
        );
        Ok(states)
    }

    async fn schedule(
        self,
        workers: [WorkflowWorkerId; 2],
        [target_a, target_b]: [oneshot::Sender<PassWatch>; 2],
        start: Instant,
    ) -> Result<(), String> {
        let f = self.fixture;
        timeout(RUN_WATCH_LIMIT, self.at_model)
            .await
            .map_err(|_| "timed out waiting for managed proposal model arrival".to_owned())?
            .map_err(|_| "managed proposal model arrival closed".to_owned())?;
        let claim = live_pass_claim(f, self.managed)
            .await
            .map_err(|error| format!("reading managed proposal claim: {error}"))?
            .ok_or("analyst has no committed claim")?;
        eprintln!(
            "{:?} managed {} claim {:?}, order={:?}",
            start.elapsed(),
            self.managed.as_uuid(),
            claim,
            self.order
        );
        if claim.step_id != "propose" {
            return Err(format!("expected propose claim, got {}", claim.step_id));
        }
        let owner = WorkflowWorkerId(claim.worker_id);
        let [copy_target, proposal_target] = match workers {
            [first, _] if first == owner => [target_a, target_b],
            [_, second] if second == owner => [target_b, target_a],
            _ => {
                return Err(format!(
                    "claim owner {} is outside the worker group",
                    owner.0
                ));
            }
        };
        let proposal_confirmed = PassTarget::Proposal(claim.clone()).assign(proposal_target)?;

        let pending_release = match self.order {
            PassOrder::CompletionFirst => {
                self.release_model
                    .send(())
                    .map_err(|_| "model release barrier closed")?;
                wait_for_pass_watch(proposal_confirmed, RUN_WATCH_LIMIT, "managed proposal")
                    .await?;
                None
            }
            PassOrder::WatcherFirst => Some(self.release_model),
        };
        let copied = f
            .try_admit_binding(
                f.owner,
                self.copy_binding,
                self.desk,
                json!({}),
                "concurrent-copy-gather",
            )
            .await?;
        let copy_confirmed = PassTarget::CopiedRun(copied).assign(copy_target)?;
        if let Some(release_model) = pending_release {
            wait_for_pass_watch(copy_confirmed, Duration::from_secs(8), "copied gather").await?;
            let held = live_pass_claim(f, self.managed)
                .await
                .map_err(|error| format!("checking held managed proposal claim: {error}"))?;
            if held.as_ref() != Some(&claim) {
                return Err(format!(
                    "expected held claim {claim:?} before model release, got {held:?}"
                ));
            }
            eprintln!(
                "{:?} releasing model after owner {} observed copied gather",
                start.elapsed(),
                owner.0
            );
            release_model
                .send(())
                .map_err(|_| "model release barrier closed")?;
        }
        Ok(())
    }
}

#[tokio::test]
async fn learning_e2e_only_registered_pass_can_claim_the_department_queue() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Managed pass", "managed", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (_, source) = f
        .create_source_run(dept.id, desk, "registered-source")
        .await;
    let signal = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "Check the recipient.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let mut copy = copied_gather();
    let (copy_workflow, copy_version, copy_binding) = f
        .publish_and_bind(f.owner, dept.id, desk, copy.clone(), f.owner)
        .await;
    let copied = f
        .admit_binding(f.owner, copy_binding, desk, json!({}), "copied-pass")
        .await;
    let apply_copy = copied_apply();
    let (_, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, apply_copy, f.owner)
        .await;
    let copied_apply = f
        .admit_binding(f.owner, binding, desk, json!({}), "copied-apply")
        .await;
    let managed = f.admit_pass(f.owner, dept.id, "managed-pass").await;
    let no_change = LlmTurn::text(
        json!({
            "choice": "nothing_to_change",
            "data": {"changes": [], "folds": [], "handled": [signal], "notes": []}
        })
        .to_string(),
    );
    let llm = scripted(analyst, vec![no_change]).await;

    let [copied_state, copied_apply_state, managed_state] = Box::pin(f.drive_runs_until([
        (copied, &["failed"]),
        (copied_apply, &["failed"]),
        (managed, &["waiting"]),
    ]))
    .await;
    assert_eq!(
        (copied_state.as_str(), managed_state.as_str()),
        ("failed", "waiting")
    );
    assert_eq!(copied_apply_state, "failed");
    assert_eq!(llm.finish().await.unwrap(), 1);
    let registered: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id=$1 AND id=ANY($2) AND is_learning_pass",
    )
    .bind(f.company.as_uuid())
    .bind([copied.as_uuid(), copied_apply.as_uuid(), managed.as_uuid()])
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(registered, vec![managed.as_uuid()]);
    let state: (String, Option<Uuid>) = sqlx::query_as(
        "SELECT state, pass_run_id FROM learning_signals WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(signal)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(state, ("claimed".to_owned(), Some(managed.as_uuid())));
    let view = f
        .persistence
        .read_decision(
            f.company,
            f.actor(f.owner),
            DecisionId(decision_of(&f, managed).await),
        )
        .await
        .unwrap();
    assert_eq!(view.proposal["dismissals"], json!([signal]));
    assert_eq!(
        submit(
            &f,
            view.decision.0,
            "dismiss-feedback",
            "approve",
            json!({"items": [], "folds": []}),
            "",
            None
        )
        .await
        .disposition,
        DecisionDisposition::Applied,
    );
    f.drive_run_until(managed, &["succeeded"]).await;
    let state: String =
        sqlx::query_scalar("SELECT state FROM learning_signals WHERE company_id=$1 AND id=$2")
            .bind(f.company.as_uuid())
            .bind(signal)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(state, "dismissed");

    use super::learning_pass_tests::register_test_pass;
    register_test_pass(
        f.pool(),
        f.company,
        dept.id,
        (copy_workflow, copy_version, copy_binding),
    )
    .await;
    let stale = f
        .admit_binding(
            f.owner,
            copy_binding,
            desk,
            json!({}),
            "before-version-change",
        )
        .await;

    copy["workflow_id"] = json!(copy_workflow.as_uuid());
    copy["limits"]["max_context_bytes"] = json!(262144);
    let target = DefinitionTarget {
        company: f.company,
        actor: f.actor(f.owner),
        workflow: copy_workflow,
    };
    let definitions = f.engine.services().definitions(vec![], vec![]);
    definitions
        .save(SaveDraft {
            target,
            expected: Some(DraftRevision::new(1).unwrap()),
            content: DraftContent {
                title: "Next pass version".into(),
                description: String::new(),
                source: copy.to_string(),
            },
        })
        .await
        .unwrap();
    let next_version = VersionId::new(Uuid::new_v4());
    definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(2).unwrap(),
            version: next_version,
            key: IdempotencyKey::parse("next-pass-version").unwrap(),
            practice_moves: vec![],
        })
        .await
        .unwrap();
    register_test_pass(
        f.pool(),
        f.company,
        dept.id,
        (copy_workflow, next_version, copy_binding),
    )
    .await;
    let wrong = f
        .admit_binding(
            f.owner,
            copy_binding,
            desk,
            json!({}),
            "after-version-change",
        )
        .await;
    for (run, was_registered) in [(stale, true), (wrong, false)] {
        let identity: (Uuid, Uuid, bool) = sqlx::query_as(
            "SELECT binding_id, version_id, is_learning_pass FROM workflow_runs
              WHERE company_id=$1 AND id=$2",
        )
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(
            identity,
            (
                copy_binding.as_uuid(),
                copy_version.as_uuid(),
                was_registered
            )
        );
        assert_eq!(f.drive_run_until(run, &["failed"]).await, "failed");
        assert!(f.step_output(run, "gather").await.is_none());
    }
}

#[tokio::test]
async fn learning_e2e_low_clearance_manager_and_reviewer_only_member_cannot_apply_high_item() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    let (manager, manager_principal) = f.add_member(AccessLevel::L2).await;
    let (reviewer, reviewer_principal) = f.add_member(AccessLevel::L9).await;
    for (principal, role) in [
        (manager_principal, DepartmentRole::Lead),
        (reviewer_principal, DepartmentRole::Reviewer),
    ] {
        f.departments
            .add_member(f.owner, f.company.as_uuid(), dept.id, principal)
            .await
            .unwrap();
        f.departments
            .assign_role(
                f.owner,
                f.company.as_uuid(),
                dept.id,
                DepartmentRoleAssignment {
                    principal,
                    role,
                    decider: false,
                },
            )
            .await
            .unwrap();
    }
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    f.set_dept_mode(manager, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (_, source) = f.create_source_run(dept.id, desk, "clearance-source").await;
    let signal = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "Check the recipient.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let proposed = json!({
        "op": "add", "scope": {"kind": "department", "department_id": dept.id},
        "kind": "rule", "text": "Verify the recipient.", "level": 9,
        "sources": [signal], "rationale": "Internal feedback"
    });
    let llm = scripted(analyst, vec![analyst_turn(json!([proposed]), json!([]))]).await;
    let run = f.admit_pass(manager, dept.id, "clearance-pass").await;
    assert_eq!(f.drive_run_until(run, &["waiting"]).await, "waiting");
    assert_eq!(llm.finish().await.unwrap(), 1);
    let auto = f.step_output(run, "apply_auto").await.unwrap();
    assert_eq!(auto["applied"], json!([]));
    assert_eq!(auto["needs_review"][0]["level"], 9);

    let decision = decision_of(&f, run).await;
    let view = f
        .persistence
        .read_decision(f.company, f.actor(f.owner), DecisionId(decision))
        .await
        .unwrap();
    assert!(!view.reviewers.contains(&manager_principal.as_uuid()));
    assert!(!view.reviewers.contains(&reviewer_principal.as_uuid()));
    assert!(
        f.submit_decision_as(
            reviewer,
            decision,
            "reviewer-only",
            "approve",
            json!({"items": [kept(proposed.clone())], "folds": []}),
        )
        .await
        .is_err()
    );
    assert!(
        f.submit_decision_as(
            manager,
            decision,
            "under-cleared",
            "approve",
            json!({"items": [kept(proposed.clone())], "folds": []}),
        )
        .await
        .is_err()
    );
    let submission = submit(
        &f,
        decision,
        "owner-approved",
        "approve",
        json!({"items": [kept(proposed)], "folds": []}),
        "",
        None,
    )
    .await;
    assert_eq!(submission.disposition, DecisionDisposition::Applied);
    f.drive_run_until(run, &["succeeded"]).await;
    let review = f.step_output(run, "apply_review").await.unwrap();
    assert_eq!(review["applied"].as_array().unwrap().len(), 1);
    assert_eq!(review["refused"], json!([]));
}

#[tokio::test]
async fn learning_e2e_step_review_requires_authority_over_its_definition() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    let owning_dept = f
        .create_dept("Definition owners", "definitions", None)
        .await;
    let (manager_user, manager) = f.add_member(AccessLevel::L9).await;
    f.departments
        .add_member(f.owner, f.company.as_uuid(), dept.id, manager)
        .await
        .unwrap();
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: manager,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (_, practice_agent) = proposing_agent(&f).await;
    let target_workflow = workflow(
        "draft",
        json!({
            "draft": agent_run(&practice_agent, "Write a response.", "finish"),
            "finish": finish()
        }),
    );
    let (definition, _, _) = f
        .publish_and_bind(
            f.owner,
            owning_dept.id,
            desk,
            target_workflow.clone(),
            f.owner,
        )
        .await;
    let other_desk = f.create_desk(owning_dept.id, "Other desk", false).await;
    let (other_definition, _, _) = f
        .publish_and_bind(
            f.owner,
            owning_dept.id,
            other_desk,
            target_workflow,
            f.owner,
        )
        .await;
    let (_, source) = f
        .create_source_run(dept.id, desk, "step-manager-source")
        .await;
    let signal = f
        .insert_signal(
            dept.id,
            desk,
            source,
            Some(definition),
            Some("draft"),
            "Check the recipient.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let proposed = json!({
        "op": "add", "scope": {"kind": "step", "workflow_id": definition.as_uuid(), "step_key":"draft"},
        "kind": "rule", "text": "Verify the recipient.", "level": 0,
        "sources": [signal], "rationale": "Internal workflow feedback"
    });
    let llm = scripted(analyst, vec![analyst_turn(json!([proposed]), json!([]))]).await;
    let run = f.admit_pass(f.owner, dept.id, "step-manager-pass").await;
    assert_eq!(f.drive_run_until(run, &["waiting"]).await, "waiting");
    assert_eq!(llm.finish().await.unwrap(), 1);
    let view = f
        .persistence
        .read_decision(
            f.company,
            f.actor(f.owner),
            DecisionId(decision_of(&f, run).await),
        )
        .await
        .unwrap();
    assert_eq!(
        view.proposal["items"][0]["scope"]["workflow_id"],
        json!(definition.as_uuid())
    );
    assert!(view.reviewers.contains(&manager.as_uuid()));
    let mut retargeted = proposed.clone();
    retargeted["scope"]["workflow_id"] = json!(other_definition.as_uuid());
    assert!(
        f.submit_decision_as(
            manager_user,
            view.decision.0,
            "unmanaged-step",
            "approve",
            json!({"items": [kept(retargeted)], "folds": []}),
        )
        .await
        .is_err()
    );
    let submission = f
        .submit_decision_as(
            manager_user,
            view.decision.0,
            "step-manager-approved",
            "approve",
            json!({"items": [kept(proposed)], "folds": []}),
        )
        .await
        .unwrap();
    assert_eq!(submission.disposition, DecisionDisposition::Applied);
    assert_eq!(f.drive_run_until(run, &["succeeded"]).await, "succeeded");
    let output = f.step_output(run, "apply_review").await.unwrap();
    assert_eq!(output["applied"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn learning_e2e_uncited_restricted_practice_sets_internal_pass_floor() {
    let f = Box::pin(FoldFixture::new()).await;
    let parent = f.create_dept("Finance", "finance", None).await;
    let dept = f.create_dept("Support", "support", Some(parent.id)).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (_, source) = f
        .create_source_run(dept.id, desk, "restricted-source")
        .await;
    let cited = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "The greeting is too formal.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let scope = LearningScope::Department {
        department_id: dept.id,
    };
    let restricted_text = "The internal approval code is HERON.";
    let _secret = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: scope.clone(),
                kind: LearningKind::Rule,
                text: restricted_text.into(),
                label: None,
                access_level: AccessLevel::L6,
            },
        )
        .await
        .unwrap();
    let scope = json!({"kind": "department", "department_id": dept.id});
    let changes = json!([
        {"op": "add", "scope": scope, "kind": "rule", "text": restricted_text,
         "level": 0, "sources": [cited], "rationale": "Internal feedback"},
        {"op": "move_up", "scope": scope, "kind": "rule", "text": restricted_text,
         "level": 0, "sources": [cited], "rationale": "Useful in the parent department"}
    ]);
    let mut llm = scripted(analyst, vec![analyst_turn(changes, json!([]))]).await;
    let run = f.admit_pass(f.owner, dept.id, "restricted-pass").await;
    assert_eq!(f.drive_run_until(run, &["waiting"]).await, "waiting");
    let requests = llm.observed();
    assert_eq!(llm.finish().await.unwrap(), 1);
    assert!(prompt(&requests[0]).contains(restricted_text));
    let apply = f.step_output(run, "apply_auto").await.unwrap();
    assert_eq!(apply["applied"], json!([]));
    let items = apply["needs_review"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(item["external"], false);
        assert_eq!(item["max_source_level"], 6);
        assert_eq!(item["level"], 6);
    }
    let leaked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM learning_signals WHERE company_id=$1 AND run_id=$2 AND department_id=$3",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .bind(parent.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(leaked, 0);
}

#[tokio::test]
async fn learning_e2e_review_revocation_keeps_all_refusals_and_preserves_feedback() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    let (reviewer, principal) = f.add_member(AccessLevel::L9).await;
    f.departments
        .add_member(f.owner, f.company.as_uuid(), dept.id, principal)
        .await
        .unwrap();
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let (_, source) = f
        .create_source_run(dept.id, desk, "review-revocation-source")
        .await;
    let cited = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "Update the opening.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let dismissal = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "A duplicate observation.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let changes = (0..limits::MAX_PROPOSED_CHANGES)
        .map(|index| {
            json!({
                "op": "add", "scope": {"kind":"department", "department_id":dept.id},
                "kind": "rule", "text": format!("Check condition {index}."),
                "level": 0, "sources": [cited], "rationale": "Review the opening"
            })
        })
        .collect::<Vec<_>>();
    let turn = LlmTurn::text(
        json!({
            "choice": "propose_changes",
            "data": {"changes": changes, "folds": [], "handled": [dismissal], "notes": []},
        })
        .to_string(),
    );
    let llm = scripted(analyst, vec![turn]).await;
    let run = f.admit_pass(f.owner, dept.id, "review-revocation").await;
    f.drive_run_until(run, &["waiting"]).await;
    assert_eq!(llm.finish().await.unwrap(), 1);
    let decision = decision_of(&f, run).await;
    let items = changes.into_iter().map(kept).collect::<Vec<_>>();
    assert_eq!(
        f.submit_decision_as(
            reviewer,
            decision,
            "review-before-revoke",
            "approve",
            json!({"items":items, "folds":[]})
        )
        .await
        .unwrap()
        .disposition,
        DecisionDisposition::Applied,
    );
    f.departments
        .clear_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            crate::application::ports::department::DepartmentRoleRemoval {
                role: DepartmentRole::Lead,
                principal,
                successor: None,
            },
        )
        .await
        .unwrap();
    f.drive_run_until(run, &["succeeded"]).await;
    let output = f.step_output(run, "apply_review").await.unwrap();
    assert_eq!(output["applied"], json!([]));
    let refused = output["refused"].as_array().unwrap();
    assert_eq!(refused.len(), limits::MAX_PROPOSED_CHANGES);
    assert!(
        refused
            .iter()
            .all(|item| item["code"] == "learning.not_authorized")
    );
    assert!(output["dismissal_refusal"].is_string());
    let still_claimed: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM learning_signals WHERE company_id=$1 AND pass_run_id=$2 AND state='claimed'",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(
        still_claimed.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([cited, dismissal]),
    );
    let projected =
        crate::adapters::persistence::workflow::learning_steps::review_view::load_learning_review(
            &f.persistence,
            f.company,
            f.actor(f.owner),
            DecisionId(decision),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(
        projected
            .refusals
            .iter()
            .any(|message| message.contains("dismiss"))
    );
}

#[tokio::test]
async fn learning_e2e_inherited_pressure_does_not_call_the_analyst() {
    let f = Box::pin(FoldFixture::new()).await;
    let parent = f
        .create_dept("Pressure parent", "pressure-parent", None)
        .await;
    let child = f
        .create_dept("Pressure child", "pressure-child", Some(parent.id))
        .await;
    f.set_dept_mode(f.owner, child.id, LearningMode::Review)
        .await;
    for (unit, count) in [(parent.id, 12), (child.id, 6)] {
        for number in 0..count {
            f.learning
                .add_manual(
                    f.owner,
                    f.company,
                    AddLearning {
                        scope: LearningScope::Department {
                            department_id: unit,
                        },
                        kind: LearningKind::Rule,
                        text: format!("Check request field {number}."),
                        label: None,
                        access_level: AccessLevel::PUBLIC,
                    },
                )
                .await
                .unwrap();
        }
    }
    let (_, analyst) = f.pass_binding_and_analyst(child.id).await;
    let llm = scripted(analyst, vec![]).await;
    for index in 0..3 {
        let pass = f
            .admit_pass(f.owner, child.id, &format!("ancestor-pressure-{index}"))
            .await;
        assert_eq!(f.drive_run_until(pass, &["succeeded"]).await, "succeeded");
        let gather = f.step_output(pass, "gather").await.unwrap();
        assert_eq!(gather["state"], "empty");
        assert_eq!(gather["caps"]["department_rules"]["used"], 6);
        assert_eq!(gather["caps"]["department_chain"]["fold_due"], true);
        assert!(gather["signals"].as_array().unwrap().is_empty());
    }
    assert_eq!(llm.finish().await.unwrap(), 0);
}

#[tokio::test]
async fn learning_e2e_large_gather_fits_managed_pass_context() {
    use crate::application::workflow::learning_steps::WorkflowLearningSteps;
    use crate::domain::entities::skill::MAX_SKILL_INSTRUCTIONS_BYTES;
    let f = Box::pin(FoldFixture::new()).await;
    let unit = f.create_dept("Large gather", "large-gather", None).await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let (_, analyst) = f.pass_binding_and_analyst(unit.id).await;
    let text = "x".repeat(MAX_SKILL_INSTRUCTIONS_BYTES - 256);
    for desk_index in 0..5 {
        let desk = f
            .create_desk(unit.id, &format!("Large desk {desk_index}"), false)
            .await;
        for rule in 0..15 {
            f.learning
                .add_manual(
                    f.owner,
                    f.company,
                    AddLearning {
                        scope: LearningScope::Desk { channel_id: desk },
                        kind: LearningKind::Rule,
                        text: format!("Check desk entry {rule}."),
                        label: None,
                        access_level: AccessLevel::PUBLIC,
                    },
                )
                .await
                .unwrap();
        }
        for skill_index in 0..8 {
            let (skill, _) = f
                .create_skill(unit.id, &format!("guide-{desk_index}-{skill_index}"), &text)
                .await;
            f.skills
                .attach_layer_skill(
                    f.owner,
                    f.company.as_uuid(),
                    LayerSkillTarget::Desk { channel_id: desk },
                    skill,
                )
                .await
                .unwrap();
        }
    }
    let nothing = LlmTurn::text(
        json!({
            "choice": "nothing_to_change",
            "data": {"changes": [], "folds": [], "handled": [], "notes": []}
        })
        .to_string(),
    );
    let mut llm = scripted(analyst, vec![nothing]).await;
    let pass = f.admit_pass(f.owner, unit.id, "large-gather-pass").await;
    let claim = f.first_claim(pass).await;
    let gather = f.persistence.gather(&claim).await.unwrap();
    assert_eq!(gather["state"], "ready");
    assert!(gather["fold_skills"].as_array().unwrap().len() < 40);
    assert!(serde_json::to_vec(&gather).unwrap().len() < 524_288);
    assert_eq!(f.persistence.gather(&claim).await.unwrap(), gather);
    f.persistence
        .release_io(claim.fence, lease(), LeaseReleaseCause::LocalInterruption)
        .await
        .unwrap();
    assert_eq!(
        f.drive_run_until(pass, &["failed", "succeeded"]).await,
        "succeeded"
    );
    let requests = llm.observed();
    assert_eq!(requests.len(), 1);
    let request = prompt(&requests[0]);
    for field in ["runs_with", "signals_after", "\"idle\""] {
        assert!(
            !request.contains(field),
            "{field} appeared in the analyst request"
        );
    }
    assert_eq!(llm.finish().await.unwrap(), 1);
}

#[tokio::test]
async fn learning_e2e_declined_fold_stays_quiet_and_refuses_a_later_reproposal() {
    let f = Box::pin(FoldFixture::new()).await;
    let unit = f.create_dept("Fold declines", "fold-declines", None).await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(unit.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(unit.id).await;
    let mut ids = Vec::new();
    for index in 0..9 {
        let row = f
            .learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: unit.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Check return field {index}."),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        ids.push(row.id.as_uuid());
    }
    let fold = json!({
        "scope": {"kind": "department", "department_id": unit.id},
        "target": {"kind": "new", "slug": "return-fields", "name": "Return fields", "description": "Review return fields."},
        "instructions": "Check the first two fields on every return.",
        "absorbs": &ids[..2],
        "rationale": "One checklist keeps the two checks together."
    });
    let llm = scripted(
        analyst,
        vec![
            analyst_turn(json!([]), json!([fold.clone()])),
            analyst_turn(json!([]), json!([fold])),
        ],
    )
    .await;
    let first = f.admit_pass(f.owner, unit.id, "decline-first").await;
    assert_eq!(f.drive_run_until(first, &["waiting"]).await, "waiting");
    let decision = decision_of(&f, first).await;
    let view = f
        .persistence
        .read_decision(f.company, f.actor(f.owner), DecisionId(decision))
        .await
        .unwrap();
    let command = SubmitDecision {
        company: f.company,
        actor: f.actor(f.owner),
        decision: DecisionId(decision),
        command_key: DecisionCommandKey::parse("decline-fold").unwrap(),
        expected_revision: view.revision,
        expected_artifact: view.artifact_digest,
        choice: "reject".into(),
        feedback: String::new(),
        data: json!({"items": [], "folds": []}),
        teach: None,
    };
    let result = f
        .persistence
        .submit_decision(command.clone())
        .await
        .unwrap();
    assert_eq!(result.disposition, DecisionDisposition::Applied);
    assert_eq!(
        f.persistence
            .submit_decision(command)
            .await
            .unwrap()
            .disposition,
        DecisionDisposition::Replayed
    );
    let records: i64 = sqlx::query_scalar("SELECT count(*) FROM learning_fold_declines")
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(records, 1);
    assert_eq!(f.drive_run_until(first, &["succeeded"]).await, "succeeded");

    let quiet = f.admit_pass(f.owner, unit.id, "decline-quiet").await;
    assert_eq!(f.drive_run_until(quiet, &["succeeded"]).await, "succeeded");
    assert_eq!(
        f.step_output(quiet, "gather").await.unwrap()["state"],
        "empty"
    );

    let (_, source) = f.create_source_run(unit.id, desk, "decline-source").await;
    f.insert_signal(
        unit.id,
        desk,
        source,
        None,
        None,
        "A new issue to consider.",
        AccessLevel::PUBLIC,
        "pending",
        None,
    )
    .await;
    let later = f.admit_pass(f.owner, unit.id, "decline-reproposal").await;
    assert_eq!(
        f.drive_run_until(later, &["waiting", "failed", "succeeded"])
            .await,
        "succeeded"
    );
    let applied = f.step_output(later, "apply_auto").await.unwrap();
    assert_eq!(
        applied["refused_folds"][0]["code"],
        "learning.fold_declined"
    );
    assert!(applied["needs_review_folds"].as_array().unwrap().is_empty());
    let current: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM learnings WHERE company_id = $1 AND department_id = $2 AND state = 'active'",
    ).bind(f.company.as_uuid()).bind(unit.id.as_uuid()).fetch_all(f.pool()).await.unwrap();
    assert_eq!(
        current.into_iter().collect::<BTreeSet<_>>(),
        ids.into_iter().collect()
    );
    assert_eq!(llm.finish().await.unwrap(), 2);
}

#[tokio::test]
async fn learning_e2e_lowered_reviewed_edit_keeps_access_scoped_provenance_after_retention() {
    use crate::entities::learning::LearningSourceView;

    let f = Box::pin(FoldFixture::new()).await;
    let unit = f.create_dept("Provenance", "provenance", None).await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let (reader, principal) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .add_member(f.owner, f.company.as_uuid(), unit.id, principal)
        .await
        .unwrap();
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            unit.id,
            DepartmentRoleAssignment {
                principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let desk = f.pass_desk(unit.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(unit.id).await;
    let (_, run) = f
        .create_source_run(unit.id, desk, "provenance-source")
        .await;
    let signal = f
        .insert_signal(
            unit.id,
            desk,
            run,
            None,
            None,
            "A restricted correction",
            AccessLevel::L6,
            "pending",
            None,
        )
        .await;
    let original = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: unit.id,
                },
                kind: LearningKind::Rule,
                text: "Check the invoice field.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let edit = json!({
        "op": "edit", "scope": {"kind": "department", "department_id": unit.id},
        "kind": "rule", "target": original.id, "text": "Verify the invoice identifier.",
        "sources": [signal], "rationale": "Clarify the field to check.", "level": 6,
    });
    let llm = scripted(analyst, vec![analyst_turn(json!([edit]), json!([]))]).await;
    let mut approved = kept(edit);
    approved["level"] = json!(0);
    let pass = reviewed_pass(&f, unit.id, "provenance-pass", vec![approved], vec![]).await;
    assert_eq!(llm.finish().await.unwrap(), 1);
    let retired_source = chrono::Utc::now() - chrono::Duration::days(100);

    for retained in [true, false] {
        if !retained {
            sqlx::query("UPDATE learning_signals SET handled_at = $2 WHERE id = $1")
                .bind(signal)
                .bind(retired_source)
                .execute(f.pool())
                .await
                .unwrap();
            assert_eq!(f.persistence.sweep_learning_signals(100).await.unwrap(), 1);
            retire_managed_pass(&f, pass).await;
        }
        let owner = f
            .learning
            .department_overview(f.owner, f.company, unit.id)
            .await
            .unwrap();
        let row = owner
            .active
            .iter()
            .find(|row| row.replaces_id == Some(original.id))
            .unwrap();
        assert_eq!(row.text.as_deref(), Some("Verify the invoice identifier."));
        assert!(
            matches!(row.sources.as_slice(), [LearningSourceView::Visible { signal_id, access_level: AccessLevel::L6, .. }] if *signal_id == signal)
        );
        let low = f
            .learning
            .department_overview(reader, f.company, unit.id)
            .await
            .unwrap();
        let row = low
            .active
            .iter()
            .find(|row| row.replaces_id == Some(original.id))
            .unwrap();
        assert!(matches!(
            row.sources.as_slice(),
            [LearningSourceView::Restricted]
        ));
        assert!(
            !serde_json::to_string(row)
                .unwrap()
                .contains(&signal.to_string())
        );
    }
}

#[tokio::test]
async fn learning_e2e_public_fold_skips_quiet_analysis_when_other_input_is_restricted() {
    let f = Box::pin(FoldFixture::new()).await;
    let unit = f.create_dept("Public folds", "public-folds", None).await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let public = f.create_desk(unit.id, "Public fold desk", true).await;
    let private = f.create_desk(unit.id, "Restricted context", false).await;
    for index in 0..15 {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk { channel_id: public },
                    kind: LearningKind::Rule,
                    text: format!("Verify request field {index}."),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    f.learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Desk {
                    channel_id: private,
                },
                kind: LearningKind::Rule,
                text: "Check the restricted case notes.".into(),
                label: None,
                access_level: AccessLevel::L6,
            },
        )
        .await
        .unwrap();
    let (_, analyst) = f.pass_binding_and_analyst(unit.id).await;
    let llm = scripted(analyst, vec![]).await;
    let pass = f.admit_pass(f.owner, unit.id, "quiet-public-fold").await;
    assert_eq!(
        f.drive_run_until(pass, &["succeeded", "failed"]).await,
        "succeeded"
    );
    let gather = f.step_output(pass, "gather").await.unwrap();
    assert_eq!(gather["state"], "empty");
    let cap = gather["caps"]["desks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["channel_id"] == json!(public))
        .unwrap();
    assert_eq!(cap["used"], 15);
    assert_eq!(cap["fold_due"], false);
    assert_eq!(llm.finish().await.unwrap(), 0);
}

#[tokio::test]
async fn learning_e2e_gather_retries_if_workflow_metadata_changes_while_waiting_for_company() {
    use crate::application::workflow::learning_steps::{LearningStepError, WorkflowLearningSteps};

    let f = Box::pin(FoldFixture::new()).await;
    let unit = f
        .create_dept("Gather metadata", "gather-metadata", None)
        .await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(unit.id).await;
    let (workflow, source) = f.create_source_run(unit.id, desk, "metadata-source").await;
    let signal = f
        .insert_signal(
            unit.id,
            desk,
            source,
            Some(workflow),
            Some("step1"),
            "A step-level correction.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let pass = f.admit_pass(f.owner, unit.id, "metadata-pass").await;
    let claim = f.first_claim(pass).await;

    let mut writer = f.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(f.company.as_uuid())
        .execute(&mut *writer)
        .await
        .unwrap();
    let writer_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *writer)
        .await
        .unwrap();
    let concurrent = {
        let persistence = f.persistence.clone();
        let claim = claim.clone();
        tokio::spawn(async move { persistence.gather(&claim).await })
    };
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let at_fence: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity AS activity
                  WHERE activity.datname = current_database() AND $1 = ANY(pg_blocking_pids(activity.pid)))",
            ).bind(writer_pid).fetch_one(f.pool()).await.unwrap();
            if at_fence {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.expect("gather should wait for the company after reading the sources");
    sqlx::query(
        "UPDATE workflow_definitions SET revision = revision + 1 WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(workflow.as_uuid())
    .execute(&mut *writer)
    .await
    .unwrap();
    writer.commit().await.unwrap();

    assert!(matches!(
        concurrent.await.unwrap(),
        Err(LearningStepError::MetadataChanged)
    ));
    let state: String = sqlx::query_scalar("SELECT state FROM learning_signals WHERE id = $1")
        .bind(signal)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(
        state, "pending",
        "the stale attempt must roll back its claim"
    );
    let retry = f.persistence.gather(&claim).await.unwrap();
    assert_eq!(retry["signals"][0]["id"], json!(signal));
    assert_eq!(retry["steps"][0]["step_key"], "step1");
    assert_eq!(f.persistence.gather(&claim).await.unwrap(), retry);
    f.persistence
        .release_io(claim.fence, lease(), LeaseReleaseCause::LocalInterruption)
        .await
        .unwrap();
}

#[tokio::test]
async fn learning_e2e_saturated_unowned_layer_does_not_schedule_a_quiet_fold() {
    let f = Box::pin(FoldFixture::new()).await;
    let unit = f
        .create_dept("Saturated desk", "saturated-desk", None)
        .await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(unit.id).await;
    for index in 0..15 {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk { channel_id: desk },
                    kind: LearningKind::Rule,
                    text: format!("Check service field {index}."),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    for index in 0..crate::entities::skill::MAX_LAYER_SKILLS_PER_TARGET {
        let (skill, _) = f
            .create_skill(
                f.root,
                &format!("root-skill-{index}"),
                "Check customer context.",
            )
            .await;
        f.skills
            .attach_layer_skill(
                f.owner,
                f.company.as_uuid(),
                LayerSkillTarget::Desk { channel_id: desk },
                skill,
            )
            .await
            .unwrap();
    }
    let (_, analyst) = f.pass_binding_and_analyst(unit.id).await;
    let llm = scripted(analyst, vec![]).await;
    let pass = f.admit_pass(f.owner, unit.id, "saturated-quiet").await;
    assert_eq!(
        f.drive_run_until(pass, &["succeeded", "failed"]).await,
        "succeeded"
    );
    assert_eq!(
        f.step_output(pass, "gather").await.unwrap()["state"],
        "empty"
    );
    assert_eq!(llm.finish().await.unwrap(), 0);
}

#[tokio::test]
async fn learning_e2e_many_steps_preserve_signal_ids_and_step_caps_within_gather_contract() {
    use crate::application::workflow::learning_steps::WorkflowLearningSteps;

    let f = Box::pin(FoldFixture::new()).await;
    let unit = f.create_dept("Many steps", "many-steps", None).await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(unit.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(unit.id).await;
    let overflow = limits::MAX_GATHER_STEPS + 4;
    let step_key = |index| format!("step_{index:03}");
    let mut steps = serde_json::Map::new();
    for index in 0..overflow {
        let next = if index + 1 == overflow {
            "$end".into()
        } else {
            step_key(index + 1)
        };
        steps.insert(step_key(index), classify("learning-analyst", &next));
    }
    let mut document = workflow(&step_key(0), Value::Object(steps));
    document["output_schema"] = json!({"type": "string"});
    document["limits"]["max_steps"] = json!(overflow);
    let (workflow, _, _) = f
        .publish_and_bind(f.owner, unit.id, desk, document, f.owner)
        .await;
    for index in 0..overflow {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: workflow,
                        step_key: step_key(index),
                    },
                    kind: LearningKind::Rule,
                    text: format!("Check model input {index}."),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }

    let (_, source) = f.create_source_run(unit.id, desk, "many-step-signal").await;
    let signal = f
        .insert_signal(
            unit.id,
            desk,
            source,
            None,
            None,
            "A long failure excerpt.",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    sqlx::query(
        "UPDATE learning_signals SET kind = 'run_failure', reason = NULL, text = $2 WHERE id = $1",
    )
    .bind(signal)
    .bind("é\u{0001}\"".repeat(900))
    .execute(f.pool())
    .await
    .unwrap();
    let llm = scripted(
        analyst,
        vec![LlmTurn::text(
            json!({
                "choice": "nothing_to_change",
                "data": {"changes": [], "folds": [], "handled": [], "notes": []},
            })
            .to_string(),
        )],
    )
    .await;

    let pass = f.admit_pass(f.owner, unit.id, "many-step-pass").await;
    let claim = f.first_claim(pass).await;
    let gather = f.persistence.gather(&claim).await.unwrap();
    let steps = gather["steps"].as_array().unwrap();
    let caps = gather["caps"]["steps"].as_array().unwrap();
    assert_eq!(steps.len(), limits::MAX_GATHER_STEPS);
    assert_eq!(caps.len(), steps.len());
    assert!(
        steps
            .iter()
            .zip(caps)
            .all(|(step, cap)| step["step_key"] == cap["step_key"]
                && step["workflow_id"] == cap["workflow_id"])
    );
    assert_eq!(
        gather["omitted_scopes"],
        overflow - limits::MAX_GATHER_STEPS
    );
    assert_eq!(gather["signals"][0]["id"], json!(signal));
    assert_eq!(gather["clipped_signal_fields"], 1);
    assert!(
        gather["signals"][0]["text"].as_str().unwrap().len()
            <= limits::MAX_GATHER_SIGNAL_TEXT_BYTES
    );
    f.persistence
        .release_io(claim.fence, lease(), LeaseReleaseCause::LocalInterruption)
        .await
        .unwrap();
    assert_eq!(
        f.drive_run_until(pass, &["succeeded", "failed"]).await,
        "succeeded"
    );
    assert_eq!(llm.finish().await.unwrap(), 1);
}

#[tokio::test]
async fn learning_e2e_partial_fold_approval_declines_only_the_unkept_scope_until_it_changes() {
    let f = Box::pin(FoldFixture::new()).await;
    let unit = f.create_dept("Partial fold", "partial-fold", None).await;
    f.set_dept_mode(f.owner, unit.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(unit.id).await;
    let (_, analyst) = f.pass_binding_and_analyst(unit.id).await;
    let department_scope = LearningScope::Department {
        department_id: unit.id,
    };
    let desk_scope = LearningScope::Desk { channel_id: desk };
    let mut ids = Vec::new();
    for (scope, count) in [(department_scope, 9), (desk_scope.clone(), 15)] {
        let mut first = None;
        for index in 0..count {
            let rule = f
                .learning
                .add_manual(
                    f.owner,
                    f.company,
                    AddLearning {
                        scope: scope.clone(),
                        kind: LearningKind::Rule,
                        text: format!("Check return field {index}."),
                        label: None,
                        access_level: AccessLevel::PUBLIC,
                    },
                )
                .await
                .unwrap();
            first.get_or_insert(rule.id);
        }
        ids.push(first.unwrap());
    }
    let fold = |scope: Value, id: LearningId, slug: &str| {
        json!({
            "scope": scope,
            "target": {"kind": "new", "slug": slug, "name": "Return checks", "description": "Review return fields."},
            "instructions": "Check the first return field.",
            "absorbs": [id],
            "rationale": "Document the return checks in one place.",
        })
    };
    let keep = fold(
        json!({"kind": "department", "department_id": unit.id}),
        ids[0],
        "department-returns",
    );
    let skip = fold(
        json!({"kind": "desk", "channel_id": desk}),
        ids[1],
        "desk-returns",
    );
    let llm = scripted(
        analyst,
        vec![
            analyst_turn(json!([]), json!([keep, skip])),
            LlmTurn::text(
                json!({
                    "choice": "nothing_to_change",
                    "data": {"changes": [], "folds": [], "handled": [], "notes": []},
                })
                .to_string(),
            ),
        ],
    )
    .await;
    let mut kept = kept(keep);
    kept["instructions"] = json!("Verify the first return field on every return.");
    let mut skipped = skip;
    skipped["keep"] = json!(false);
    reviewed_pass(&f, unit.id, "partial-fold", vec![], vec![kept, skipped]).await;

    let scopes: Vec<Value> = sqlx::query_scalar("SELECT scope FROM learning_fold_declines")
        .fetch_all(f.pool())
        .await
        .unwrap();
    assert_eq!(scopes, vec![json!({"kind": "desk", "channel_id": desk})]);
    let quiet = f.admit_pass(f.owner, unit.id, "partial-quiet").await;
    assert_eq!(
        f.drive_run_until(quiet, &["succeeded", "failed"]).await,
        "succeeded"
    );
    assert_eq!(
        f.step_output(quiet, "gather").await.unwrap()["state"],
        "empty"
    );

    f.learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: desk_scope,
                kind: LearningKind::Rule,
                text: "Check the return reason.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let changed = f.admit_pass(f.owner, unit.id, "partial-changed-set").await;
    assert_eq!(
        f.drive_run_until(changed, &["succeeded", "failed"]).await,
        "succeeded"
    );
    assert_eq!(
        f.step_output(changed, "gather").await.unwrap()["state"],
        "ready"
    );
    assert_eq!(llm.finish().await.unwrap(), 2);
}
