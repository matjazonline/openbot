//! Phase `p02` (`plan/.archive/feedback-learning/02-capturing-feedback.md`) database-backed tests:
//! decision feedback & teach marks, validation refusals, off/room/deskless exclusion,
//! shared outsider predicate & displayed access level, 500-signal pending cap + dropped
//! counter + 90-day retention & `retire_tree`, `propose_learning` lifecycle + mid-run flips +
//! checkpoint replay, root vs child run failures + `final_error -> $end` + level-gated tool
//! errors, competing settlement vs cancellation, and Decision page teach fieldset.
use super::channel_call_support::*;
use super::workflow_tool_support::kind;
use super::*;
use crate::adapters::persistence::workflow::tests::{
    admission_tests::decision_tests::DecisionFixture,
    http_tests::{approval_tests, support::Entrance},
};
use crate::{
    adapters::http::pages::{
        DecisionFormInputs, DecisionInputs, department_learning_section, workflow_decision_page,
        workflow_decision_section,
    },
    application::{
        learning::{LearningUseCases, SetDepartmentMode, SetDeskMode, limits},
        workflow::{
            CancelCommand, CancelResult, IdempotencyKey,
            actions::ModelToolCallId,
            activation::{ActivationRequest, WorkflowJobId},
            agent::{AgentPreparation, AgentToolDispatch, AgentToolObservation, PreparedTool},
            decisions::*,
            learning_tools::{
                DESCRIPTION as PROPOSE_LEARNING_DESCRIPTION, LEARNING_NOT_ENABLED,
                LEARNING_QUEUE_FULL, LEARNING_SUGGESTION_LIMIT, ProposeLearningDispatch,
                ProposeLearningToolCall,
            },
            lease::{LeaseReleaseCause, WorkflowFailure, WorkflowHandlerOutcome, WorkflowLeases},
            storage::{RetentionRoot, WorkflowStorageMaintenance},
        },
    },
    domain::{
        entities::{
            agent_capability::AgentBuiltinTool, department::DepartmentId, learning::LearningMode,
        },
        workflow::{FailureClass, FailureCode, RetrySafety, RunId, StepFailure},
    },
    services::test_support::{LlmTurn, register_scripted_agent_base_url, scripted_llm},
};
use serde_json::{Value, json};
use tokio::sync::Barrier;

#[allow(dead_code)]
#[derive(sqlx::FromRow, Debug)]
struct SignalRow {
    id: Uuid,
    department_id: Uuid,
    channel_id: Uuid,
    run_id: Uuid,
    workflow_id: Option<Uuid>,
    step_key: Option<String>,
    kind: String,
    decision_id: Option<Uuid>,
    text: String,
    reason: Option<String>,
    scope_hint: Option<String>,
    expected_label: Option<String>,
    author: Value,
    external: bool,
    content_exact: bool,
    access_level: i16,
    state: String,
    pass_run_id: Option<Uuid>,
}

