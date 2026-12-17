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
use uuid::Uuid;

use super::learning_fold_tests::FoldFixture;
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
            decisions::*,
            lease::{LeasePolicy, LeaseReleaseCause, WorkflowLeases},
            lifecycle::{
                BindingTarget, ConfigureBinding, DefinitionTarget, DraftContent, PracticeMove,
                PublishDraft, SaveDraft, SetBindingActivity,
            },
        },
    },
    domain::{
        entities::{
            access_level::AccessLevel,
            agent_capability::{AgentBuiltinTool, AgentId, AgentToolBinding},
            department::DepartmentRole,
            learning::{LearningKind, LearningMode, LearningScope},
            skill::LayerSkillTarget,
        },
        workflow::{DraftRevision, RunId, VersionId, WorkflowBindingId},
    },
    services::test_support::{
        LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, ScriptedLlm, register_scripted_agent_base_url,
        scripted_llm,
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
    let scope = AgentPublicationScope {
        company: f.company,
        actor: f.actor(f.owner),
        agent: AgentId::new(agent.id),
    };
    let preview = AgentPublications::preview_agent(&f.persistence, scope)
        .await
        .unwrap();
    AgentPublications::publish_agent(
        &f.persistence,
        PublishAgent {
            scope,
            expected_draft_revision: preview.draft_revision,
            expected_active_revision: preview.active_revision,
            key: AgentPublicationKey::parse(format!("e2e:{}", agent.id)).unwrap(),
        },
    )
    .await
    .unwrap();
    (agent.id, slug.into())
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

    let llm = scripted(analyst, vec![LlmTurn::text("\"Refund approved.\"")]).await;
    let first = f
        .admit_binding(f.owner, binding, desk, json!({}), "j1-first")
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
    let (signal, author, external): (Uuid, Value, bool) = sqlx::query_as(
        "SELECT id, author, external FROM learning_signals WHERE company_id = $1 AND kind = 'suggestion'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(author["actor_type"], "agent");
    assert!(!external);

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
    reviewed_pass(&f, dept.id, "j4-pass", vec![kept(proposed)], vec![]).await;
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
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Returns", "returns", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.create_desk(dept.id, "Returns Desk", false).await;
    let (_, analyst) = f.pass_binding_and_analyst(dept.id).await;
    let key = f.agent_key(analyst).await;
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
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        rules.push((learning.id.as_uuid(), text));
    }
    let absorbed: Vec<Uuid> = rules.iter().take(3).map(|(id, _)| *id).collect();
    let instructions = "Returns checklist: check items 0, 1 and 2 before accepting a return.";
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
    reviewed_pass(&f, dept.id, "j7-pass", vec![], vec![approved]).await;
    assert_eq!(
        llm.finish().await.unwrap(),
        1,
        "a fold-due desk is analysed with no signals"
    );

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
    let folded: Vec<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT retired_reason, folded_into FROM learnings WHERE company_id = $1 AND id = ANY($2)",
    )
    .bind(f.company.as_uuid())
    .bind(&absorbed)
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(folded, vec![("folded".to_owned(), Some(revision)); 3]);
    let _ = skill;

    let source = workflow(
        "draft",
        json!({"draft": agent_run(&key, "Can I return this?", "finish"), "finish": finish()}),
    );
    let (_, _, binding) = f
        .publish_and_bind(f.owner, dept.id, desk, source, f.owner)
        .await;
    let mut llm = scripted(analyst, vec![LlmTurn::text("\"Yes.\"")]).await;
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
    assert_eq!(rows.len(), near_cap - 3 + 1, "{rows:?}");
}

/// 8. Restoring a skill: the next run uses the restored text, while a run that froze its
/// preparation before the restore keeps the text it had when it resumes.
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