async fn signals_for_company(pool: &sqlx::PgPool, company: CompanyId) -> Vec<SignalRow> {
    sqlx::query_as(
        "SELECT id, department_id, channel_id, run_id, workflow_id, step_key, kind, decision_id, \
                text, reason, scope_hint, expected_label, author, external, content_exact, \
                access_level::smallint AS access_level, state, pass_run_id \
           FROM learning_signals \
          WHERE company_id = $1 \
          ORDER BY created_at, id",
    )
    .bind(company.as_uuid())
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn attach_run_to_desk(pool: &sqlx::PgPool, company: CompanyId, run: RunId, desk: Uuid) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET channel_id = $3 WHERE company_id = $1 AND id = $2")
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .bind(desk)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn seed_default_model_connection(pool: &sqlx::PgPool, company: CompanyId) {
    sqlx::query(
        "INSERT INTO company_model_connections \
             (company_id, unit_id, provider, api_key, models, default_for_unit) \
         SELECT $1, id, 'openai', 'sk-test-learning', ARRAY['gpt-4o-mini'], true \
           FROM departments \
          WHERE company_id = $1 AND is_root \
            AND NOT EXISTS ( \
                SELECT 1 FROM company_model_connections \
                 WHERE company_id = $1 AND default_for_unit \
            )",
    )
    .bind(company.as_uuid())
    .execute(pool)
    .await
    .unwrap();
}

pub(super) async fn enable_desk_learning(
    p: &PostgresPersistence,
    company: CompanyId,
    owner: Uuid,
    desk: Uuid,
    mode: LearningMode,
) {
    seed_default_model_connection(p.pool(), company).await;
    let uc = LearningUseCases::new(Arc::new(p.clone()));
    let overview = uc.desk_overview(owner, company, desk).await.unwrap();
    uc.set_desk_mode(
        owner,
        company,
        desk,
        SetDeskMode {
            mode: Some(mode),
            expected_revision: overview.settings.revision,
            reason: "Enable learning for test".into(),
        },
    )
    .await
    .unwrap();
}

async fn root_department_id(pool: &sqlx::PgPool, company: CompanyId) -> DepartmentId {
    let id: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root")
            .bind(company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    DepartmentId::new(id)
}

async fn create_desk_in_root(
    p: &PostgresPersistence,
    company: CompanyId,
    name: &str,
    access_mode: &str,
) -> (Uuid, DepartmentId) {
    let dept = root_department_id(p.pool(), company).await;
    let desk = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO channels (id, company_id, name, access_mode, department_id, kind, enabled, created_by) \
         VALUES ($1, $2, $3, $4, $5, 'desk', true, \
                 '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(desk)
    .bind(company.as_uuid())
    .bind(name)
    .bind(access_mode)
    .bind(dept.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    rederive_desk(p, company, desk).await;
    (desk, dept)
}

/// Decision fixture whose workflow contains `ai.classify` (both schema shapes), `decision.agent`,
/// `agent.run`, and a non-model `data.map` step alongside `decision.human` at `start`, published
/// through `AgentPublicationDirectory` on a learning-enabled desk.
struct ModelDecisionFixture {
    setup: CallSetup,
    desk: Uuid,
    reviewer_user: Uuid,
    scope: ActivationRequest,
    notices: DecisionNotices,
}

impl ModelDecisionFixture {
    async fn new() -> Self {
        let setup = Box::pin(CallSetup::new()).await;
        let company = setup.company();
        let owner = setup.tool.fixture.target.actor.user_id();
        let reviewer_user = setup.tool.reviewer;
        let reviewer_principal = setup.tool.fixture.principal(reviewer_user).await;
        let (desk, _) = create_desk_in_root(setup.p(), company, "Support Desk", "members").await;
        enable_desk_learning(setup.p(), company, owner, desk, LearningMode::Review).await;

        let mut source: Value =
            serde_json::from_str(&registry::example("decision.human").unwrap().source).unwrap();
        source["steps"]["start"]["with"]["reviewers"] =
            json!({"literal": [{"kind": "principal", "id": reviewer_principal}]});
        source["steps"]["start"]["with"]["deadline"] =
            json!({"literal": (chrono::Utc::now() + chrono::Duration::minutes(20)).to_rfc3339()});
        source["steps"]["start"]["with"]["data_schema"] =
            json!({"literal": {"type": "string", "maxLength": 32}});
        source["steps"]["start"]["routes"]["choices"] =
            json!({"accept": "classify_flat", "revise": "classify_obj"});
        source["steps"]["classify_flat"] = json!({
            "type": "ai.classify",
            "with": {
                "agent": {"literal": "assistant"},
                "context": {"literal": {}},
                "output_schema": {"literal": {"type": "string", "enum": ["billing", "support"]}}
            },
            "routes": {"success": "decide_route"}
        });
        source["steps"]["classify_obj"] = json!({
            "type": "ai.classify",
            "with": {
                "agent": {"literal": "assistant"},
                "context": {"literal": {}},
                "output_schema": {"literal": {
                    "type": "object",
                    "properties": {"label": {"type": "string", "enum": ["urgent", "normal"]}},
                    "required": ["label"],
                    "additionalProperties": false
                }}
            },
            "routes": {"success": "decide_route"}
        });
        source["steps"]["decide_route"] = json!({
            "type": "decision.agent",
            "with": {
                "agent": {"literal": "assistant"},
                "context": {"literal": {}},
                "data_schema": {"literal": {"type": "string", "maxLength": 128}}
            },
            "routes": {"choices": {"approve": "agent_draft", "escalate": "finish"}}
        });
        source["steps"]["agent_draft"] = json!({
            "type": "agent.run",
            "with": {
                "agent": {"literal": "assistant"},
                "context": {"literal": {}},
                "output_schema": {"literal": {"type": "string"}}
            },
            "routes": {"success": "finish"}
        });
        source["steps"]["finish"] = json!({
            "type": "data.map",
            "with": {"value": {"literal": 1}, "output_schema": {"literal": {"type": "integer"}}},
            "routes": {"success": "$end"}
        });

        let version = super::workflow_tool_support::publish_parent_with(
            &setup.tool.fixture,
            "model-decision-v1",
            source.to_string(),
            step_builtins::StepBuiltinPublicationDirectory {
                persistence: setup.p().clone(),
            },
        )
        .await
        .unwrap();
        let binding = setup
            .responder_on(desk, version, setup.run_as, json!({}))
            .await;
        let target = BindingTarget {
            company,
            actor: setup.tool.fixture.target.actor,
            binding,
        };
        let scope = super::admitted_as(
            &setup.tool.fixture,
            target,
            RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            "model-decision-run",
        )
        .await;
        let notices = super::super::approval_test_support::notices(setup.p());
        Self {
            setup,
            desk,
            reviewer_user,
            scope,
            notices,
        }
    }

    fn persistence(&self) -> &PostgresPersistence {
        self.setup.p()
    }

    async fn park(&self) -> DecisionView {
        self.persistence()
            .park_decision(self.scope, &self.notices)
            .await
            .unwrap()
            .unwrap();
        let id: Uuid = sqlx::query_scalar(
            "SELECT id FROM workflow_decisions WHERE company_id = $1 AND execution_id = $2",
        )
        .bind(self.scope.company.as_uuid())
        .bind(self.scope.execution.as_uuid())
        .fetch_one(self.persistence().pool())
        .await
        .unwrap();
        self.persistence()
            .read_decision(
                self.scope.company,
                WorkflowActor::authenticated(self.reviewer_user).unwrap(),
                DecisionId(id),
            )
            .await
            .unwrap()
    }

    fn submit(&self, view: &DecisionView, key: &str) -> SubmitDecision {
        SubmitDecision {
            company: self.scope.company,
            actor: WorkflowActor::authenticated(self.reviewer_user).unwrap(),
            decision: view.decision,
            command_key: DecisionCommandKey::parse(key).unwrap(),
            expected_revision: view.revision,
            expected_artifact: view.artifact_digest.clone(),
            choice: "accept".into(),
            feedback: String::new(),
            data: json!("accepted"),
            teach: None,
        }
    }
}

/// AC1: decision feedback & teach mark captured on first application only, never on replay,
/// conflicting teach replay rejected, link code in `TeachMark.note` burned, and rejected
/// `action_approval` writes both decision signal and failure signal cleanly.
#[tokio::test]
async fn learning_capture_decision_feedback_teach_and_replay() {
    // 1a: feedback-only business decision + identical replay
    let f1 = Box::pin(ModelDecisionFixture::new()).await;
    let desk1 = f1.desk;
    let view1 = f1.park().await;
    let mut cmd1 = f1.submit(&view1, "fb-only");
    cmd1.feedback = "Always confirm the customer invoice number.".into();
    let res1 = f1
        .persistence()
        .submit_decision(cmd1.clone())
        .await
        .unwrap();
    assert_eq!(res1.disposition, DecisionDisposition::Applied);
    let replay1 = f1.persistence().submit_decision(cmd1).await.unwrap();
    assert_eq!(replay1.disposition, DecisionDisposition::Replayed);

    let sigs1 = signals_for_company(f1.persistence().pool(), f1.scope.company).await;
    assert_eq!(sigs1.len(), 1);
    assert_eq!(sigs1[0].kind, "decision_feedback");
    assert_eq!(sigs1[0].channel_id, desk1);
    assert_eq!(sigs1[0].decision_id, Some(view1.decision.0));
    assert_eq!(sigs1[0].scope_hint, None);
    assert_eq!(sigs1[0].text, "Always confirm the customer invoice number.");
    assert_eq!(sigs1[0].author["actor_type"], "user");
    assert!(!sigs1[0].external);

    // 1b: teach mark + identical replay + conflicting teach replay + link code burned
    let f2 = Box::pin(ModelDecisionFixture::new()).await;
    let view2 = f2.park().await;
    // Seed an open chat link challenge to verify `TeachMark.note` burns exposed codes.
    let link_code =
        crate::entities::transport::IdentityLinkCode::from_random(0x1234_5678_9abc_def0);
    let challenge_id = Uuid::new_v4();
    let mut tx = f2.persistence().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO chat_identity_link_challenges (id, company_id, principal_id, installation_id, code_digest, expires_at) \
         VALUES ($1, $2, $3, gen_random_uuid(), $4, clock_timestamp() + interval '1 hour')",
    )
    .bind(challenge_id)
    .bind(f2.scope.company.as_uuid())
    .bind(f2.setup.tool.fixture.principal(f2.reviewer_user).await)
    .bind(link_code.digest_hex())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut cmd2 = f2.submit(&view2, "teach-key");
    cmd2.feedback = "Wrong classification.".into();
    cmd2.teach = Some(TeachMark {
        scope: TeachScope::Step,
        step_key: Some("classify_flat".into()),
        expected_label: Some("billing".into()),
        note: format!(
            "Invoice questions belong to billing ({}).",
            link_code.as_str()
        ),
    });
    let res2 = f2
        .persistence()
        .submit_decision(cmd2.clone())
        .await
        .unwrap();
    assert_eq!(res2.disposition, DecisionDisposition::Applied);
    let replay2 = f2
        .persistence()
        .submit_decision(cmd2.clone())
        .await
        .unwrap();
    assert_eq!(replay2.disposition, DecisionDisposition::Replayed);

    // Same command_key with changed TeachMark conflicts.
    let mut changed = cmd2;
    changed.teach.as_mut().unwrap().expected_label = Some("support".into());
    assert!(matches!(
        f2.persistence().submit_decision(changed).await,
        Err(AppError::Conflict(_))
    ));

    let sigs2 = signals_for_company(f2.persistence().pool(), f2.scope.company).await;
    assert_eq!(sigs2.len(), 1);
    assert_eq!(sigs2[0].kind, "teach");
    assert_eq!(sigs2[0].scope_hint.as_deref(), Some("step"));
    assert_eq!(sigs2[0].step_key.as_deref(), Some("classify_flat"));
    assert_eq!(sigs2[0].expected_label.as_deref(), Some("billing"));
    assert!(sigs2[0].workflow_id.is_some());
    assert!(
        sigs2[0]
            .text
            .contains("Invoice questions belong to billing")
    );
    assert!(sigs2[0].text.contains("Wrong classification."));

    let challenge_state: String = sqlx::query_scalar(
        "SELECT state FROM chat_identity_link_challenges WHERE company_id = $1 AND id = $2",
    )
    .bind(f2.scope.company.as_uuid())
    .bind(challenge_id)
    .fetch_one(f2.persistence().pool())
    .await
    .unwrap();
    assert_eq!(
        challenge_state, "burned",
        "exposed link code in TeachMark.note must be burned"
    );

    // 1c: rejected action_approval with feedback writes both decision_feedback and run_failure
    let setup = Box::pin(approval_tests::protected(
        "http://127.0.0.1:1",
        Entrance::Tool,
    ))
    .await;
    let company = setup.claim.fence.scope.company;
    let owner = setup.fixture.target.actor.user_id();
    let (desk3, _) =
        create_desk_in_root(&setup.fixture.persistence, company, "Ops", "members").await;
    attach_run_to_desk(
        setup.fixture.persistence.pool(),
        company,
        setup.claim.fence.scope.run,
        desk3,
    )
    .await;
    enable_desk_learning(
        &setup.fixture.persistence,
        company,
        owner,
        desk3,
        LearningMode::Review,
    )
    .await;
    let approval_view =
        approval_tests::continuation_tests::call_park(&setup, &setup.claim, 0).await;
    let mut reject = approval_tests::submission(&setup, &approval_view, "reject");
    reject.feedback = "Do not call unapproved billing endpoints.".into();
    let rejected = setup
        .fixture
        .persistence
        .submit_decision(reject)
        .await
        .unwrap();
    assert_eq!(rejected.disposition, DecisionDisposition::Applied);

    let sigs3 = signals_for_company(setup.fixture.persistence.pool(), company).await;
    assert!(
        sigs3
            .iter()
            .any(|s| s.kind == "decision_feedback"
                && s.decision_id == Some(approval_view.decision.0)),
        "expected decision_feedback signal for rejected action approval: {sigs3:?}"
    );
    assert!(
        sigs3
            .iter()
            .any(|s| s.kind == "run_failure" && s.decision_id.is_none()),
        "expected separate run_failure signal alongside rejected action approval: {sigs3:?}"
    );
}

/// AC2: invalid `TeachMark` step/label/shape is refused with `BadRequest`, decision stays open,
/// 0 signals written; valid labels on both `ai.classify` shapes and `decision.agent` succeed.
#[tokio::test]
async fn learning_capture_teach_validation_refusals() {
    let f = Box::pin(ModelDecisionFixture::new()).await;
    let view = f.park().await;
    let opts = view
        .teach_options
        .as_ref()
        .expect("teach_options populated on learning-on desk");
    assert_eq!(opts.model_steps.len(), 4);

    let bad_marks = [
        // Nonexistent step
        TeachMark {
            scope: TeachScope::Step,
            step_key: Some("does_not_exist".into()),
            expected_label: None,
            note: "Bad step".into(),
        },
        // Non-model step (`finish` is data.map)
        TeachMark {
            scope: TeachScope::Step,
            step_key: Some("finish".into()),
            expected_label: None,
            note: "Non-model step".into(),
        },
        // expected_label on agent.run (which has no finite labels)
        TeachMark {
            scope: TeachScope::Step,
            step_key: Some("agent_draft".into()),
            expected_label: Some("billing".into()),
            note: "Agent step has no finite labels".into(),
        },
        // Undeclared label on flat ai.classify
        TeachMark {
            scope: TeachScope::Step,
            step_key: Some("classify_flat".into()),
            expected_label: Some("sales".into()),
            note: "Wrong label".into(),
        },
        // Undeclared label on object ai.classify (`properties.label.enum`)
        TeachMark {
            scope: TeachScope::Step,
            step_key: Some("classify_obj".into()),
            expected_label: Some("low".into()),
            note: "Wrong label".into(),
        },
        // Undeclared label on decision.agent (`Routes::Choices`)
        TeachMark {
            scope: TeachScope::Step,
            step_key: Some("decide_route".into()),
            expected_label: Some("reject".into()),
            note: "Wrong choice".into(),
        },
        // step_key on desk scope
        TeachMark {
            scope: TeachScope::Desk,
            step_key: Some("classify_flat".into()),
            expected_label: None,
            note: "Scope mismatch".into(),
        },
        // Empty note + empty feedback + no expected_label
        TeachMark {
            scope: TeachScope::Desk,
            step_key: None,
            expected_label: None,
            note: "   ".into(),
        },
    ];
    for (idx, mark) in bad_marks.into_iter().enumerate() {
        let mut cmd = f.submit(&view, &format!("bad-{idx}"));
        cmd.teach = Some(mark);
        let err = f.persistence().submit_decision(cmd).await.unwrap_err();
        assert!(
            matches!(err, AppError::BadRequest(_)),
            "case {idx} expected BadRequest, got {err:?}"
        );
    }
    assert!(
        signals_for_company(f.persistence().pool(), f.scope.company)
            .await
            .is_empty(),
        "no signals written after refusals"
    );

    // Valid object-shape ai.classify expected_label succeeds!
    let mut good_obj = f.submit(&view, "good-obj");
    good_obj.teach = Some(TeachMark {
        scope: TeachScope::Step,
        step_key: Some("classify_obj".into()),
        expected_label: Some("urgent".into()),
        note: String::new(),
    });
    assert_eq!(
        f.persistence()
            .submit_decision(good_obj)
            .await
            .unwrap()
            .disposition,
        DecisionDisposition::Applied
    );
    let sigs = signals_for_company(f.persistence().pool(), f.scope.company).await;
    assert_eq!(sigs.len(), 1);
    assert_eq!(sigs[0].expected_label.as_deref(), Some("urgent"));
    assert_eq!(sigs[0].text, "Corrected label: urgent");

    // Valid decision.agent expected_label succeeds!
    let f_decide = Box::pin(ModelDecisionFixture::new()).await;
    let view_d = f_decide.park().await;
    let mut good_decide = f_decide.submit(&view_d, "good-decide");
    good_decide.teach = Some(TeachMark {
        scope: TeachScope::Step,
        step_key: Some("decide_route".into()),
        expected_label: Some("escalate".into()),
        note: "Escalate VIP accounts.".into(),
    });
    assert_eq!(
        f_decide
            .persistence()
            .submit_decision(good_decide)
            .await
            .unwrap()
            .disposition,
        DecisionDisposition::Applied
    );
    let sigs_d = signals_for_company(f_decide.persistence().pool(), f_decide.scope.company).await;
    assert_eq!(sigs_d.len(), 1);
    assert_eq!(sigs_d[0].step_key.as_deref(), Some("decide_route"));
    assert_eq!(sigs_d[0].expected_label.as_deref(), Some("escalate"));
}

/// AC3: mode `off`, room, and deskless runs write 0 signals across decisions and run failures.
#[tokio::test]
async fn learning_capture_off_room_and_deskless_write_none() {
    // 1. Deskless manual run
    let f_deskless = Box::pin(DecisionFixture::new(1, None)).await;
    let v_deskless = f_deskless.park().await;
    assert!(v_deskless.teach_options.is_none());
    let mut cmd = f_deskless.submit(&v_deskless, 0, "deskless");
    cmd.feedback = "Should not capture on deskless run.".into();
    f_deskless.persistence().submit_decision(cmd).await.unwrap();
    assert!(
        signals_for_company(f_deskless.persistence().pool(), f_deskless.scope.company)
            .await
            .is_empty()
    );

    // 2. Desk with mode `off`
    let f_off = Box::pin(DecisionFixture::new(1, None)).await;
    let (desk_off, _) = create_desk_in_root(
        f_off.persistence(),
        f_off.scope.company,
        "Off Desk",
        "members",
    )
    .await;
    attach_run_to_desk(
        f_off.persistence().pool(),
        f_off.scope.company,
        f_off.scope.run,
        desk_off,
    )
    .await;
    let v_off = f_off.park().await;
    assert!(v_off.teach_options.is_none());
    let mut cmd = f_off.submit(&v_off, 0, "desk-off");
    cmd.feedback = "Should not capture when mode is off.".into();
    f_off.persistence().submit_decision(cmd).await.unwrap();
    assert!(
        signals_for_company(f_off.persistence().pool(), f_off.scope.company)
            .await
            .is_empty()
    );

    // 3. Room channel
    let f_room = Box::pin(DecisionFixture::new(1, None)).await;
    let dept = root_department_id(f_room.persistence().pool(), f_room.scope.company).await;
    let room = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO channels (id, company_id, name, access_mode, add_3rd_party, department_id, kind, enabled, created_by) \
         VALUES ($1, $2, 'Team Room', 'members', false, $3, 'room', true, \
                 '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(room)
    .bind(f_room.scope.company.as_uuid())
    .bind(dept.as_uuid())
    .execute(f_room.persistence().pool())
    .await
    .unwrap();
    // Even if department learning mode is `review`, rooms stay `off`.
    // Seed a default model connection + a desk on root so department learning can be enabled.
    seed_default_model_connection(f_room.persistence().pool(), f_room.scope.company).await;
    let _ = create_desk_in_root(
        f_room.persistence(),
        f_room.scope.company,
        "Root Host Desk",
        "members",
    )
    .await;
    let uc = LearningUseCases::new(Arc::new(f_room.persistence().clone()));
    uc.set_department_mode(
        f_room.owner_id(),
        f_room.scope.company,
        dept,
        SetDepartmentMode {
            mode: LearningMode::Review,
            expected_revision: 0,
            reason: "Enable department learning".into(),
        },
    )
    .await
    .unwrap();
    // Room channel: inserting into `room_members` auto-creates the roster grants so `park()` succeeds.
    sqlx::query(
        "INSERT INTO room_members (company_id, channel_id, principal_id, member_kind, root_membership_id, created_by) \
         SELECT $1, $2, $3, 'person', member.id, \
                '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}' \
           FROM department_members AS member \
           JOIN departments AS dept ON dept.company_id = member.company_id AND dept.id = member.department_id AND dept.is_root \
          WHERE member.company_id = $1 AND member.principal_id = $3",
    )
    .bind(f_room.scope.company.as_uuid())
    .bind(room)
    .bind(f_room.principals[0])
    .execute(f_room.persistence().pool())
    .await
    .unwrap();
    attach_run_to_desk(
        f_room.persistence().pool(),
        f_room.scope.company,
        f_room.scope.run,
        room,
    )
    .await;
    let v_room = f_room.park().await;
    assert!(v_room.teach_options.is_none());
    let mut cmd = f_room.submit(&v_room, 0, "room-run");
    cmd.feedback = "Should not capture on room.".into();
    f_room.persistence().submit_decision(cmd).await.unwrap();
    assert!(
        signals_for_company(f_room.persistence().pool(), f_room.scope.company)
            .await
            .is_empty()
    );
}

/// AC4 & AC5: shared outsider predicate (`public` desk => `external = true`, members desk with
/// internal thread => `external = false`, members desk with outside message => `external = true`),
/// and `access_level` = `max(run.content_level, max(visible history content_level))`.
#[tokio::test]
async fn learning_capture_outsider_predicate_and_access_level() {
    // 1. Public desk with internal run -> external = true, level = 5
    let f_pub = Box::pin(DecisionFixture::new(1, None)).await;
    let company = f_pub.scope.company;
    let (pub_desk, _) =
        create_desk_in_root(f_pub.persistence(), company, "Public Desk", "public").await;
    attach_run_to_desk(
        f_pub.persistence().pool(),
        company,
        f_pub.scope.run,
        pub_desk,
    )
    .await;
    enable_desk_learning(
        f_pub.persistence(),
        company,
        f_pub.owner_id(),
        pub_desk,
        LearningMode::Review,
    )
    .await;
    // Raise run content_level to 5 and ensure reviewer clearance is 6.
    sqlx::query(
        "UPDATE department_members SET access_level = 6 \
          WHERE company_id = $1 AND principal_id = $2",
    )
    .bind(company.as_uuid())
    .bind(f_pub.principals[0])
    .execute(f_pub.persistence().pool())
    .await
    .unwrap();
    let mut tx = f_pub.persistence().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET content_level = 5, content_exact = true WHERE company_id = $1 AND id = $2")
        .bind(company.as_uuid())
        .bind(f_pub.scope.run.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let v_pub = f_pub.park().await;
    let mut cmd = f_pub.submit(&v_pub, 0, "pub-l5");
    cmd.feedback = "Public desk feedback at level 5.".into();
    f_pub.persistence().submit_decision(cmd).await.unwrap();
    let sigs_pub = signals_for_company(f_pub.persistence().pool(), company).await;
    assert_eq!(sigs_pub.len(), 1);
    assert!(sigs_pub[0].external, "public desk must mark external=true");
    assert_eq!(sigs_pub[0].access_level, 5);
    assert!(sigs_pub[0].content_exact);

    // 2. Members-only desk with outside message in thread -> external = true
    let f_ext = Box::pin(DecisionFixture::new(1, None)).await;
    let company = f_ext.scope.company;
    let (mem_desk, _) =
        create_desk_in_root(f_ext.persistence(), company, "Members Desk", "members").await;
    enable_desk_learning(
        f_ext.persistence(),
        company,
        f_ext.owner_id(),
        mem_desk,
        LearningMode::Review,
    )
    .await;
    let thread_id = Uuid::new_v4();
    let msg_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads (id, company_id, channel_id, subject) VALUES ($1, $2, $3, 'Outside mail')",
    )
    .bind(thread_id)
    .bind(company.as_uuid())
    .bind(mem_desk)
    .execute(f_ext.persistence().pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages (id, company_id, author_principal_id, subject, clean_text_body, direction, role, correlation_id, content_hash, audience) \
         VALUES ($1, $2, $3, 'Hello', 'External customer question', 'inbound', 'human', gen_random_uuid(), decode(repeat('00', 32), 'hex'), 'external_conversation')",
    )
    .bind(msg_id)
    .bind(company.as_uuid())
    .bind(f_ext.principals[0])
    .execute(f_ext.persistence().pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) VALUES (gen_random_uuid(), $1, $2, $3, $4, 'conversation')",
    )
    .bind(company.as_uuid())
    .bind(mem_desk)
    .bind(thread_id)
    .bind(msg_id)
    .execute(f_ext.persistence().pool())
    .await
    .unwrap();
    let mut tx = f_ext.persistence().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_runs SET channel_id = $3, thread_id = $4, content_exact = false, knowledge_ceiling = 6 WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(f_ext.scope.run.as_uuid())
    .bind(mem_desk)
    .bind(thread_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let v_ext = f_ext.park().await;
    let mut cmd = f_ext.submit(&v_ext, 0, "ext-thread");
    cmd.feedback = "Members desk with outside mail.".into();
    f_ext.persistence().submit_decision(cmd).await.unwrap();
    let sigs_ext = signals_for_company(f_ext.persistence().pool(), company).await;
    assert_eq!(sigs_ext.len(), 1);
    assert!(
        sigs_ext[0].external,
        "members-only desk with outside mail in thread must mark external=true"
    );
    assert_eq!(sigs_ext[0].access_level, 6);
    assert!(!sigs_ext[0].content_exact);

    // 3. AC5: Decision on level-1 child run whose visible parent history run is level-5
    // (viewed by a level-6 reviewer) must record `access_level = 5`.
    let f_hist = Box::pin(DecisionFixture::new(1, None)).await;
    let c_h = f_hist.scope.company;
    let p_h = f_hist.persistence().pool();
    let (h_desk, _) = create_desk_in_root(f_hist.persistence(), c_h, "Hist Desk", "members").await;
    enable_desk_learning(
        f_hist.persistence(),
        c_h,
        f_hist.owner_id(),
        h_desk,
        LearningMode::Review,
    )
    .await;
    sqlx::query(
        "UPDATE department_members SET access_level = 6 \
          WHERE company_id = $1 AND principal_id = $2",
    )
    .bind(c_h.as_uuid())
    .bind(f_hist.principals[0])
    .execute(p_h)
    .await
    .unwrap();
    // Create a parent run on the same desk with an earlier decision at level 5.
    let parent_cmd = f_hist
        .admission
        .prepare(
            f_hist
                .admission
                .request("parent-l5", f_hist.admission.manual()),
        )
        .await;
    f_hist.persistence().admit(&parent_cmd).await.unwrap();
    let parent_job: Uuid =
        sqlx::query_scalar("SELECT id FROM background_tasks WHERE workflow_execution_id = $1")
            .bind(parent_cmd.first_execution_id().as_uuid())
            .fetch_one(p_h)
            .await
            .unwrap();
    let parent_scope = ActivationRequest {
        company: c_h,
        run: parent_cmd.proposed_run_id(),
        execution: parent_cmd.first_execution_id(),
        job: WorkflowJobId(parent_job),
    };
    attach_run_to_desk(p_h, c_h, parent_scope.run, h_desk).await;
    f_hist
        .persistence()
        .park_decision(parent_scope, &f_hist.notices)
        .await
        .unwrap()
        .unwrap();
    attach_run_to_desk(p_h, c_h, f_hist.scope.run, h_desk).await;
    let mut tx = p_h.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET content_level = 5, content_exact = true WHERE company_id = $1 AND id = $2")
        .bind(c_h.as_uuid())
        .bind(parent_scope.run.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO workflow_run_parents (company_id, child_run_id, parent_run_id, parent_execution_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(c_h.as_uuid())
    .bind(f_hist.scope.run.as_uuid())
    .bind(parent_scope.run.as_uuid())
    .bind(parent_scope.execution.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE workflow_runs SET content_level = 1, content_exact = true, parent_run_id = $3, parent_execution_id = $4 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(c_h.as_uuid())
    .bind(f_hist.scope.run.as_uuid())
    .bind(parent_scope.run.as_uuid())
    .bind(parent_scope.execution.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let v_hist = f_hist.park().await;
    let mut cmd_h = f_hist.submit(&v_hist, 0, "child-sees-parent-l5");
    cmd_h.feedback = "Informed by higher-level parent decision history.".into();
    f_hist.persistence().submit_decision(cmd_h).await.unwrap();
    let sigs_h = signals_for_company(p_h, c_h).await;
    assert_eq!(sigs_h.len(), 1);
    assert_eq!(
        sigs_h[0].access_level, 5,
        "signal access_level must inherit max visible history level (5)"
    );
}

/// AC6: 500 pending cap drops 501st and increments `departments.learning_cap_signals_dropped` (shown
/// on Learning page); 90-day retention sweeps only aged `handled`/`dropped`; `retire_tree` skips
/// pass runs with `claimed` signals and sets `pass_run_id = NULL` once `handled`; deleting source
/// run cascades its signals.
#[tokio::test]
async fn learning_capture_pending_cap_dropped_counter_and_retention() {
    let f = Box::pin(DecisionFixture::new(1, None)).await;
    let company = f.scope.company;
    let pool = f.persistence().pool();
    let (desk, dept) = create_desk_in_root(f.persistence(), company, "Cap Desk", "members").await;
    attach_run_to_desk(pool, company, f.scope.run, desk).await;
    enable_desk_learning(
        f.persistence(),
        company,
        f.owner_id(),
        desk,
        LearningMode::Review,
    )
    .await;

    // Seed 500 pending signals on this department.
    sqlx::query(
        "INSERT INTO learning_signals ( \
            company_id, id, department_id, channel_id, run_id, kind, text, reason, author, \
            external, access_level, state \
         ) \
         SELECT $1, gen_random_uuid(), $2, $3, $4, 'suggestion', \
                'Seed suggestion ' || g::text, 'Seed reason', \
                jsonb_build_object('actor_type', 'agent', 'actor_id', gen_random_uuid()::text, 'actor_name', 'bot'), \
                false, 0::smallint, 'pending' \
           FROM generate_series(1, $5) AS g",
    )
    .bind(company.as_uuid())
    .bind(dept.as_uuid())
    .bind(desk)
    .bind(f.scope.run.as_uuid())
    .bind(limits::MAX_PENDING_SIGNALS_PER_DEPARTMENT)
    .execute(pool)
    .await
    .unwrap();

    // 501st capture via real decision submission must be dropped without failing the decision.
    let view = f.park().await;
    let mut cmd = f.submit(&view, 0, "over-cap");
    cmd.feedback = "501st signal should be dropped at cap.".into();
    let res = f.persistence().submit_decision(cmd.clone()).await.unwrap();
    assert_eq!(res.disposition, DecisionDisposition::Applied);
    assert!(res.learning_feedback_dropped);
    let replay = f.persistence().submit_decision(cmd).await.unwrap();
    assert_eq!(replay.disposition, DecisionDisposition::Replayed);
    assert!(replay.learning_feedback_dropped);

    let pending_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learning_signals WHERE company_id = $1 AND state = 'pending'",
    )
    .bind(company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(pending_count, limits::MAX_PENDING_SIGNALS_PER_DEPARTMENT);

    let uc = LearningUseCases::new(Arc::new(f.persistence().clone()));
    let overview = uc
        .department_overview(f.owner_id(), company, dept)
        .await
        .unwrap();
    assert_eq!(overview.settings.cap_signals_dropped, 1);
    let html = department_learning_section(company.as_uuid(), dept, &overview, Default::default());
    assert!(
        html.contains(
            "Feedback dropped over time. Queue limits 1 · Review expired or cancelled twice 0."
        ),
        "Learning page must surface dropped-signal counter: {html}"
    );

    // Retention sweep: insert aged (>90d) handled & dropped, recent handled, and aged pending.
    let aged_handled = Uuid::new_v4();
    let aged_dropped = Uuid::new_v4();
    let recent_handled = Uuid::new_v4();
    let aged_pending = Uuid::new_v4();
    for (id, state, days_ago, handled) in [
        (aged_handled, "handled", 95, true),
        (aged_dropped, "dropped", 91, true),
        (recent_handled, "handled", 10, true),
        (aged_pending, "pending", 120, false),
    ] {
        sqlx::query(
            "INSERT INTO learning_signals ( \
                company_id, id, department_id, channel_id, run_id, kind, text, reason, author, \
                external, access_level, state, created_at, handled_at \
             ) VALUES ( \
                $1, $2, $3, $4, $5, 'suggestion', 'Retention test ' || $2::text, 'Reason', \
                jsonb_build_object('actor_type', 'agent', 'actor_id', gen_random_uuid()::text, 'actor_name', 'bot'), \
                false, 0::smallint, $6, \
                clock_timestamp() - make_interval(days => $7), \
                CASE WHEN $8 THEN clock_timestamp() - make_interval(days => $7) ELSE NULL END \
             )",
        )
        .bind(company.as_uuid())
        .bind(id)
        .bind(dept.as_uuid())
        .bind(desk)
        .bind(f.scope.run.as_uuid())
        .bind(state)
        .bind(days_ago)
        .bind(handled)
        .execute(pool)
        .await
        .unwrap();
    }
    let swept = f.persistence().sweep_learning_signals(256).await.unwrap();
    assert_eq!(swept, 2);
    let remaining: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM learning_signals WHERE company_id = $1 AND id = ANY($2)",
    )
    .bind(company.as_uuid())
    .bind(vec![
        aged_handled,
        aged_dropped,
        recent_handled,
        aged_pending,
    ])
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(remaining.contains(&recent_handled));
    assert!(remaining.contains(&aged_pending));
    assert!(!remaining.contains(&aged_handled));
    assert!(!remaining.contains(&aged_dropped));

    // `retire_tree` active-claim guard + `ON DELETE SET NULL (pass_run_id)` once handled:
    // Admit a second run on the same company to serve as a pass run, finish it, age it >90 days.
    let pass_cmd = f
        .admission
        .prepare(f.admission.request("pass-run", f.admission.manual()))
        .await;
    f.persistence().admit(&pass_cmd).await.unwrap();
    let pass_run = pass_cmd.proposed_run_id();
    let old_finished = chrono::Utc::now() - chrono::Duration::days(100);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_runs SET state = 'succeeded', finished_at = $3, terminal_execution_id = $4 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(pass_run.as_uuid())
    .bind(old_finished)
    .bind(pass_cmd.first_execution_id().as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE background_tasks SET status = 'completed' WHERE company_id = $1 AND workflow_execution_id = $2",
    )
    .bind(company.as_uuid())
    .bind(pass_cmd.first_execution_id().as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let claimed_sig = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO learning_signals ( \
            company_id, id, department_id, channel_id, run_id, kind, text, reason, author, \
            external, access_level, state, pass_run_id \
         ) VALUES ( \
            $1, $2, $3, $4, $5, 'suggestion', 'Claimed signal', 'Reason', \
            jsonb_build_object('actor_type', 'agent', 'actor_id', gen_random_uuid()::text, 'actor_name', 'bot'), \
            false, 0::smallint, 'claimed', $6 \
         )",
    )
    .bind(company.as_uuid())
    .bind(claimed_sig)
    .bind(dept.as_uuid())
    .bind(desk)
    .bind(f.scope.run.as_uuid())
    .bind(pass_run.as_uuid())
    .execute(pool)
    .await
    .unwrap();

    let root = RetentionRoot {
        finished_at: old_finished,
        company,
        run: pass_run,
    };
    assert!(
        f.persistence().retire_tree(root).await.unwrap().is_none(),
        "retire_tree must skip a pass run that still holds claimed signals"
    );

    // Once handled, `retire_tree` succeeds and sets `pass_run_id = NULL` without FK violation.
    sqlx::query(
        "UPDATE learning_signals SET state = 'handled', handled_at = clock_timestamp() \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(claimed_sig)
    .execute(pool)
    .await
    .unwrap();
    assert!(
        f.persistence().retire_tree(root).await.unwrap().is_some(),
        "retire_tree must retire pass run once its signals are handled"
    );
    let pass_ref: Option<Uuid> = sqlx::query_scalar(
        "SELECT pass_run_id FROM learning_signals WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(claimed_sig)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(pass_ref, None);
}

/// AC7: `propose_learning` offered only when desk mode != `off`, preserves frozen preparation
/// across BOTH `off -> review` and `review -> off` mid-run flips, enforces `learning.not_enabled`,
/// dedups normalized text within a run, enforces 3/run cap (`learning.suggestion_limit`), does not
/// consume a slot on `learning.queue_full`, and replays cleanly from checkpoint without duplicating.
#[tokio::test]
async fn learning_capture_propose_learning_lifecycle_and_replay() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ProposeLearning],
    ))
    .await;
    let company = s.company();
    let owner = s.tool.fixture.target.actor.user_id();
    let (desk, dept) = create_desk_in_root(s.p(), company, "Learning Desk", "members").await;

    // 1. Mode `off`: `propose_learning` is NOT offered to the model.
    let claim_off = s.claim_from(desk, "propose-off").await;
    let mut llm_off = scripted_llm(vec![LlmTurn::text("\"done\"")]).await;
    register_scripted_agent_base_url(s.tool.agent, &llm_off.base_url);
    let runtime = s.tool.runtime();
    let WorkflowHandlerOutcome::Completed(Ok(_)) =
        Box::pin(runtime.execute(&kind(), &claim_off)).await
    else {
        panic!("agent step on mode-off desk should complete");
    };
    let req_off = llm_off.requests.recv().await.unwrap();
    let offered_off: Vec<&str> = req_off["tools"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t["function"]["name"].as_str())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        !offered_off.contains(&"propose_learning"),
        "propose_learning must not be offered when mode is off: {offered_off:?}"
    );
    s.tool.cancel(claim_off.fence.scope, "cancel-off").await;

    // 2. Mid-run `off -> review` flip: freeze while off, flip desk to review, re-prepare must
    // restore without conflict AND keep `propose_learning` absent!
    let claim_flip_on = s.claim_from(desk, "propose-flip-on").await;
    let prepared_off = s.p().prepare_agent(&claim_flip_on, lease()).await.unwrap();
    let crate::application::workflow::agent::AgentPreparationResult::Ready(prep_off) = prepared_off
    else {
        panic!("expected Ready preparation");
    };
    assert!(!prep_off.prepared.proposes_learnings());
    enable_desk_learning(s.p(), company, owner, desk, LearningMode::Review).await;
    let restored_after_on = s.p().prepare_agent(&claim_flip_on, lease()).await.unwrap();
    let crate::application::workflow::agent::AgentPreparationResult::Ready(prep_restored_off) =
        restored_after_on
    else {
        panic!("restore after off -> review flip must succeed");
    };
    assert!(
        !prep_restored_off.prepared.proposes_learnings(),
        "step frozen while off must not suddenly gain propose_learning on resume"
    );
    s.tool
        .cancel(claim_flip_on.fence.scope, "cancel-flip-on")
        .await;

    // 3. Mode `review`: offered with exact description; dedup + 3/run cap + agent author + replay.
    let claim_on = s.claim_from(desk, "propose-on").await;
    let mut llm_on = scripted_llm(vec![
        LlmTurn::tool_call(
            "propose_learning",
            json!({"text": "Always cite order IDs", "scope": "desk", "reason": "Customer asked for it"}),
        ),
        LlmTurn::tool_call(
            "propose_learning",
            json!({"text": "  Always cite order IDs  ", "scope": "desk", "reason": "Duplicate text"}),
        ),
        LlmTurn::tool_call(
            "propose_learning",
            json!({"text": "Escalate refunds over 500 EUR", "scope": "department", "reason": "Policy"}),
        ),
        LlmTurn::tool_call(
            "propose_learning",
            json!({"text": "Verify SKU before replying", "scope": "step", "reason": "Avoided mistake"}),
        ),
        LlmTurn::tool_call(
            "propose_learning",
            json!({"text": "Fourth suggestion exceeds limit", "scope": "desk", "reason": "Extra"}),
        ),
        LlmTurn::text("\"proposed\""),
    ])
    .await;
    register_scripted_agent_base_url(s.tool.agent, &llm_on.base_url);
    let WorkflowHandlerOutcome::Completed(Ok(_)) =
        Box::pin(runtime.execute(&kind(), &claim_on)).await
    else {
        panic!("agent step with propose_learning should complete");
    };
    let req1 = llm_on.requests.recv().await.unwrap();
    let tool_entry = req1["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "propose_learning")
        .expect("propose_learning must be offered when mode is review");
    assert_eq!(
        tool_entry["function"]["description"],
        PROPOSE_LEARNING_DESCRIPTION
    );
    // Drain requests up to final turn and inspect tool responses.
    let mut last_req = req1;
    while let Ok(next) = llm_on.requests.try_recv() {
        last_req = next;
    }
    let tool_results: Vec<Value> = last_req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).unwrap())
        .collect();
    assert_eq!(tool_results.len(), 5, "{tool_results:?}");
    assert_eq!(tool_results[0]["status"], "queued");
    assert_eq!(
        tool_results[1], tool_results[0],
        "duplicate normalized text returns original signal without consuming slot"
    );
    assert_eq!(tool_results[2]["status"], "queued");
    assert_eq!(tool_results[3]["status"], "queued");
    assert_eq!(tool_results[4]["error"]["code"], LEARNING_SUGGESTION_LIMIT);

    let sigs = signals_for_company(s.pool(), company).await;
    assert_eq!(sigs.len(), 3);
    assert!(
        sigs.iter()
            .all(|sig| sig.kind == "suggestion" && sig.reason.is_some() && sig.state == "pending")
    );
    assert!(sigs.iter().all(|sig| sig.author["actor_type"] == "agent"
        && sig.author["actor_id"] == s.tool.agent.to_string()));
    let step_sig = sigs
        .iter()
        .find(|sig| sig.scope_hint.as_deref() == Some("step"))
        .expect("step-scoped suggestion");
    assert!(step_sig.workflow_id.is_some());
    assert!(step_sig.step_key.is_some());
    s.tool.cancel(claim_on.fence.scope, "cancel-on").await;

    // 3b. Direct live checkpoint replay: use a SaveOnly dispatch so the real agent runtime saves
    // a pending `propose_learning` invocation into `task_harness_runs`, then invoke
    // `ProposeLearningDispatch::propose_learning` twice under the live fence!
    struct SaveOnly;
    #[async_trait::async_trait]
    impl AgentToolDispatch for SaveOnly {
        async fn dispatch(
            &self,
            _: WorkflowFence,
            _: &PreparedTool,
            _: ModelToolCallId,
            _: Value,
        ) -> AppResult<AgentToolObservation> {
            Err(AppError::ServiceUnavailable("stop after prepare".into()))
        }
    }
    let claim_replay = s.claim_from(desk, "propose-replay").await;
    let args = json!({"text": "Replay once only", "scope": "desk", "reason": "Idempotency test"});
    let llm_replay = scripted_llm(vec![LlmTurn::tool_call("propose_learning", args.clone())]).await;
    register_scripted_agent_base_url(s.tool.agent, &llm_replay.base_url);
    let save_runtime = crate::adapters::harness::rig::WorkflowAgentRuntime::new(
        crate::adapters::harness::rig::providers::ProviderRegistry::standard().unwrap(),
        s.p().clone(),
        SaveOnly,
        None,
        lease(),
    );
    let _ = Box::pin(save_runtime.execute(&kind(), &claim_replay)).await;
    let (ckpt_json, prep_json): (Value, Value) = sqlx::query_as(
        "SELECT checkpoint, workflow_prepared FROM task_harness_runs \
          WHERE company_id = $1 AND workflow_run_id = $2 AND workflow_execution_id = $3",
    )
    .bind(company.as_uuid())
    .bind(claim_replay.fence.scope.run.as_uuid())
    .bind(claim_replay.fence.scope.execution.as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    let inv_id_str = ckpt_json["invocations"][0]["call"]["invocation_id"]
        .as_str()
        .unwrap();
    let tools: Vec<PreparedTool> = serde_json::from_value(prep_json["tools"].clone()).unwrap();
    let replay_tool = tools
        .iter()
        .find(|t| t.name.as_str() == "propose_learning")
        .unwrap();
    let call = ProposeLearningToolCall {
        origin: replay_tool.origin.unwrap(),
        call: ModelToolCallId::parse(inv_id_str).unwrap(),
        arguments: args,
    };
    let AgentToolObservation::Completed(first_res) = s
        .p()
        .propose_learning(claim_replay.fence, call.clone())
        .await
        .unwrap()
    else {
        panic!("expected Completed");
    };
    assert_eq!(first_res["status"], "queued");
    assert_eq!(signals_for_company(s.pool(), company).await.len(), 4);
    let AgentToolObservation::Completed(second_res) = s
        .p()
        .propose_learning(claim_replay.fence, call)
        .await
        .unwrap()
    else {
        panic!("expected Completed on replay");
    };
    assert_eq!(
        second_res, first_res,
        "replayed invocation must return exact original receipt"
    );
    assert_eq!(
        signals_for_company(s.pool(), company).await.len(),
        4,
        "replayed invocation must not insert a duplicate signal"
    );
    s.tool
        .cancel(claim_replay.fence.scope, "cancel-replay")
        .await;

    // 4. Mid-run `review -> off` flip:
    let claim_flip_off = s.claim_from(desk, "propose-flip-off").await;
    let crate::application::workflow::agent::AgentPreparationResult::Ready(prep_on) =
        s.p().prepare_agent(&claim_flip_off, lease()).await.unwrap()
    else {
        panic!("expected Ready preparation");
    };
    assert!(prep_on.prepared.proposes_learnings());
    // Flip desk mode to `off` mid-run!
    enable_desk_learning(s.p(), company, owner, desk, LearningMode::Off).await;
    // Restore frozen preparation must succeed cleanly with `propose_learning` still frozen in tools.
    let crate::application::workflow::agent::AgentPreparationResult::Ready(prep_resumed) =
        s.p().prepare_agent(&claim_flip_off, lease()).await.unwrap()
    else {
        panic!("restore after review -> off flip must succeed");
    };
    assert!(prep_resumed.prepared.proposes_learnings());

    // Running the agent now invokes `propose_learning` -> returns `learning.not_enabled`!
    let mut llm_flip = scripted_llm(vec![
        LlmTurn::tool_call(
            "propose_learning",
            json!({"text": "Too late", "scope": "desk", "reason": "Turned off mid-run"}),
        ),
        LlmTurn::text("\"ok\""),
    ])
    .await;
    register_scripted_agent_base_url(s.tool.agent, &llm_flip.base_url);
    let WorkflowHandlerOutcome::Completed(Ok(_)) =
        Box::pin(runtime.execute(&kind(), &claim_flip_off)).await
    else {
        panic!("agent step after review -> off flip should complete");
    };
    let _ = llm_flip.requests.recv().await.unwrap();
    let second_flip = llm_flip.requests.recv().await.unwrap();
    let flip_result: Value = serde_json::from_str(
        second_flip["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["role"] == "tool")
            .unwrap()["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(flip_result["error"]["code"], LEARNING_NOT_ENABLED);
    assert_eq!(signals_for_company(s.pool(), company).await.len(), 4);
    s.tool
        .cancel(claim_flip_off.fence.scope, "cancel-flip-off")
        .await;

    // 5. Queue full (`500` pending) returns `learning.queue_full` and does NOT consume a 3/run slot.
    enable_desk_learning(s.p(), company, owner, desk, LearningMode::Review).await;
    sqlx::query(
        "INSERT INTO learning_signals ( \
            company_id, id, department_id, channel_id, run_id, kind, text, reason, author, \
            external, access_level, state \
         ) \
         SELECT $1, gen_random_uuid(), $2, $3, $4, 'suggestion', \
                'Filler ' || g::text, 'Filler reason', \
                jsonb_build_object('actor_type', 'agent', 'actor_id', $5::text, 'actor_name', 'bot'), \
                false, 0::smallint, 'pending' \
           FROM generate_series(1, 496) AS g",
    )
    .bind(company.as_uuid())
    .bind(dept.as_uuid())
    .bind(desk)
    .bind(claim_on.fence.scope.run.as_uuid())
    .bind(s.tool.agent)
    .execute(s.pool())
    .await
    .unwrap();

    let claim_full = s.claim_from(desk, "propose-full").await;
    let mut llm_full = scripted_llm(vec![
        LlmTurn::tool_call(
            "propose_learning",
            json!({"text": "Hits queue cap", "scope": "desk", "reason": "Full queue"}),
        ),
        LlmTurn::text("\"full\""),
    ])
    .await;
    register_scripted_agent_base_url(s.tool.agent, &llm_full.base_url);
    let WorkflowHandlerOutcome::Completed(Ok(_)) =
        Box::pin(runtime.execute(&kind(), &claim_full)).await
    else {
        panic!("agent step on full queue should complete");
    };
    let _ = llm_full.requests.recv().await.unwrap();
    let second_full = llm_full.requests.recv().await.unwrap();
    let full_result: Value = serde_json::from_str(
        second_full["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["role"] == "tool")
            .unwrap()["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(full_result["error"]["code"], LEARNING_QUEUE_FULL);
    let run_suggestions: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learning_signals WHERE company_id = $1 AND run_id = $2 AND kind = 'suggestion'",
    )
    .bind(company.as_uuid())
    .bind(claim_full.fence.scope.run.as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(
        run_suggestions, 0,
        "queue_full must not consume a per-run suggestion slot"
    );
}

/// AC8: root run failures (both unhandled and `final_error -> $end`) write 1 `run_failure` signal;
/// child runs write 0; last tool error is included ONLY when `content_exact && tool_result_exact`.
#[tokio::test]
async fn learning_capture_run_failure_root_vs_child_and_error_level() {
    // 1. Unhandled root failure + child run failure exclusion + accounted vs unaccounted tool error
    let f = Box::pin(DecisionFixture::new(1, None)).await;
    let company = f.scope.company;
    let pool = f.persistence().pool();
    let (desk, _) = create_desk_in_root(f.persistence(), company, "Fail Desk", "members").await;
    attach_run_to_desk(pool, company, f.scope.run, desk).await;
    enable_desk_learning(
        f.persistence(),
        company,
        f.owner_id(),
        desk,
        LearningMode::Review,
    )
    .await;

    // Mark root run as failed and seed an exact accounted tool error in task_harness_runs.
    let agent_id = Uuid::new_v4();
    let harness_id = Uuid::new_v4();
    let invocation_id = Uuid::new_v4();
    let fake_prepared = json!({
        "tools": [{
            "declared": "propose_learning",
            "origin": {"manifest": Uuid::new_v4(), "agent": agent_id, "revision": Uuid::new_v4(), "binding": Uuid::new_v4()},
            "name": "propose_learning",
            "input_schema": {},
            "target": {"kind": "propose_learning"}
        }]
    });
    let fake_checkpoint = json!({
        "schema_version": 1,
        "run_id": harness_id,
        "identity": {
            "company_id": company.as_uuid(),
            "task_id": f.scope.job.0,
            "agent_id": agent_id,
            "harness": "rig",
            "provider": "openai",
            "model": "gpt-4o",
            "capability_fingerprint": "a".repeat(64),
            "response_contract": null
        },
        "revision": 1,
        "state": "active",
        "policy": {
            "model_calls": 4,
            "tool_calls": 4,
            "request_input_tokens": 131072,
            "request_output_tokens": 4096,
            "total_input_tokens": 262144,
            "total_output_tokens": 16384
        },
        "seed": [],
        "messages": [{"role": "user", "text": "Handle this request"}],
        "reservations": [],
        "turns": [],
        "invocations": [{
            "call": {
                "invocation_id": invocation_id,
                "call_id": "call_1",
                "item_id": null,
                "tool_id": "propose_learning",
                "arguments": {}
            },
            "turn": 1,
            "ordinal": 0,
            "state": "completed",
            "result": {"error": {"code": "learning.queue_full", "message": "Queue is full"}}
        }],
        "final_output": null,
        "executions": [],
        "tool_catalogue_fingerprint": null,
        "contract_fingerprint": null
    });
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_runs SET state = 'failed', finished_at = clock_timestamp(), \
         terminal_execution_id = $3, content_exact = true WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(f.scope.run.as_uuid())
    .bind(f.scope.execution.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO task_harness_runs ( \
            id, company_id, task_id, agent_id, workflow_run_id, workflow_execution_id, \
            workflow_generation, workflow_worker_id, workflow_attempt, workflow_prepared, \
            schema_version, revision, state, checkpoint \
         ) VALUES ($1, $2, $3, $4, $5, $6, gen_random_uuid(), gen_random_uuid(), 1, $7, 1, 1, 'active', $8)",
    )
    .bind(harness_id)
    .bind(company.as_uuid())
    .bind(f.scope.job.0)
    .bind(agent_id)
    .bind(f.scope.run.as_uuid())
    .bind(f.scope.execution.as_uuid())
    .bind(&fake_prepared)
    .bind(&fake_checkpoint)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut conn = pool.acquire().await.unwrap();
    let code = FailureCode::parse("agent.tool_error").unwrap();
    super::super::escalations::run_failed_on(&mut conn, f.scope, &code)
        .await
        .unwrap();
    let sigs = signals_for_company(pool, company).await;
    assert_eq!(sigs.len(), 1);
    assert_eq!(sigs[0].kind, "run_failure");
    assert_eq!(sigs[0].author["actor_type"], "system");
    assert!(
        sigs[0].text.contains("learning.queue_full: Queue is full"),
        "exact accounted tool error should be included: {}",
        sigs[0].text
    );

    // 2. Unaccounted HTTP tool error MUST be omitted (never leaked into signal text).
    let f_http = Box::pin(DecisionFixture::new(1, None)).await;
    let c2 = f_http.scope.company;
    let p2 = f_http.persistence().pool();
    let (desk2, _) = create_desk_in_root(f_http.persistence(), c2, "Http Fail", "members").await;
    attach_run_to_desk(p2, c2, f_http.scope.run, desk2).await;
    enable_desk_learning(
        f_http.persistence(),
        c2,
        f_http.owner_id(),
        desk2,
        LearningMode::Review,
    )
    .await;
    let h2 = Uuid::new_v4();
    let mut http_prep = fake_prepared;
    http_prep["tools"][0]["declared"] = json!("http_call");
    http_prep["tools"][0]["target"] = json!({"kind": "http", "connection": Uuid::new_v4()});
    let mut http_ckpt = fake_checkpoint;
    http_ckpt["run_id"] = json!(h2);
    http_ckpt["identity"]["company_id"] = json!(c2.as_uuid());
    http_ckpt["identity"]["task_id"] = json!(f_http.scope.job.0);
    http_ckpt["invocations"][0]["call"]["tool_id"] = json!("http_call");
    http_ckpt["invocations"][0]["result"] =
        json!({"error": {"code": "http.500", "message": "SECRET_DOWNSTREAM_BODY"}});
    let mut tx = p2.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_runs SET state = 'failed', finished_at = clock_timestamp(), \
         terminal_execution_id = $3, content_exact = true WHERE company_id = $1 AND id = $2",
    )
    .bind(c2.as_uuid())
    .bind(f_http.scope.run.as_uuid())
    .bind(f_http.scope.execution.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO task_harness_runs ( \
            id, company_id, task_id, agent_id, workflow_run_id, workflow_execution_id, \
            workflow_generation, workflow_worker_id, workflow_attempt, workflow_prepared, \
            schema_version, revision, state, checkpoint \
         ) VALUES ($1, $2, $3, $4, $5, $6, gen_random_uuid(), gen_random_uuid(), 1, $7, 1, 1, 'active', $8)",
    )
    .bind(h2)
    .bind(c2.as_uuid())
    .bind(f_http.scope.job.0)
    .bind(agent_id)
    .bind(f_http.scope.run.as_uuid())
    .bind(f_http.scope.execution.as_uuid())
    .bind(&http_prep)
    .bind(&http_ckpt)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut conn2 = p2.acquire().await.unwrap();
    super::super::escalations::run_failed_on(&mut conn2, f_http.scope, &code)
        .await
        .unwrap();
    let sigs2 = signals_for_company(p2, c2).await;
    assert_eq!(sigs2.len(), 1);
    assert!(
        !sigs2[0].text.contains("SECRET_DOWNSTREAM_BODY"),
        "unaccounted HTTP error must not leak into signal text: {}",
        sigs2[0].text
    );

    // 3. Child run failure writes 0 signals.
    let f_child = Box::pin(DecisionFixture::new(1, None)).await;
    let c3 = f_child.scope.company;
    let p3 = f_child.persistence().pool();
    let (desk3, _) = create_desk_in_root(f_child.persistence(), c3, "Child Fail", "members").await;
    attach_run_to_desk(p3, c3, f_child.scope.run, desk3).await;
    enable_desk_learning(
        f_child.persistence(),
        c3,
        f_child.owner_id(),
        desk3,
        LearningMode::Review,
    )
    .await;
    let mut tx = p3.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_runs SET state = 'failed', finished_at = clock_timestamp(), \
         parent_run_id = $3, parent_execution_id = $4, terminal_execution_id = $5 \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(c3.as_uuid())
    .bind(f_child.scope.run.as_uuid())
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .bind(f_child.scope.execution.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut conn3 = p3.acquire().await.unwrap();
    super::super::escalations::run_failed_on(&mut conn3, f_child.scope, &code)
        .await
        .unwrap();
    assert!(
        signals_for_company(p3, c3).await.is_empty(),
        "child run failure must write 0 signals"
    );

    // 4. Authored `final_error -> $end` route via `recovery::retire_on` writes 1 signal!
    let s_route = Box::pin(CallSetup::new()).await;
    let c4 = s_route.company();
    let p4 = s_route.pool();
    let owner4 = s_route.tool.fixture.target.actor.user_id();
    let (desk4, _) = create_desk_in_root(s_route.p(), c4, "Route End", "members").await;
    enable_desk_learning(s_route.p(), c4, owner4, desk4, LearningMode::Review).await;
    // Publish a workflow whose `agent.run` step has an explicit `error: "$end"` route
    // (taking `RouteSelection::FinalError -> $end` in `recovery::route_failure`, bypassing `escalations::run_failed_on`).
    let mut route_src: Value =
        serde_json::from_str(&registry::example("agent.run").unwrap().source).unwrap();
    let entry_key = route_src["entry"].as_str().unwrap().to_owned();
    route_src["steps"][&entry_key]["routes"]["error"] = json!("$end");
    let route_ver = super::workflow_tool_support::publish_parent_with(
        &s_route.tool.fixture,
        "route-end-v1",
        route_src.to_string(),
        step_builtins::StepBuiltinPublicationDirectory {
            persistence: s_route.p().clone(),
        },
    )
    .await
    .unwrap();
    let route_binding = s_route
        .responder_on(desk4, route_ver, s_route.run_as, json!({}))
        .await;
    let route_target = BindingTarget {
        company: c4,
        actor: s_route.tool.fixture.target.actor,
        binding: route_binding,
    };
    let route_scope = super::admitted_as(
        &s_route.tool.fixture,
        route_target,
        RelatedAssociation::Channel(RelatedChannelId::new(desk4)),
        "route-end-run",
    )
    .await;
    let (ceiling, content_level): (i16, i16) = sqlx::query_as(
        "UPDATE workflow_runs SET content_exact = false
          WHERE company_id = $1 AND id = $2
          RETURNING knowledge_ceiling::smallint, content_level::smallint",
    )
    .bind(c4.as_uuid())
    .bind(route_scope.run.as_uuid())
    .fetch_one(p4)
    .await
    .unwrap();
    assert!(
        ceiling > content_level,
        "the admitted fixture must distinguish the ceiling from the content level"
    );
    let claim = s_route
        .p()
        .claim_io(route_scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .unwrap();
    let terminal_err = WorkflowFailure {
        failure: StepFailure::new(
            FailureClass::Terminal,
            FailureCode::parse("agent.tool_error").unwrap(),
            None,
        )
        .unwrap(),
        safety: RetrySafety::SafeToRetry,
    };
    assert!(
        s_route
            .p()
            .release_io(
                claim.fence,
                lease(),
                LeaseReleaseCause::Classified(terminal_err),
            )
            .await
            .unwrap()
    );
    let sigs4 = signals_for_company(p4, c4).await;
    assert_eq!(
        sigs4.len(),
        1,
        "authored final_error -> $end failure must write 1 run_failure signal: {sigs4:?}"
    );
    assert_eq!(sigs4[0].kind, "run_failure");
    assert_eq!(sigs4[0].access_level, ceiling);
    assert!(!sigs4[0].content_exact);
}

/// AC9: competing failure settlement and cancellation on the same active root run write at most
/// 1 `run_failure` signal (1 if failure won, 0 if cancel won) and never deadlock.
#[tokio::test]
async fn learning_capture_competing_settlement_and_cancel() {
    let s = Box::pin(CallSetup::new()).await;
    let company = s.company();
    let pool = s.pool();
    let owner = s.tool.fixture.target.actor.user_id();
    let (desk, _) = create_desk_in_root(s.p(), company, "Race Desk", "members").await;
    enable_desk_learning(s.p(), company, owner, desk, LearningMode::Review).await;
    let claim = s.claim_from(desk, "race-run").await;
    let run = claim.fence.scope.run;
    let head = s.p().head(company, run).await.unwrap().unwrap();
    let cancel_cmd = CancelCommand {
        company_id: company,
        run_id: run,
        actor: WorkflowActor::authenticated(owner).unwrap(),
        command_key: IdempotencyKey::parse("race-cancel").unwrap(),
        expected_revision: head.revision,
    };
    let barrier = Barrier::new(2);
    let terminal_failure = WorkflowFailure {
        failure: StepFailure::new(
            FailureClass::Terminal,
            FailureCode::parse("agent.tool_error").unwrap(),
            None,
        )
        .unwrap(),
        safety: RetrySafety::SafeToRetry,
    };
    let fail_task = async {
        barrier.wait().await;
        s.p()
            .release_io(
                claim.fence,
                lease(),
                LeaseReleaseCause::Classified(terminal_failure),
            )
            .await
    };
    let cancel_task = async {
        barrier.wait().await;
        s.p().cancel(cancel_cmd).await
    };
    let (_failed, cancelled) = tokio::join!(fail_task, cancel_task);
    let sigs = signals_for_company(pool, company).await;
    let run_state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    if matches!(cancelled, Ok(CancelResult::Applied { .. })) || run_state == "cancelled" {
        assert_eq!(
            sigs.len(),
            0,
            "when cancellation wins, 0 run_failure signals should exist"
        );
    } else {
        assert_eq!(run_state, "failed");
        assert_eq!(
            sigs.len(),
            1,
            "when failure wins, exactly 1 run_failure signal should exist"
        );
    }
}

/// AC10: Decision page "Teach this desk" fieldset renders only when learning is enabled,
/// sits after Feedback and before submit buttons, groups classifier/decision labels with
/// `<optgroup>` + `<step_key>::<label>`, and uses clean daisyUI 5 classes.
#[tokio::test]
async fn learning_capture_decision_page_teach_fieldset() {
    let f = Box::pin(ModelDecisionFixture::new()).await;
    let view = f.park().await;
    let html_on = workflow_decision_page(&view, None, None);
    let feedback_pos = html_on
        .find(r#"name="feedback""#)
        .expect("feedback textarea");
    let teach_pos = html_on.find("Teach this desk").expect("teach fieldset");
    let submit_pos = html_on
        .find(r#"name="choice""#)
        .expect("submit choice buttons");
    assert!(
        feedback_pos < teach_pos && teach_pos < submit_pos,
        "Teach fieldset must sit after Feedback and before submit buttons"
    );
    assert!(html_on.contains(r#"<optgroup label="classify_flat">"#));
    assert!(html_on.contains(r#"value="classify_flat::billing""#));
    assert!(html_on.contains(r#"<optgroup label="classify_obj">"#));
    assert!(html_on.contains(r#"value="classify_obj::urgent""#));
    assert!(html_on.contains(r#"<optgroup label="decide_route">"#));
    assert!(html_on.contains(r#"value="decide_route::escalate""#));
    assert!(!html_on.contains("bordered"));

    // Preserved inputs on validation error render checked + selected options.
    let inputs = DecisionFormInputs::Submission(DecisionInputs {
        values: [
            ("teach_enabled".into(), "1".into()),
            ("teach_scope".into(), "step".into()),
            ("teach_step_key".into(), "classify_flat".into()),
            (
                "teach_expected_label".into(),
                "classify_flat::billing".into(),
            ),
            ("teach_note".into(), "Keep <safe> note".into()),
        ]
        .into_iter()
        .collect(),
    });
    let re_rendered = workflow_decision_section(&view, None, None, None, Some(&inputs));
    assert!(re_rendered.contains("checked"));
    assert!(re_rendered.contains(r#"value="classify_flat::billing" selected"#));
    assert!(re_rendered.contains("Keep &lt;safe&gt; note"));

    // When `teach_options` is `None` (mode `off`), no fieldset is rendered.
    let mut off_view = view;
    off_view.teach_options = None;
    let html_off = workflow_decision_page(&off_view, None, None);
    assert!(!html_off.contains("Teach this desk"));
}
