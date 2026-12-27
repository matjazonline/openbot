//! Phase `p03` (`plan/.archive/feedback-learning/03-analysis-review-and-auto-apply.md`) database-backed tests:
//! `learning.gather` and `learning.apply` handlers, full `learning-review` template runs with
//! scripted LLM, empty/busy/deferral/drop, level ceiling & target guard, per-scope auto rules
//! (including multi-desk / cross-department step scope), outsider & public-desk review routing,
//! DB-verified reviewed apply (forged/duplicate/cap/clearance/reject), `move_up` + rationale trim,
//! shared-source claimed preservation, self-capture exclusion, 90-day retention protection +
//! source-run cascade deletion, pass interval/authority/generic-schedules protection, idempotent
//! receipt replay, worst-case context budget, authority revocations, and all 7 real concurrent races.
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};
use tokio::sync::{Barrier, Notify};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    adapters::{
        http::pages::{
            ScheduleFormPaneProps, ScheduleRunsColumnProps, schedule_form_pane,
            schedule_runs_column_fragment, workflow_decision_page,
        },
        persistence::{
            PostgresPersistence,
            department::PostgresDepartments,
            test_support::{OwnDatabase, create_channel, own_database, provisioning_templates},
            workflow::learning_signals::{
                CaptureOutcome, SignalCaptureContent, SignalCaptureInput, capture_signal_on,
            },
        },
    },
    app_error::AppError,
    application::{
        learning::{
            AddLearning, ConfigureLearningPass, INTERVAL_UNSUPPORTED_CODE, LearningUseCases,
            SetDepartmentMode, SetDeskMode, limits,
        },
        ports::{
            channel::ChannelWrite,
            department::{DepartmentRoleAssignment, DepartmentWrite},
        },
        use_cases::{
            builtin_agent_library::LEARNING_ANALYST_SLUG,
            company::{CompanyPersistence, CompanyWrite},
            department::DepartmentUseCases,
            schedule::SchedulePersistence,
        },
        workflow::{
            AdmissionResult, AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey,
            RelatedAssociation, RelatedChannelId, WorkflowActor,
            activation::{ActivationRequest, WorkflowJobId},
            decisions::*,
            learning_steps::WorkflowLearningSteps,
            lease::{ClaimedWorkflow, LeasePolicy, WorkflowLeases, WorkflowWorkerId},
            lifecycle::{
                BindingTarget, ConfigureBinding, DefinitionTarget, DraftContent, PublishDraft,
                SaveDraft, SetBindingActivity,
            },
            polling::PollPolicy,
            storage::{RetentionRoot, WorkflowStorageMaintenance},
            waits::WorkflowWaits,
            worker::WorkflowWorker,
        },
    },
    domain::{
        entities::{
            access_level::AccessLevel,
            correlation::CorrelationId,
            department::{Department, DepartmentId, DepartmentRole},
            learning::{
                LearningKind, LearningMode, LearningScope, LearningSignalAuthor,
                LearningSignalKind, LearningSignalScopeHint,
            },
            schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite},
            transport::PrincipalId,
        },
        workflow::{
            CompanyId, ContextLimits, DraftRevision, ExecutionId, RunId, TriggerId, TriggerRef,
            TriggerSource, VersionId, WorkflowBindingId, WorkflowId,
        },
    },
    infra::workflow::WorkflowEngine,
    services::test_support::{
        LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, register_scripted_agent_base_url, scripted_llm,
    },
};

struct PassFixture {
    _db: OwnDatabase,
    persistence: PostgresPersistence,
    engine: WorkflowEngine,
    learning: LearningUseCases,
    departments: DepartmentUseCases,
    company: CompanyId,
    owner: Uuid,
    owner_principal: PrincipalId,
    root: DepartmentId,
}

impl PassFixture {
    async fn new() -> Self {
        let db = own_database().await.expect("test database required");
        let pool = db.pool.clone();
        let persistence = PostgresPersistence::new(pool.clone());
        let suffix = Uuid::new_v4().simple().to_string();
        let owner = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users (id, username, email, password_hash) \
             VALUES ($1, $2, $3, 'hash')",
        )
        .bind(owner)
        .bind(format!("p03-owner-{suffix}"))
        .bind(format!("p03-owner-{suffix}@example.test"))
        .execute(&pool)
        .await
        .unwrap();
        let company_row = CompanyPersistence::create(
            &persistence,
            owner,
            CompanyWrite {
                name: format!("Pass Co {suffix}"),
                slug: format!("pass-{suffix}"),
                ..CompanyWrite::default()
            },
        )
        .await
        .unwrap();
        let company = CompanyId::new(company_row.id);
        let root_id: Uuid =
            sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root")
                .bind(company.as_uuid())
                .fetch_one(&pool)
                .await
                .unwrap();
        let root = DepartmentId::new(root_id);
        let owner_principal_id: Uuid =
            sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
                .bind(company.as_uuid())
                .bind(owner)
                .fetch_one(&pool)
                .await
                .unwrap();
        let owner_principal = PrincipalId::new(owner_principal_id);
        sqlx::query(
            "INSERT INTO company_model_connections \
                 (company_id, unit_id, provider, api_key, models, default_for_unit) \
             VALUES ($1, $2, $3, 'sk-test-pass', ARRAY[$4], true)",
        )
        .bind(company.as_uuid())
        .bind(root.as_uuid())
        .bind(SCRIPTED_PROVIDER)
        .bind(SCRIPTED_MODEL)
        .execute(&pool)
        .await
        .unwrap();

        let engine = WorkflowEngine::for_tests(persistence.clone());
        let learning = LearningUseCases::new(Arc::new(persistence.clone()));
        let departments = DepartmentUseCases::new(
            Arc::new(persistence.clone()),
            Arc::new(PostgresDepartments::new(
                persistence.clone(),
                provisioning_templates(),
            )),
        );
        // Assign owner as Lead + Reviewer on root so every department inherits role holders unless overridden.
        for role in [DepartmentRole::Lead, DepartmentRole::Reviewer] {
            departments
                .assign_role(
                    owner,
                    company.as_uuid(),
                    root,
                    DepartmentRoleAssignment {
                        principal: owner_principal,
                        role,
                        decider: false,
                    },
                )
                .await
                .unwrap();
        }
        Self {
            _db: db,
            persistence,
            engine,
            learning,
            departments,
            company,
            owner,
            owner_principal,
            root,
        }
    }

    fn pool(&self) -> &sqlx::PgPool {
        self.persistence.pool()
    }

    fn actor(&self, user: Uuid) -> WorkflowActor {
        WorkflowActor::authenticated(user).unwrap()
    }

    async fn add_member(&self, role: &str, access_level: AccessLevel) -> (Uuid, PrincipalId) {
        let suffix = Uuid::new_v4().simple().to_string();
        let user_id = Uuid::new_v4();
        let principal_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users (id, username, email, password_hash) \
             VALUES ($1, $2, $3, 'hash')",
        )
        .bind(user_id)
        .bind(format!("p03-member-{suffix}"))
        .bind(format!("p03-member-{suffix}@example.test"))
        .execute(self.pool())
        .await
        .unwrap();
        let mut tx = self.pool().begin().await.unwrap();
        sqlx::query(
            "INSERT INTO principals (company_id, id, kind, user_id, display_label) \
             VALUES ($1, $2, 'person', $3, $4)",
        )
        .bind(self.company.as_uuid())
        .bind(principal_id)
        .bind(user_id)
        .bind(format!("Member {suffix}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO department_members (company_id, department_id, principal_id, root_user_id, access_level) \
             VALUES ($1, $2, $3, $4, $5::smallint)",
        )
        .bind(self.company.as_uuid())
        .bind(self.root.as_uuid())
        .bind(principal_id)
        .bind(user_id)
        .bind(access_level.as_i16())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        if role == "admin" {
            sqlx::query(
                "INSERT INTO department_roles (company_id, department_id, role, principal_id) \
                 VALUES ($1, $2, 'admin', $3)",
            )
            .bind(self.company.as_uuid())
            .bind(self.root.as_uuid())
            .bind(principal_id)
            .execute(self.pool())
            .await
            .unwrap();
        }
        (user_id, PrincipalId::new(principal_id))
    }

    async fn create_dept(
        &self,
        name: &str,
        slug: &str,
        parent: Option<DepartmentId>,
    ) -> Department {
        self.departments
            .create_department(
                self.owner,
                self.company.as_uuid(),
                DepartmentWrite {
                    name: name.into(),
                    slug: slug.into(),
                    parent_id: parent,
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap()
    }

    async fn create_desk(&self, dept: DepartmentId, name: &str, slug: &str, public: bool) -> Uuid {
        let ch = create_channel(
            &self.persistence,
            self.company.as_uuid(),
            ChannelWrite {
                name: name.into(),
                slug: slug.into(),
                description: None,
                alias_slugs: vec![],
                participant_emails: if public {
                    Some(vec!["@public".into()])
                } else {
                    None
                },
                enabled: true,
                add_3rd_party: true,
                created_by: None,
                department_id: Some(dept),
            },
        )
        .await
        .unwrap();
        ch.id
    }

    async fn set_dept_mode(&self, actor: Uuid, dept: DepartmentId, mode: LearningMode) {
        let rev = self
            .learning
            .department_overview(actor, self.company, dept)
            .await
            .unwrap()
            .settings
            .revision;
        self.learning
            .set_department_mode(
                actor,
                self.company,
                dept,
                SetDepartmentMode {
                    mode,
                    expected_revision: rev,
                    reason: format!("Set mode {mode:?}"),
                },
            )
            .await
            .unwrap();
    }

    async fn set_desk_mode(&self, actor: Uuid, desk: Uuid, mode: Option<LearningMode>) {
        let rev = self
            .learning
            .desk_overview(actor, self.company, desk)
            .await
            .unwrap()
            .settings
            .revision;
        self.learning
            .set_desk_mode(
                actor,
                self.company,
                desk,
                SetDeskMode {
                    mode,
                    expected_revision: rev,
                    reason: format!("Set desk mode {mode:?}"),
                },
            )
            .await
            .unwrap();
    }

    async fn pass_binding_and_analyst(
        &self,
        dept: DepartmentId,
    ) -> (WorkflowBindingId, Uuid, Uuid) {
        let (binding_id, analyst_id, schedule_id): (Option<Uuid>, Option<Uuid>, Option<Uuid>) =
            sqlx::query_as(
                "SELECT learning_pass_binding_id, learning_analyst_agent_id, learning_pass_schedule_id \
                   FROM departments WHERE company_id = $1 AND id = $2",
            )
            .bind(self.company.as_uuid())
            .bind(dept.as_uuid())
            .fetch_one(self.pool())
            .await
            .unwrap();
        (
            WorkflowBindingId::new(binding_id.expect("pass binding")),
            analyst_id.expect("analyst agent"),
            schedule_id.expect("pass schedule"),
        )
    }

    async fn pass_desk(&self, dept: DepartmentId) -> Uuid {
        let (binding_id, _, _) = self.pass_binding_and_analyst(dept).await;
        sqlx::query_scalar(
            "SELECT channel_id FROM workflow_bindings WHERE company_id = $1 AND id = $2",
        )
        .bind(self.company.as_uuid())
        .bind(binding_id.as_uuid())
        .fetch_one(self.pool())
        .await
        .unwrap()
    }

    /// Admit a real learning pass on `dept`'s provisioned `learning-review` binding.
    async fn admit_pass(&self, actor: Uuid, dept: DepartmentId, key: &str) -> RunId {
        let (binding, _, _) = self.pass_binding_and_analyst(dept).await;
        let desk = self.pass_desk(dept).await;
        self.admit_binding(
            actor,
            binding,
            desk,
            json!({"scheduled_for": Utc::now().to_rfc3339()}),
            key,
        )
        .await
    }

    /// Publish a workflow and bind it actively on `desk`, assigning `managing_department_id = dept`.
    async fn publish_and_bind(
        &self,
        actor: Uuid,
        dept: DepartmentId,
        desk: Uuid,
        source_json: Value,
        run_as: Uuid,
    ) -> (WorkflowId, VersionId, WorkflowBindingId) {
        let wf = WorkflowId::new(Uuid::new_v4());
        let mut src = source_json;
        src["workflow_id"] = json!(wf.as_uuid().to_string());
        let services = self.engine.services();
        let defs = services.definitions(vec![], vec![]);
        let target = DefinitionTarget {
            company: self.company,
            actor: self.actor(self.owner),
            workflow: wf,
        };
        defs.save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: format!("Test WF {}", wf.as_uuid()),
                description: String::new(),
                source: src.to_string(),
            },
        })
        .await
        .unwrap();
        let mut tx = self.pool().begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE workflow_definitions SET managing_department_id = $3 \
              WHERE company_id = $1 AND id = $2",
        )
        .bind(self.company.as_uuid())
        .bind(wf.as_uuid())
        .bind(dept.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let version = VersionId::new(Uuid::new_v4());
        defs.publish(PublishDraft {
            target,
            expected: DraftRevision::new(1).unwrap(),
            version,
            key: IdempotencyKey::parse(format!("pub-{}", version.as_uuid())).unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
        let binding = WorkflowBindingId::new(Uuid::new_v4());
        let b_target = BindingTarget {
            company: self.company,
            actor: self.actor(actor),
            binding,
        };
        let bindings = services.bindings();
        let configured = bindings
            .configure(ConfigureBinding {
                target: b_target,
                expected: None,
                association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
                version,
                params: json!({}),
                resources: Default::default(),
                run_as: Some(self.actor(run_as)),
                message_trigger: None,
                escalation: None,
            })
            .await
            .unwrap();
        bindings
            .activate(SetBindingActivity {
                target: b_target,
                expected: configured.revision,
            })
            .await
            .unwrap();
        (wf, version, binding)
    }

    /// Use the real binding and admission, with a registered test workflow in place of
    /// the shipped analyst so the handler cases can supply deterministic step inputs.
    async fn publish_test_pass(
        &self,
        actor: Uuid,
        department: DepartmentId,
        desk: Uuid,
        source: Value,
        run_as: Uuid,
    ) -> (WorkflowId, VersionId, WorkflowBindingId) {
        let suite = self
            .publish_and_bind(actor, department, desk, source, run_as)
            .await;
        register_test_pass(self.pool(), self.company, department, suite).await;
        suite
    }

    async fn admit_binding(
        &self,
        actor: Uuid,
        binding: WorkflowBindingId,
        desk: Uuid,
        input: Value,
        key: &str,
    ) -> RunId {
        let res = self
            .engine
            .services()
            .service()
            .admit(AdmitWorkflowRequest {
                selection: None,
                company_id: self.company,
                actor: self.actor(actor),
                association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
                trigger: TriggerRef::new(
                    self.company,
                    TriggerId::new(Uuid::new_v4()),
                    TriggerSource::Manual,
                )
                .unwrap(),
                correlation_id: CorrelationId::new(),
                binding_id: binding,
                idempotency_key: IdempotencyKey::parse(key).unwrap(),
                input,
                rerun_of: None,
                history_session: None,
                delivery_policy: DeliveryPolicy::Deliver,
                expected_binding_revision: None,
                admission_claim: None,
            })
            .await
            .unwrap();
        match res {
            AdmissionResult::Created(run) | AdmissionResult::Replayed(run) => run,
            other => panic!("expected Created/Replayed admission, got {other:?}"),
        }
    }

    /// Create a minimal completed source run on `desk` so `learning_signals` FKs reference a real run.
    async fn create_source_run(
        &self,
        dept: DepartmentId,
        desk: Uuid,
        key: &str,
    ) -> (WorkflowId, RunId) {
        let src = json!({
            "format_version": 1,
            "workflow_id": Uuid::nil().to_string(),
            "input_schema": {"type": "object"},
            "parameter_schema": {"type": "object"},
            "output_schema": {"type": "object"},
            "resources": [],
            "entry": "classify",
            "steps": {
                "classify": {
                    "type": "data.map",
                    "with": {"value": {"literal": {"ok": true}}, "output_schema": {"literal": {"type": "object"}}},
                    "routes": {"success": "$end"}
                }
            },
            "limits": {"max_steps": 10, "max_context_bytes": 65536}
        });
        let (wf, _, binding) = self
            .publish_and_bind(self.owner, dept, desk, src, self.owner)
            .await;
        let run = self
            .admit_binding(self.owner, binding, desk, json!({}), key)
            .await;
        self.drive_run_until(run, &["succeeded"]).await;
        (wf, run)
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_signal(
        &self,
        dept: DepartmentId,
        desk: Uuid,
        run: RunId,
        workflow: Option<WorkflowId>,
        step_key: Option<&str>,
        text: &str,
        external: bool,
        access_level: AccessLevel,
        state: &str,
        pass_run: Option<RunId>,
        deferrals: i16,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let author = serde_json::to_value(LearningSignalAuthor::system()).unwrap();
        sqlx::query(
            "INSERT INTO learning_signals ( \
                company_id, id, department_id, channel_id, run_id, workflow_id, step_key, \
                kind, text, reason, author, external, access_level, state, pass_run_id, deferrals \
             ) VALUES ( \
                $1, $2, $3, $4, $5, $6, $7, 'suggestion', $8, 'Source reason', $9, $10, $11::smallint, \
                $12, $13, $14 \
             )",
        )
        .bind(self.company.as_uuid())
        .bind(id)
        .bind(dept.as_uuid())
        .bind(desk)
        .bind(run.as_uuid())
        .bind(workflow.map(|w| w.as_uuid()))
        .bind(step_key)
        .bind(text)
        .bind(author)
        .bind(external)
        .bind(access_level.as_i16())
        .bind(state)
        .bind(pass_run.map(|r| r.as_uuid()))
        .bind(deferrals)
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    async fn run_state(&self, run: RunId) -> String {
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(self.company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(self.pool())
            .await
            .unwrap()
    }

    async fn step_output(&self, run: RunId, step_id: &str) -> Option<Value> {
        sqlx::query_scalar(
            "SELECT committed_output FROM workflow_executions \
              WHERE company_id = $1 AND run_id = $2 AND step_id = $3 \
              ORDER BY activation DESC LIMIT 1",
        )
        .bind(self.company.as_uuid())
        .bind(run.as_uuid())
        .bind(step_id)
        .fetch_optional(self.pool())
        .await
        .unwrap()
        .flatten()
    }

    async fn submit_decision_as(
        &self,
        actor: Uuid,
        decision_id: Uuid,
        key: &str,
        choice: &str,
        data: Value,
        feedback: &str,
    ) -> crate::app_error::AppResult<DecisionSubmission> {
        let view = self
            .persistence
            .read_decision(self.company, self.actor(actor), DecisionId(decision_id))
            .await?;
        self.persistence
            .submit_decision(SubmitDecision {
                company: self.company,
                actor: self.actor(actor),
                decision: DecisionId(decision_id),
                command_key: DecisionCommandKey::parse(key).unwrap(),
                expected_revision: view.revision,
                expected_artifact: view.artifact_digest,
                choice: choice.into(),
                feedback: feedback.into(),
                data,
                teach: None,
            })
            .await
    }

    async fn first_claim(&self, run: RunId) -> ClaimedWorkflow {
        let (exec_id, job_id): (Uuid, Uuid) = sqlx::query_as(
            "SELECT exec.id, task.id \
               FROM workflow_executions AS exec \
               JOIN background_tasks AS task \
                 ON task.company_id = exec.company_id \
                AND task.workflow_execution_id = exec.id \
              WHERE exec.company_id = $1 AND exec.run_id = $2 \
              ORDER BY exec.activation DESC LIMIT 1",
        )
        .bind(self.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(self.pool())
        .await
        .unwrap();
        let scope = ActivationRequest {
            company: self.company,
            run,
            execution: ExecutionId::new(exec_id),
            job: WorkflowJobId(job_id),
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(claimed) = self
                .persistence
                .claim_io(
                    scope,
                    WorkflowWorkerId(Uuid::new_v4()),
                    LeasePolicy::new(Duration::from_secs(30)).unwrap(),
                )
                .await
                .unwrap()
            {
                return claimed;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out claiming io execution for run {}",
                run.as_uuid()
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn release_claim(&self, claim: &ClaimedWorkflow) {
        let _ = self
            .persistence
            .release_io(
                claim.fence,
                LeasePolicy::new(Duration::from_secs(30)).unwrap(),
                crate::application::workflow::lease::LeaseReleaseCause::LocalInterruption,
            )
            .await;
    }

    fn decision_notices(&self) -> DecisionNotices {
        use crate::adapters::protocols::email::EmailRenderer;
        use crate::application::transport::ports::TransportRenderers;
        let renderers = Arc::new(
            TransportRenderers::new()
                .register(Arc::new(EmailRenderer::new("agents.test")))
                .unwrap(),
        );
        let composer =
            crate::transport::DeliveryComposer::new(renderers, Arc::new(self.persistence.clone()));
        DecisionNotices::new(composer, "http://localhost:3000", "localhost:3000")
    }

    /// Drive `WorkflowWorker` with the REAL `ProductionHandler` until `run` reaches any state in `states`.
    async fn drive_run_until(&self, run: RunId, states: &[&str]) -> String {
        let notices = self.decision_notices();
        let worker = WorkflowWorker {
            port: &self.persistence,
            handler: self.engine.handler(),
            notices: Some(&notices),
            worker: WorkflowWorkerId(Uuid::new_v4()),
            lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
            poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
            active_jobs: None,
            monitoring: None,
        };
        let wakeup = Notify::new();
        let cancel = CancellationToken::new();
        let mut final_state = String::new();
        tokio::join!(worker.run(&wakeup, &cancel), async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
            loop {
                let s = self.run_state(run).await;
                if states.contains(&s.as_str()) {
                    final_state = s;
                    cancel.cancel();
                    return;
                }
                if matches!(s.as_str(), "succeeded" | "failed" | "cancelled") {
                    let events: Vec<(String, Option<String>)> = sqlx::query_as(
                        "SELECT event_kind, terminal_state FROM workflow_run_events \
                          WHERE company_id = $1 AND run_id = $2 \
                          ORDER BY sequence DESC LIMIT 8",
                    )
                    .bind(self.company.as_uuid())
                    .bind(run.as_uuid())
                    .fetch_all(self.pool())
                    .await
                    .unwrap();
                    let execs: Vec<(String, Option<Value>)> = sqlx::query_as(
                        "SELECT step_id, committed_output FROM workflow_executions \
                          WHERE company_id = $1 AND run_id = $2 \
                          ORDER BY activation DESC LIMIT 8",
                    )
                    .bind(self.company.as_uuid())
                    .bind(run.as_uuid())
                    .fetch_all(self.pool())
                    .await
                    .unwrap();
                    type AttemptRow = (i32, Option<String>, Option<String>, Option<String>);
                    let attempts: Vec<AttemptRow> = sqlx::query_as(
                        "SELECT ta.attempt_number, ta.workflow_failure_class, \
                                    ta.workflow_failure_code, ta.stop_reason \
                               FROM task_attempts AS ta \
                               JOIN background_tasks AS bt ON bt.id = ta.task_id \
                               JOIN workflow_executions AS we ON we.id = bt.workflow_execution_id \
                              WHERE we.company_id = $1 AND we.run_id = $2 \
                              ORDER BY ta.attempt_number",
                    )
                    .bind(self.company.as_uuid())
                    .bind(run.as_uuid())
                    .fetch_all(self.pool())
                    .await
                    .unwrap();
                    cancel.cancel();
                    panic!(
                        "run {} reached unexpected terminal state '{s}' (expected {states:?}); events = {events:?}; execs = {execs:?}; attempts = {attempts:?}",
                        run.as_uuid()
                    );
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for run {} to reach {:?}; current state = {s}",
                    run.as_uuid(),
                    states
                );
                wakeup.notify_one();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        final_state
    }
}

pub(super) async fn register_test_pass(
    db: &sqlx::PgPool,
    company: CompanyId,
    department: DepartmentId,
    (workflow, version, binding): (WorkflowId, VersionId, WorkflowBindingId),
) {
    sqlx::query(
        "UPDATE departments SET learning_pass_workflow_id = $3, learning_pass_version_id = $4, \
                learning_pass_binding_id = $5 WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .bind(workflow.as_uuid())
    .bind(version.as_uuid())
    .bind(binding.as_uuid())
    .execute(db)
    .await
    .unwrap();
}

/// 1. Empty pass: `learning.gather` returns `state = "empty"`, `learning-review` ends immediately
/// with ZERO LLM calls, and `workflow_runs.is_learning_pass == true` with 8-day deadline.
#[tokio::test]
async fn learning_pass_empty_makes_zero_llm_calls() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst_id, _) = f.pass_binding_and_analyst(dept.id).await;

    let llm = scripted_llm(vec![]).await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);

    let run = f.admit_pass(f.owner, dept.id, "pass-empty-1").await;
    let (is_pass, deadline_secs): (bool, f64) = sqlx::query_as(
        "SELECT is_learning_pass, EXTRACT(EPOCH FROM (deadline - created_at))::float8 \
           FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        is_pass,
        "learning-review run must be flagged is_learning_pass"
    );
    assert!(
        deadline_secs > 7.5 * 86400.0,
        "learning-review deadline must exceed 7-day review window, got {deadline_secs}s"
    );

    let state = f.drive_run_until(run, &["succeeded"]).await;
    assert_eq!(state, "succeeded");
    let gather_out = f.step_output(run, "gather").await.unwrap();
    assert_eq!(gather_out["state"], "empty");
    assert!(f.step_output(run, "propose").await.is_none());
    assert_eq!(
        llm.finish().await.unwrap(),
        0,
        "empty pass must make 0 LLM calls"
    );
}

/// 2. Busy pass: when an active pass holds `departments.learning_pass_run_id`, a second pass returns
/// `state = "busy"` without overwriting `learning_pass_run_id` or touching claimed signals.
#[tokio::test]
async fn learning_pass_busy_returns_busy_without_overwriting_active_pass() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Billing", "billing", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "busy-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Always confirm invoice number",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let run1 = f.admit_pass(f.owner, dept.id, "pass-busy-1").await;
    let claim1 = f.first_claim(run1).await;
    let out1 = f.persistence.gather(&claim1).await.unwrap();
    assert_eq!(out1["state"], "ready");
    assert_eq!(out1["signals"].as_array().unwrap().len(), 1);

    let run2 = f.admit_pass(f.owner, dept.id, "pass-busy-2").await;
    let claim2 = f.first_claim(run2).await;
    let out2 = f.persistence.gather(&claim2).await.unwrap();
    assert_eq!(out2["state"], "busy");
    f.release_claim(&claim1).await;
    f.release_claim(&claim2).await;

    let active_ptr: Option<Uuid> = sqlx::query_scalar(
        "SELECT learning_pass_run_id FROM departments WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(active_ptr, Some(run1.as_uuid()));

    let (sig_state, sig_pass): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT state, pass_run_id FROM learning_signals WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(sig)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(sig_state, "claimed");
    assert_eq!(sig_pass, Some(run1.as_uuid()));
}

/// A pass that fails before opening a review returns its claims without charging a deferral.
#[tokio::test]
async fn learning_pass_failed_before_review_keeps_signal_for_the_next_pass() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Ops", "ops", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "defer-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Deferred signal text",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let run1 = f.admit_pass(f.owner, dept.id, "pass-defer-1").await;
    let claim1 = f.first_claim(run1).await;
    assert_eq!(
        f.persistence.gather(&claim1).await.unwrap()["state"],
        "ready"
    );
    f.release_claim(&claim1).await;
    {
        let mut tx = f.pool().begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE workflow_runs \
                SET state = 'failed', finished_at = clock_timestamp(), terminal_execution_id = $3 \
              WHERE company_id = $1 AND id = $2",
        )
        .bind(f.company.as_uuid())
        .bind(run1.as_uuid())
        .bind(claim1.fence.scope.execution.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let run2 = f.admit_pass(f.owner, dept.id, "pass-defer-2").await;
    let claim2 = f.first_claim(run2).await;
    let out2 = f.persistence.gather(&claim2).await.unwrap();
    assert_eq!(out2["state"], "ready");
    assert_eq!(out2["signals"][0]["deferrals"], 0);
    f.release_claim(&claim2).await;
    {
        let mut tx = f.pool().begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE workflow_runs \
                SET state = 'failed', finished_at = clock_timestamp(), terminal_execution_id = $3 \
              WHERE company_id = $1 AND id = $2",
        )
        .bind(f.company.as_uuid())
        .bind(run2.as_uuid())
        .bind(claim2.fence.scope.execution.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let run3 = f.admit_pass(f.owner, dept.id, "pass-defer-3").await;
    let claim3 = f.first_claim(run3).await;
    let out3 = f.persistence.gather(&claim3).await.unwrap();
    assert_eq!(out3["state"], "ready");
    assert_eq!(out3["signals"][0]["deferrals"], 0);
    f.release_claim(&claim3).await;

    let (state, deferrals, handled_set): (String, i16, bool) = sqlx::query_as(
        "SELECT state, deferrals, (handled_at IS NOT NULL) \
           FROM learning_signals WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(sig)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(state, "claimed");
    assert_eq!(deferrals, 0);
    assert!(!handled_set);

    let (dropped_now, dropped_last): (i64, i64) = sqlx::query_as(
        "SELECT learning_cap_signals_dropped, learning_review_signals_dropped \
           FROM departments WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(dropped_now, 0);
    assert_eq!(dropped_last, 0);
}

/// A genuine review expiry and a cancelled review each charge once. A later quiet
/// pass leaves both cumulative counters intact.
#[tokio::test]
async fn learning_pass_review_expiry_and_cancellation_drop_after_two() {
    use crate::application::workflow::{CancelCommand, WorkflowInspection, WorkflowRunTransitions};
    let f = Box::pin(PassFixture::new()).await;
    let dept = f
        .create_dept("Review deferrals", "review-deferrals", None)
        .await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst, _) = f.pass_binding_and_analyst(dept.id).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, source_run) = f
        .create_source_run(dept.id, desk, "review-deferrals-source")
        .await;
    let signal = f
        .insert_signal(
            dept.id,
            desk,
            source_run,
            None,
            None,
            "A reviewable signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let proposal = json!({
        "choice": "propose_changes",
        "data": {
            "changes": [{
                "op": "add",
                "scope": {"kind": "department", "department_id": dept.id.as_uuid()},
                "kind": "rule", "text": "Draft guidance", "level": 0,
                "sources": [signal], "rationale": "Review the proposed rule"
            }],
            "folds": [], "handled": [], "notes": []
        }
    })
    .to_string();
    let llm = scripted_llm(vec![
        LlmTurn::text(proposal.clone()),
        LlmTurn::text(proposal),
    ])
    .await;
    register_scripted_agent_base_url(analyst, &llm.base_url);

    let expired = f.admit_pass(f.owner, dept.id, "review-expiry").await;
    f.drive_run_until(expired, &["waiting"]).await;
    sqlx::query(
        "UPDATE workflow_waits SET created_at=clock_timestamp()-interval '2 hours',
         deadline=clock_timestamp()-interval '1 hour'
         WHERE company_id=$1 AND run_id=$2 AND state='waiting' AND reason='decision'",
    )
    .bind(f.company.as_uuid())
    .bind(expired.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(f.persistence.sweep_waits(16).await.unwrap(), 1);
    f.drive_run_until(expired, &["failed"]).await;

    let cancelled = f.admit_pass(f.owner, dept.id, "review-cancellation").await;
    f.drive_run_until(cancelled, &["waiting"]).await;
    let before: i16 = sqlx::query_scalar("SELECT deferrals FROM learning_signals WHERE id=$1")
        .bind(signal)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(before, 1);
    let head = f
        .persistence
        .head(f.company, cancelled)
        .await
        .unwrap()
        .unwrap();
    f.persistence
        .cancel(CancelCommand {
            company_id: f.company,
            run_id: cancelled,
            actor: f.actor(f.owner),
            command_key: IdempotencyKey::parse("cancel-managed-review").unwrap(),
            expected_revision: head.revision,
        })
        .await
        .unwrap();

    sqlx::query(
        "UPDATE departments SET learning_cap_signals_dropped=3 WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    for key in ["settle-reviewed-signal", "quiet-after-settlement"] {
        let run = f.admit_pass(f.owner, dept.id, key).await;
        f.drive_run_until(run, &["succeeded"]).await;
        let stats = f
            .learning
            .department_overview(f.owner, f.company, dept.id)
            .await
            .unwrap()
            .settings;
        assert_eq!(
            (stats.cap_signals_dropped, stats.review_signals_dropped),
            (3, 1)
        );
    }
    let final_signal: (String, i16, bool) = sqlx::query_as(
        "SELECT state, deferrals, handled_at IS NOT NULL FROM learning_signals WHERE id=$1",
    )
    .bind(signal)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(final_signal, ("dropped".into(), 2, true));
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// 4. Level ceiling: `gather` skips signals & learnings above `read_ceiling`, records
/// `skipped_above_level`, and `apply` refuses `edit`/`retire` targeting an active learning above
/// `read_ceiling` (`learning.level_above_ceiling`) without leaking `current_text`.
#[tokio::test]
async fn learning_pass_level_ceiling_skips_above_level_and_guards_target_above_ceiling() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Finance", "finance", None).await;
    let (mgr_user, mgr_principal) = f.add_member("member", AccessLevel::L2).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: mgr_principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    f.set_dept_mode(mgr_user, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;

    let secret_rule = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "TOP SECRET LEVEL 5 RULE".into(),
                label: None,
                access_level: AccessLevel::L5,
            },
        )
        .await
        .unwrap();

    let (_, src_run) = f.create_source_run(dept.id, desk, "level-src").await;
    let low_sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Level 0 signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let _high_sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Level 5 secret signal",
            false,
            AccessLevel::L5,
            "pending",
            None,
            0,
        )
        .await;

    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {
                "type": "learning.gather",
                "with": {"max_signals": {"literal": 25}},
                "routes": {"success": "apply"}
            },
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "edit",
                        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                        "target": secret_rule.id.as_uuid().to_string(),
                        "kind": "rule",
                        "text": "Attempted overwrite of level 5 rule",
                        "level": 2,
                        "sources": [low_sig.to_string()],
                        "rationale": "Try to read/edit secret rule"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(mgr_user, dept.id, desk, wf_src, mgr_user)
        .await;
    let run = f
        .admit_binding(mgr_user, binding, desk, json!({}), "level-run-1")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;

    let gather_out = f.step_output(run, "gather").await.unwrap();
    assert_eq!(gather_out["state"], "ready");
    assert_eq!(gather_out["skipped_above_level"], 1);
    assert_eq!(gather_out["signals"].as_array().unwrap().len(), 1);
    assert_eq!(gather_out["signals"][0]["id"], low_sig.to_string());
    assert!(
        !gather_out.to_string().contains("TOP SECRET LEVEL 5 RULE"),
        "gather must exclude above-ceiling active learnings"
    );

    let apply_out = f.step_output(run, "apply").await.unwrap();
    assert_eq!(apply_out["applied"].as_array().unwrap().len(), 0);
    assert_eq!(apply_out["needs_review"].as_array().unwrap().len(), 0);
    assert_eq!(
        apply_out["refused"][0]["code"],
        "learning.level_above_ceiling"
    );
    assert!(
        !apply_out.to_string().contains("TOP SECRET LEVEL 5 RULE"),
        "apply must never leak above-ceiling target text into output"
    );
}

/// 5. Auto rules per scope, including step scope across two desks (and sibling department) with
/// different modes.
#[tokio::test]
async fn learning_pass_auto_rules_per_scope_including_step_across_two_desks_different_modes() {
    let f = Box::pin(PassFixture::new()).await;
    let d1 = f.create_dept("Sales", "sales", None).await;
    let d2 = f.create_dept("Legal", "legal", None).await;
    f.set_dept_mode(f.owner, d1.id, LearningMode::Auto).await;
    f.set_dept_mode(f.owner, d2.id, LearningMode::Review).await;

    let desk_auto = f.pass_desk(d1.id).await;
    let desk_review = f
        .create_desk(d1.id, "Sales Review Desk", "sales-rev", false)
        .await;
    f.set_desk_mode(f.owner, desk_review, Some(LearningMode::Review))
        .await;
    let desk_d2 = f.pass_desk(d2.id).await;

    let step_wf = model_step_source("triage");
    let (wf_only_auto, _, _) = f
        .publish_and_bind(f.owner, d1.id, desk_auto, step_wf.clone(), f.owner)
        .await;
    let (wf_shared, wf_shared_ver, _) = f
        .publish_and_bind(f.owner, d1.id, desk_auto, step_wf, f.owner)
        .await;
    let b_d2 = WorkflowBindingId::new(Uuid::new_v4());
    let bt_d2 = BindingTarget {
        company: f.company,
        actor: f.actor(f.owner),
        binding: b_d2,
    };
    let configured_d2 = f
        .engine
        .services()
        .bindings()
        .configure(ConfigureBinding {
            target: bt_d2,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk_d2)),
            version: wf_shared_ver,
            params: json!({}),
            resources: Default::default(),
            run_as: Some(f.actor(f.owner)),
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    f.engine
        .services()
        .bindings()
        .activate(SetBindingActivity {
            target: bt_d2,
            expected: configured_d2.revision,
        })
        .await
        .unwrap();

    let to_edit = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Desk {
                    channel_id: desk_auto,
                },
                kind: LearningKind::Rule,
                text: "Old desk rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let to_retire = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Desk {
                    channel_id: desk_auto,
                },
                kind: LearningKind::Rule,
                text: "Obsolete desk rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();

    let (_, src_run) = f.create_source_run(d1.id, desk_auto, "auto-src").await;
    let s1 = f
        .insert_signal(
            d1.id,
            desk_auto,
            src_run,
            Some(wf_only_auto),
            Some("triage"),
            "Internal signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let s2 = f
        .insert_signal(
            d1.id,
            desk_review,
            src_run,
            Some(wf_shared),
            Some("triage"),
            "Review-bound signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let changes = json!([
        {
            "op": "add",
            "scope": {"kind": "department", "department_id": d1.id.as_uuid().to_string()},
            "kind": "rule",
            "text": "Auto department rule",
            "level": 0,
            "sources": [s1.to_string()],
            "rationale": "dept auto"
        },
        {
            "op": "add",
            "scope": {"kind": "desk", "channel_id": desk_auto.to_string()},
            "kind": "rule",
            "text": "Auto desk rule",
            "level": 0,
            "sources": [s1.to_string()],
            "rationale": "desk auto"
        },
        {
            "op": "add",
            "scope": {"kind": "desk", "channel_id": desk_review.to_string()},
            "kind": "rule",
            "text": "Review desk rule",
            "level": 0,
            "sources": [s2.to_string()],
            "rationale": "desk review"
        },
        {
            "op": "add",
            "scope": {"kind": "step", "workflow_id": wf_only_auto.as_uuid().to_string(), "step_key": "triage"},
            "kind": "rule",
            "text": "Auto step rule",
            "level": 0,
            "sources": [s1.to_string()],
            "rationale": "step all desks auto"
        },
        {
            "op": "add",
            "scope": {"kind": "step", "workflow_id": wf_shared.as_uuid().to_string(), "step_key": "triage"},
            "kind": "rule",
            "text": "Shared step rule must review",
            "level": 0,
            "sources": [s2.to_string()],
            "rationale": "shared with review desk in d2"
        },
        {
            "op": "edit",
            "scope": {"kind": "desk", "channel_id": desk_auto.to_string()},
            "target": to_edit.id.as_uuid().to_string(),
            "kind": "rule",
            "text": "Updated desk rule",
            "level": 0,
            "sources": [s1.to_string()],
            "rationale": "clarify rule"
        },
        {
            "op": "retire",
            "scope": {"kind": "desk", "channel_id": desk_auto.to_string()},
            "target": to_retire.id.as_uuid().to_string(),
            "kind": "rule",
            "sources": [],
            "rationale": "no longer relevant"
        }
    ]);

    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "apply"}},
            "apply": {"type": "learning.apply", "with": {"changes": {"literal": changes}, "handled": {"literal": []}}, "routes": {"success": "$end"}}
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, d1.id, desk_auto, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, desk_auto, json!({}), "auto-scope-run")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;

    let out = f.step_output(run, "apply").await.unwrap();
    assert_eq!(
        out["refused"].as_array().unwrap().len(),
        0,
        "unexpected refusals: {out}"
    );
    assert_eq!(out["applied"].as_array().unwrap().len(), 4, "{out}");
    let review = out["needs_review"].as_array().unwrap();
    assert_eq!(review.len(), 3, "{out}");
    assert!(
        review
            .iter()
            .any(|item| item["op"] == "retire" && item["sources"] == json!([]))
    );

    let source_links: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learning_sources WHERE company_id = $1 AND signal_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(s1)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(source_links, 4);

    let (old_state, old_reason): (String, Option<String>) = sqlx::query_as(
        "SELECT state, retired_reason FROM learnings WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(to_edit.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(old_state, "retired");
    assert_eq!(old_reason.as_deref(), Some("superseded"));
}

/// 6. Outsider items and public desks ALWAYS route to `needs_review` even when department is `auto`,
/// and `needs_review` never embeds raw signal text, `run_id`, or `decision_id`.
#[tokio::test]
async fn learning_pass_outsider_and_public_desk_always_route_to_review() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Support Public", "support-pub", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let own_desk = f.pass_desk(dept.id).await;
    let public_desk = f
        .create_desk(dept.id, "Public Inbox", "public-inbox", true)
        .await;

    let (_, src_run) = f.create_source_run(dept.id, own_desk, "out-src").await;
    let secret_raw = "RAW_SIGNAL_BODY_MUST_NOT_APPEAR_IN_NEEDS_REVIEW";
    let outsider_sig = f
        .insert_signal(
            dept.id,
            own_desk,
            src_run,
            None,
            None,
            secret_raw,
            true,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let internal_sig = f
        .insert_signal(
            dept.id,
            public_desk,
            src_run,
            None,
            None,
            "Internal feedback on public desk",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let changes = json!([
        {
            "op": "add",
            "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
            "kind": "rule",
            "text": "Outsider-derived rule",
            "level": 0,
            "sources": [outsider_sig.to_string()],
            "rationale": "from external thread"
        },
        {
            "op": "add",
            "scope": {"kind": "desk", "channel_id": public_desk.to_string()},
            "kind": "rule",
            "text": "Public desk rule",
            "level": 0,
            "sources": [internal_sig.to_string()],
            "rationale": "for public desk"
        }
    ]);
    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "apply"}},
            "apply": {"type": "learning.apply", "with": {"changes": {"literal": changes}, "handled": {"literal": []}}, "routes": {"success": "$end"}}
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, dept.id, own_desk, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, own_desk, json!({}), "outsider-run")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;

    let out = f.step_output(run, "apply").await.unwrap();
    assert_eq!(out["applied"].as_array().unwrap().len(), 0);
    let review = out["needs_review"].as_array().unwrap();
    assert_eq!(review.len(), 2);
    assert_eq!(review[0]["external"], true);
    assert_eq!(
        review[1]["external"], true,
        "the pass also read an outsider signal"
    );
    let serialized = serde_json::to_string(review).unwrap();
    assert!(
        !serialized.contains(secret_raw),
        "needs_review must never embed raw signal text"
    );
    assert!(
        !serialized.contains(&src_run.as_uuid().to_string()),
        "needs_review must never embed run_id"
    );
}

/// 7. Full `learning-review` pass through `scripted_llm` + `decision.human` + `LearningReviewView`
/// + `apply_review` (reads DB decision, applies approved item with `origin = 'reviewed'`, rejects
/// forged/duplicated items, enforces caps and submitter clearance, and `reject` closes cleanly).
#[tokio::test]
async fn learning_pass_reviewed_apply_reads_db_refuses_forged_and_duplicate_enforces_caps_and_clearance()
 {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Customer Care", "care", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst_id, _) = f.pass_binding_and_analyst(dept.id).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "rev-src").await;

    // 7a. Full end-to-end `learning-review` run with scripted LLM -> park review -> approve -> apply_review.
    let sig1 = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Always link status page on outage",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let proposal_turn = json!({
        "choice": "propose_changes",
        "data": {
            "changes": [{
                "op": "add",
                "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                "kind": "rule",
                "text": "Include status page link during outages.",
                "level": 0,
                "sources": [sig1.to_string()],
                "rationale": "Recurring outage feedback"
            }],
            "folds": [],
            "handled": [],
            "notes": ["Consider adding an outage playbook workflow."]
        }
    });
    let llm = scripted_llm(vec![LlmTurn::text(proposal_turn.to_string())]).await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);

    let pass_run = f.admit_pass(f.owner, dept.id, "pass-review-e2e").await;
    let state = f.drive_run_until(pass_run, &["waiting"]).await;
    assert_eq!(state, "waiting");
    assert_eq!(llm.finish().await.unwrap(), 1);

    let decision_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(pass_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let view = f
        .persistence
        .read_decision(f.company, f.actor(f.owner), DecisionId(decision_id))
        .await
        .unwrap();
    assert!(
        view.teach_options.is_none(),
        "learning-review decision must suppress teach_options (self-capture exclusion)"
    );
    let lr_view = f
        .engine
        .services()
        .learning_review(f.company, f.actor(f.owner), DecisionId(decision_id))
        .await
        .unwrap()
        .expect("learning review view");
    assert_eq!(lr_view.items.len(), 1);
    assert_eq!(lr_view.notes.len(), 1);
    let html = workflow_decision_page(&view, None, Some(&lr_view));
    assert!(html.contains("data-learning-review-form=\"1\""));
    assert!(html.contains("Include status page link during outages."));
    assert!(!html.contains("<pre class=\"overflow-x-auto"));

    let approved_item = json!({
        "keep": true,
        "op": "add",
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "kind": "rule",
        "text": "Include status page link during outages.",
        "level": 0,
        "sources": [sig1.to_string()],
        "rationale": "Recurring outage feedback"
    });
    let res = f
        .submit_decision_as(
            f.owner,
            decision_id,
            "approve-pass-1",
            "approve",
            json!({"items": [approved_item], "folds": []}),
            "Looks good — this feedback must NOT self-capture.",
        )
        .await
        .unwrap();
    assert_eq!(res.disposition, DecisionDisposition::Applied);

    let done = f.drive_run_until(pass_run, &["succeeded"]).await;
    assert_eq!(done, "succeeded");
    let apply_out = f.step_output(pass_run, "apply_review").await.unwrap();
    assert_eq!(apply_out["applied"].as_array().unwrap().len(), 1);

    let (origin, dec_ref): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT origin, decision_id FROM learnings \
          WHERE company_id = $1 AND text = 'Include status page link during outages.'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(origin, "reviewed");
    assert_eq!(dec_ref, Some(decision_id));

    let self_captured: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learning_signals WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(pass_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        self_captured, 0,
        "learning-pass decision feedback must never self-capture"
    );

    // 7b. Reject path: a rejected change leaves its source available to the next pass.
    let sig_rej = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "One-off exception",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let proposal_rej = json!({
        "choice": "propose_changes",
        "data": {
            "changes": [{
                "op": "add",
                "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                "kind": "rule",
                "text": "Do not add this rejected rule.",
                "level": 0,
                "sources": [sig_rej.to_string()],
                "rationale": "maybe"
            }],
            "folds": [],
            "handled": [],
            "notes": []
        }
    });
    let llm_rej = scripted_llm(vec![LlmTurn::text(proposal_rej.to_string())]).await;
    register_scripted_agent_base_url(analyst_id, &llm_rej.base_url);
    let rej_run = f.admit_pass(f.owner, dept.id, "pass-reject-e2e").await;
    f.drive_run_until(rej_run, &["waiting"]).await;
    assert_eq!(llm_rej.finish().await.unwrap(), 1);
    let rej_dec_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(rej_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.submit_decision_as(
        f.owner,
        rej_dec_id,
        "reject-pass-1",
        "reject",
        json!({"items": [], "folds": []}),
        "",
    )
    .await
    .unwrap();
    f.drive_run_until(rej_run, &["succeeded"]).await;
    let rej_sig_state: String =
        sqlx::query_scalar("SELECT state FROM learning_signals WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(sig_rej)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(rej_sig_state, "claimed");

    // 7c. Forged change, duplicate change (multiset), and clearance guard in reviewed `learning.apply`.
    let (low_mgr, low_mgr_p) = f.add_member("member", AccessLevel::L1).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: low_mgr_p,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let sig_forge = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Signal at level 1",
            false,
            AccessLevel::L1,
            "pending",
            None,
            0,
        )
        .await;
    let item_ok = json!({
        "op": "add",
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "kind": "rule",
        "text": "Approved once",
        "level": 1,
        "sources": [sig_forge.to_string()],
        "rationale": "r"
    });
    let item_forged = json!({
        "op": "add",
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "kind": "rule",
        "text": "FORGED BY WORKFLOW TEMPLATE",
        "level": 1,
        "sources": [sig_forge.to_string()],
        "rationale": "r"
    });
    let item_above_clearance = json!({
        "op": "add",
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "kind": "rule",
        "text": "Level 5 exceeds submitter level 1",
        "level": 5,
        "sources": [sig_forge.to_string()],
        "rationale": "r"
    });
    let tamper_wf = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "review"}},
            "review": {
                "type": "decision.human",
                "with": {
                    "proposal": {"literal": {"kind": "learning_review"}},
                    "reviewers": {"literal": [{"kind": "principal", "id": low_mgr_p.as_uuid().to_string()}]},
                    "deadline": {"ref": "/steps/gather/output/review_deadline"},
                    "data_schema": {"literal": {"type": "object", "properties": {"items": {"type": "array"}}, "required": ["items"]}},
                    "feedback_required": {"literal": []}
                },
                "routes": {"choices": {"approve": "apply_review", "reject": "$end"}}
            },
            "apply_review": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [item_ok, item_ok, item_forged, item_above_clearance]},
                    "handled": {"literal": []},
                    "approval_step": {"literal": "review"}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, tamper_b) = f
        .publish_test_pass(f.owner, dept.id, desk, tamper_wf, f.owner)
        .await;
    let tamper_run = f
        .admit_binding(f.owner, tamper_b, desk, json!({}), "tamper-run")
        .await;
    f.drive_run_until(tamper_run, &["waiting"]).await;
    let tamper_dec: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(tamper_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.submit_decision_as(
        low_mgr,
        tamper_dec,
        "tamper-approve",
        "approve",
        json!({"items": [item_ok, item_above_clearance]}),
        "",
    )
    .await
    .unwrap();
    f.drive_run_until(tamper_run, &["succeeded"]).await;
    let tamper_out = f.step_output(tamper_run, "apply_review").await.unwrap();
    assert_eq!(
        tamper_out["applied"].as_array().unwrap().len(),
        1,
        "only 1st copy of item_ok applies: {tamper_out}"
    );
    let refused_codes: Vec<&str> = tamper_out["refused"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["code"].as_str())
        .collect();
    assert_eq!(
        refused_codes,
        vec![
            "learning.unapproved_change",
            "learning.unapproved_change",
            "learning.not_authorized"
        ],
        "expected dup refused, forged refused, above-clearance refused: {tamper_out}"
    );

    // 7d. Reviewed cap enforcement: fill remaining slots to 12, then 13th approved add is refused `learning.cap_reached`.
    let active_now: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learnings \
          WHERE company_id = $1 AND department_id = $2 AND state = 'active'",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    for i in active_now..(limits::MAX_DEPARTMENT_RULES as i64) {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Filler rule #{i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    let sig_cap = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "13th rule signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let item_13 = json!({
        "op": "add",
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "kind": "rule",
        "text": "Thirteenth rule exceeds cap",
        "level": 0,
        "sources": [sig_cap.to_string()],
        "rationale": "over cap"
    });
    let cap_wf = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "review"}},
            "review": {
                "type": "decision.human",
                "with": {
                    "proposal": {"literal": {"kind": "learning_review"}},
                    "reviewers": {"literal": [{"kind": "principal", "id": f.owner_principal.as_uuid().to_string()}]},
                    "deadline": {"ref": "/steps/gather/output/review_deadline"},
                    "data_schema": {"literal": {"type": "object", "properties": {"items": {"type": "array"}}, "required": ["items"]}},
                    "feedback_required": {"literal": []}
                },
                "routes": {"choices": {"approve": "apply_review", "reject": "$end"}}
            },
            "apply_review": {
                "type": "learning.apply",
                "with": {
                    "changes": {"ref": "/steps/review/output/data/items"},
                    "handled": {"literal": []},
                    "approval_step": {"literal": "review"}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, cap_b) = f
        .publish_test_pass(f.owner, dept.id, desk, cap_wf, f.owner)
        .await;
    let cap_run = f
        .admit_binding(f.owner, cap_b, desk, json!({}), "cap-review-run")
        .await;
    f.drive_run_until(cap_run, &["waiting"]).await;
    let cap_dec: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(cap_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.submit_decision_as(
        f.owner,
        cap_dec,
        "cap-approve",
        "approve",
        json!({"items": [item_13]}),
        "",
    )
    .await
    .unwrap();
    f.drive_run_until(cap_run, &["succeeded"]).await;
    let cap_out = f.step_output(cap_run, "apply_review").await.unwrap();
    assert_eq!(cap_out["applied"].as_array().unwrap().len(), 0);
    assert_eq!(cap_out["refused"][0]["code"], "learning.cap_reached");
}

/// 8. `move_up` creates a `suggestion` signal in the parent department authored by `system` with
/// rationale trimmed to 500 chars and never writes parent learnings directly.
#[tokio::test]
async fn learning_pass_move_up_creates_parent_suggestion_with_trimmed_rationale() {
    let f = Box::pin(PassFixture::new()).await;
    let parent = f.create_dept("Division", "division", None).await;
    let child = f.create_dept("Subteam", "subteam", Some(parent.id)).await;
    f.set_dept_mode(f.owner, child.id, LearningMode::Auto).await;
    let child_desk = f.pass_desk(child.id).await;
    let (_, src_run) = f
        .create_source_run(child.id, child_desk, "moveup-src")
        .await;
    let sig = f
        .insert_signal(
            child.id,
            child_desk,
            src_run,
            None,
            None,
            "Applies across whole division",
            false,
            AccessLevel::L1,
            "pending",
            None,
            0,
        )
        .await;
    let long_rationale = format!("  {}  ", "R".repeat(650));
    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "apply"}},
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "move_up",
                        "scope": {"kind": "department", "department_id": child.id.as_uuid().to_string()},
                        "kind": "rule",
                        "text": "Division-wide escalation SLA is 2 hours.",
                        "level": 1,
                        "sources": [sig.to_string()],
                        "rationale": long_rationale
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, child.id, child_desk, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, child_desk, json!({}), "moveup-run")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;

    let out = f.step_output(run, "apply").await.unwrap();
    assert_eq!(out["applied"].as_array().unwrap().len(), 1, "{out}");

    let parent_learnings: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learnings WHERE company_id = $1 AND department_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(parent.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(parent_learnings, 0);

    let (kind, text, reason, author_type, level): (String, String, Option<String>, String, i16) =
        sqlx::query_as(
            "SELECT kind, text, reason, author->>'actor_type', access_level::smallint \
               FROM learning_signals \
              WHERE company_id = $1 AND department_id = $2 AND state = 'pending'",
        )
        .bind(f.company.as_uuid())
        .bind(parent.id.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(kind, "suggestion");
    assert_eq!(text, "Division-wide escalation SLA is 2 hours.");
    assert_eq!(author_type, "system");
    assert_eq!(level, 1);
    let reason = reason.unwrap();
    assert!(!reason.is_empty() && reason.chars().count() <= 500);
}

/// 9. Shared source signal across an auto-applied item AND a `needs_review` item stays `claimed`
/// after `apply_auto` (even if also listed in `inputs.handled`), and only becomes `handled` once
/// review settles (`FBL-P03-R1` #5).
#[tokio::test]
async fn learning_pass_shared_source_across_auto_and_review_stays_claimed_for_review() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Shared Src Dept", "shared-src", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk_auto = f.pass_desk(dept.id).await;
    let desk_review = f
        .create_desk(dept.id, "Review Desk", "shared-rev", false)
        .await;
    f.set_desk_mode(f.owner, desk_review, Some(LearningMode::Review))
        .await;
    let (_, src_run) = f.create_source_run(dept.id, desk_auto, "shared-src").await;
    let shared_sig = f
        .insert_signal(
            dept.id,
            desk_auto,
            src_run,
            None,
            None,
            "Applies to both desks",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "apply_auto"}},
            "apply_auto": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [
                        {
                            "op": "add",
                            "scope": {"kind": "desk", "channel_id": desk_auto.to_string()},
                            "kind": "rule",
                            "text": "Auto side rule",
                            "level": 0,
                            "sources": [shared_sig.to_string()],
                            "rationale": "auto desk"
                        },
                        {
                            "op": "add",
                            "scope": {"kind": "desk", "channel_id": desk_review.to_string()},
                            "kind": "rule",
                            "text": "Review side rule",
                            "level": 0,
                            "sources": [shared_sig.to_string()],
                            "rationale": "review desk"
                        }
                    ]},
                    "handled": {"literal": [shared_sig.to_string()]}
                },
                "routes": {"success": "review"}
            },
            "review": {
                "type": "decision.human",
                "with": {
                    "proposal": {"literal": {"kind": "learning_review"}},
                    "reviewers": {"literal": [{"kind": "principal", "id": f.owner_principal.as_uuid().to_string()}]},
                    "deadline": {"ref": "/steps/gather/output/review_deadline"},
                    "data_schema": {"literal": {"type": "object", "properties": {"items": {"type": "array"}}, "required": ["items"]}},
                    "feedback_required": {"literal": []}
                },
                "routes": {"choices": {"approve": "apply_review", "reject": "$end"}}
            },
            "apply_review": {
                "type": "learning.apply",
                "with": {
                    "changes": {"ref": "/steps/review/output/data/items"},
                    "handled": {"ref": "/steps/apply_auto/output/needs_review_signal_ids"},
                    "approval_step": {"literal": "review"}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, dept.id, desk_auto, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, desk_auto, json!({}), "shared-src-run")
        .await;
    f.drive_run_until(run, &["waiting"]).await;

    let mid_state: String =
        sqlx::query_scalar("SELECT state FROM learning_signals WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(shared_sig)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(
        mid_state, "claimed",
        "shared signal must remain claimed until review settles"
    );

    let dec_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.submit_decision_as(
        f.owner,
        dec_id,
        "shared-approve",
        "approve",
        json!({"items": [{
            "op": "add",
            "scope": {"kind": "desk", "channel_id": desk_review.to_string()},
            "kind": "rule",
            "text": "Review side rule",
            "level": 0,
            "sources": [shared_sig.to_string()],
            "rationale": "review desk"
        }]}),
        "",
    )
    .await
    .unwrap();
    f.drive_run_until(run, &["succeeded"]).await;

    let end_state: String =
        sqlx::query_scalar("SELECT state FROM learning_signals WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(shared_sig)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(end_state, "handled");
}

/// 10. Self-capture exclusion on learning-pass run failure (`FBL-P03-R1` #4).
#[tokio::test]
async fn learning_pass_excludes_own_failures_from_signal_capture() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("SelfExcl", "self-excl", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let (_, analyst_id, _) = f.pass_binding_and_analyst(dept.id).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "self-excl-src").await;
    let _sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Trigger pass failure",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let llm = scripted_llm(vec![
        LlmTurn::text("not-json-1"),
        LlmTurn::text("not-json-2"),
        LlmTurn::text("not-json-3"),
    ])
    .await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);
    let pass_run = f.admit_pass(f.owner, dept.id, "pass-fail-excl").await;
    let final_state = f.drive_run_until(pass_run, &["failed"]).await;
    assert_eq!(final_state, "failed");

    let captured: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learning_signals WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(pass_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        captured, 0,
        "failed learning-pass run must never capture a run_failure signal"
    );
}

/// 11. Retention guards (`FBL-P03-R1` #3) & source-run cascade deletion (`FBL-N003`).
#[tokio::test]
async fn learning_pass_retention_preserves_source_snapshot_and_cascades_live_signal() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Retention", "retention", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "ret-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Signal for automatic learning",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "apply"}},
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "add",
                        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                        "kind": "rule",
                        "text": "Retained automatic rule",
                        "level": 0,
                        "sources": [sig.to_string()],
                        "rationale": "r"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, dept.id, desk, wf_src, f.owner)
        .await;
    let pass_run = f
        .admit_binding(f.owner, binding, desk, json!({}), "ret-pass-run")
        .await;
    f.drive_run_until(pass_run, &["succeeded"]).await;

    let old = Utc::now() - chrono::Duration::days(100);
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET finished_at = $3 WHERE company_id = $1 AND id = ANY($2)")
        .bind(f.company.as_uuid())
        .bind(vec![pass_run.as_uuid(), src_run.as_uuid()])
        .bind(old)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let claimed = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "A still-claimed signal",
            false,
            AccessLevel::PUBLIC,
            "claimed",
            Some(pass_run),
            0,
        )
        .await;
    let observed = f.persistence.observe_retention().await.unwrap();
    assert_eq!(observed.protected_roots, 1, "{observed:?}");
    assert_eq!(
        observed
            .oldest_eligible_finished_at
            .unwrap()
            .timestamp_micros(),
        old.timestamp_micros()
    );

    let protected = f
        .persistence
        .retire_tree(RetentionRoot {
            finished_at: old,
            company: f.company,
            run: pass_run,
        })
        .await
        .unwrap();
    assert!(protected.is_none(), "a live claim still protects the pass");
    sqlx::query(
        "UPDATE learning_signals SET state = 'pending', pass_run_id = NULL WHERE company_id = $1 AND id = $2",
    ).bind(f.company.as_uuid()).bind(claimed).execute(f.pool()).await.unwrap();
    sqlx::query("UPDATE learning_signals SET handled_at = $3 WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(sig)
        .bind(old)
        .execute(f.pool())
        .await
        .unwrap();
    assert!(f.persistence.sweep_learning_signals(100).await.unwrap() >= 1);
    let retired_pass = f
        .persistence
        .retire_tree(RetentionRoot {
            finished_at: old,
            company: f.company,
            run: pass_run,
        })
        .await
        .unwrap();
    assert!(
        retired_pass.is_some(),
        "historical learning provenance must permit pass retirement"
    );

    let retired_src = f
        .persistence
        .retire_tree(RetentionRoot {
            finished_at: old,
            company: f.company,
            run: src_run,
        })
        .await
        .unwrap();
    assert!(retired_src.is_some(), "source run should retire cleanly");
    let observed = f.persistence.observe_retention().await.unwrap();
    assert_eq!(observed.protected_roots, 0, "{observed:?}");
    assert_eq!(observed.oldest_eligible_finished_at, None);

    let claim_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM learning_signals WHERE company_id = $1 AND id = $2)",
    )
    .bind(f.company.as_uuid())
    .bind(claimed)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        !claim_exists,
        "deleting source run must cascade-delete its learning_signals"
    );

    let learning_still_active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM learnings WHERE company_id = $1 AND text = 'Retained automatic rule' AND state = 'active')",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let view = f
        .learning
        .department_overview(f.owner, f.company, dept.id)
        .await
        .unwrap();
    let learning = view
        .active
        .iter()
        .find(|row| row.text.as_deref() == Some("Retained automatic rule"))
        .unwrap();
    assert!(matches!(learning.sources.as_slice(), [
        crate::entities::learning::LearningSourceView::Visible { signal_id, channel_id, .. }
    ] if *signal_id == sig && *channel_id == desk));

    assert!(learning_still_active);
}

/// 12. Pass interval validation (`1h`/`6h`/`24h` only, `2h` refused `learning.interval_unsupported`),
/// authority (non-manager -> 404), `next_run_at` moves without touching in-progress pass, disable
/// pauses schedule without cancelling in-progress pass, generic schedules API refuses edit/delete/toggle,
/// and generic schedules page renders read-only `?tab=learning` link with no edit form.
#[tokio::test]
async fn learning_pass_interval_validation_authority_next_run_at_and_generic_schedules_protection()
{
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Sched Dept", "sched-dept", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst_id, schedule_id) = f.pass_binding_and_analyst(dept.id).await;
    let desk = f.pass_desk(dept.id).await;

    let slug: String =
        sqlx::query_scalar("SELECT slug::text FROM agents WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(analyst_id)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(slug, LEARNING_ANALYST_SLUG);

    let bad = f
        .learning
        .configure_pass(
            f.owner,
            f.company,
            dept.id,
            ConfigureLearningPass {
                interval_seconds: Some(7200),
                analyst_agent_id: None,
            },
        )
        .await;
    assert!(
        matches!(&bad, Err(AppError::BadRequest(msg)) if msg.contains(INTERVAL_UNSUPPORTED_CODE)),
        "expected learning.interval_unsupported, got {bad:?}"
    );

    let (plain_member, _) = f.add_member("member", AccessLevel::PUBLIC).await;
    let unauth = f
        .learning
        .configure_pass(
            plain_member,
            f.company,
            dept.id,
            ConfigureLearningPass {
                interval_seconds: Some(21600),
                analyst_agent_id: None,
            },
        )
        .await;
    assert!(
        matches!(unauth, Err(AppError::NotFound(_))),
        "got {unauth:?}"
    );

    let active_pass = f.admit_pass(f.owner, dept.id, "pass-in-flight").await;
    let active_claim = f.first_claim(active_pass).await;
    let before_next: Option<chrono::DateTime<Utc>> = sqlx::query_scalar(
        "SELECT next_run_at FROM channel_schedules WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(schedule_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let updated = f
        .learning
        .configure_pass(
            f.owner,
            f.company,
            dept.id,
            ConfigureLearningPass {
                interval_seconds: Some(86400),
                analyst_agent_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        updated.pass_config.as_ref().unwrap().interval_seconds,
        Some(86400)
    );
    let after_next: Option<chrono::DateTime<Utc>> = sqlx::query_scalar(
        "SELECT next_run_at FROM channel_schedules WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(schedule_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(after_next.unwrap() > before_next.unwrap() + chrono::Duration::hours(20));
    assert_eq!(f.run_state(active_pass).await, "running");

    // Generic SchedulePersistence refuses update/delete/set_enabled on pass schedule.
    let upd_err = SchedulePersistence::update(
        &f.persistence,
        f.actor(f.owner),
        f.company,
        schedule_id,
        desk,
        ScheduleWrite {
            name: "Hijack".into(),
            binding_id: Uuid::new_v4(),
            schedule_type: ScheduleType::Interval,
            interval_seconds: Some(3600),
            scheduled_at: None,
            timezone: ScheduleTimezone::utc(),
            enabled: true,
        },
    )
    .await;
    assert!(
        matches!(&upd_err, Err(AppError::BadRequest(m)) if m.contains("learning.schedule_managed_by_department")),
        "expected managed refusal, got {upd_err:?}"
    );
    assert!(matches!(
        SchedulePersistence::set_enabled(&f.persistence, f.actor(f.owner), f.company, schedule_id, false).await,
        Err(AppError::BadRequest(m)) if m.contains("learning.schedule_managed_by_department")
    ));
    assert!(matches!(
        SchedulePersistence::delete(&f.persistence, f.actor(f.owner), f.company, schedule_id).await,
        Err(AppError::BadRequest(m)) if m.contains("learning.schedule_managed_by_department")
    ));

    // Schedules UI lists the schedule with `?tab=learning` link and NO Edit/Pause/Delete buttons;
    // form pane renders read-only redirect notice with no `<form>`.
    let sched = SchedulePersistence::get(&f.persistence, f.company, schedule_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sched.learning_department_id, Some(dept.id.as_uuid()));
    let expected_href = format!(
        "/ui/departments/{}?company_id={}&amp;tab=learning",
        dept.id.as_uuid(),
        f.company.as_uuid()
    );
    let runs_html = schedule_runs_column_fragment(&ScheduleRunsColumnProps {
        company_id: f.company.as_uuid(),
        schedule: &sched,
        channel: None,
        runs: &[],
        page: 1,
        has_next: false,
        sandbox_control: false,
    });
    assert!(
        runs_html.contains(&expected_href),
        "missing learning tab link: {runs_html}"
    );
    assert!(runs_html.contains("Manage in Department Learning"));
    assert!(!runs_html.contains(&format!("/ui/schedules/{schedule_id}/edit")));
    assert!(!runs_html.contains(&format!("/ui/schedules/{schedule_id}/toggle")));

    let edit_html = schedule_form_pane(&ScheduleFormPaneProps {
        company_id: f.company.as_uuid(),
        channels: &[],
        schedule: Some(&sched),
        bindings: &[],
        error: None,
    });
    assert!(edit_html.contains(&expected_href));
    assert!(!edit_html.contains("<form"));

    // Turning department learning off pauses schedule without cancelling in-progress pass!
    f.set_dept_mode(f.owner, dept.id, LearningMode::Off).await;
    let sched_off = SchedulePersistence::get(&f.persistence, f.company, schedule_id)
        .await
        .unwrap()
        .unwrap();
    assert!(!sched_off.enabled);
    assert_eq!(f.run_state(active_pass).await, "running");
    f.release_claim(&active_claim).await;
}

/// 13. Idempotent replay of BOTH `learning.gather` and `learning.apply` via `learning_step_receipts`.
#[tokio::test]
async fn learning_pass_idempotent_replay_of_gather_and_apply() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Replay", "replay", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "replay-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Replay signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let pass_run = f.admit_pass(f.owner, dept.id, "replay-gather-run").await;
    let gather_claim = f.first_claim(pass_run).await;
    let g1 = f.persistence.gather(&gather_claim).await.unwrap();
    let g2 = f.persistence.gather(&gather_claim).await.unwrap();
    assert_eq!(g1["state"], "ready");
    assert_eq!(g1, g2, "replayed gather must return exact receipt output");
    f.release_claim(&gather_claim).await;

    let apply_wf = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "apply",
        "steps": {
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "add",
                        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                        "kind": "rule",
                        "text": "Idempotent rule",
                        "level": 0,
                        "sources": [sig.to_string()],
                        "rationale": "once only"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, b_apply) = f
        .publish_test_pass(f.owner, dept.id, desk, apply_wf, f.owner)
        .await;
    let apply_run = f
        .admit_binding(f.owner, b_apply, desk, json!({}), "replay-apply-run")
        .await;
    sqlx::query(
        "UPDATE learning_signals SET state = 'claimed', pass_run_id = $3 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(sig)
    .bind(apply_run.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let apply_claim = f.first_claim(apply_run).await;
    let a1 = f.persistence.apply(&apply_claim).await.unwrap();
    let a2 = f.persistence.apply(&apply_claim).await.unwrap();
    assert_eq!(a1["applied"].as_array().unwrap().len(), 1);
    assert_eq!(a1, a2, "replayed apply must return exact receipt output");
    f.release_claim(&apply_claim).await;

    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learnings WHERE company_id = $1 AND text = 'Idempotent rule'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(count, 1);
}

fn model_step_source(step: &str) -> Value {
    json!({
        "format_version": 1,
        "workflow_id": Uuid::nil(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": true,
        "resources": [],
        "entry": step,
        "steps": {
            (step): {
                "type": "ai.classify",
                "with": {
                    "agent": {"literal": LEARNING_ANALYST_SLUG},
                    "context": {"ref": "/input"},
                    "output_schema": {"literal": {"type": "string", "enum": ["billing"]}}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 65536}
    })
}

/// Large signals and capped learning layers must fit the review workflow's byte and node limits.
#[tokio::test]
async fn learning_pass_gather_worst_case_budget_stays_within_workflow_context_limits() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Budget", "budget", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (src_wf, _, src_binding) = f
        .publish_and_bind(
            f.owner,
            dept.id,
            desk,
            model_step_source("classify"),
            f.owner,
        )
        .await;

    let max_rule_text = "A".repeat(limits::MAX_LEARNING_TEXT_BYTES);
    for i in 0..limits::MAX_DEPARTMENT_RULES {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("{i:02}:{}", &max_rule_text[3..]),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    for i in 0..limits::MAX_DESK_RULES {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk { channel_id: desk },
                    kind: LearningKind::Rule,
                    text: format!("{i:02}:{}", &max_rule_text[3..]),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    for i in 0..limits::MAX_STEP_RULES {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: src_wf,
                        step_key: "classify".into(),
                    },
                    kind: LearningKind::Rule,
                    text: format!("{i:02}:{}", &max_rule_text[3..]),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    for i in 0..limits::MAX_STEP_EXAMPLES {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: src_wf,
                        step_key: "classify".into(),
                    },
                    kind: LearningKind::Example,
                    text: format!("{i:02}:{}", &max_rule_text[3..]),
                    label: Some("billing".into()),
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    let big_signal = "é".repeat(1500);
    let sys_author = serde_json::to_value(LearningSignalAuthor::system()).unwrap();
    for idx in 0..limits::MAX_GATHER_SIGNALS {
        let r = f
            .admit_binding(
                f.owner,
                src_binding,
                desk,
                json!({}),
                &format!("budget-sig-run-{idx}"),
            )
            .await;
        sqlx::query(
            "INSERT INTO learning_signals ( \
                company_id, id, department_id, channel_id, run_id, workflow_id, step_key, \
                kind, text, author, external, access_level, state \
             ) VALUES ( \
                $1, gen_random_uuid(), $2, $3, $4, $5, 'classify', 'run_failure', $6, $7, \
                false, 0::smallint, 'pending' \
             )",
        )
        .bind(f.company.as_uuid())
        .bind(dept.id.as_uuid())
        .bind(desk)
        .bind(r.as_uuid())
        .bind(src_wf.as_uuid())
        .bind(&big_signal)
        .bind(&sys_author)
        .execute(f.pool())
        .await
        .unwrap();
    }

    let pass_run = f.admit_pass(f.owner, dept.id, "budget-pass").await;
    let claim = f.first_claim(pass_run).await;
    let out = f.persistence.gather(&claim).await.unwrap();
    f.release_claim(&claim).await;
    assert_eq!(out["state"], "ready");
    let signals = out["signals"].as_array().unwrap();
    assert_eq!(signals.len(), limits::MAX_GATHER_SIGNALS);
    for s in signals {
        assert!(
            s["text"].as_str().unwrap().len() <= limits::MAX_GATHER_SIGNAL_TEXT_BYTES,
            "signal text must be bounded to 2048 UTF-8 bytes"
        );
    }
    let bytes = serde_json::to_vec(&out).unwrap().len();
    assert!(
        bytes < 524_288 / 2,
        "worst-case gather output ({bytes} bytes) must fit comfortably inside 512 KiB workflow context"
    );
    fn count_nodes(v: &Value) -> usize {
        match v {
            Value::Array(arr) => 1 + arr.iter().map(count_nodes).sum::<usize>(),
            Value::Object(map) => 1 + map.values().map(count_nodes).sum::<usize>(),
            _ => 1,
        }
    }
    let nodes = count_nodes(&out);
    assert!(
        nodes < ContextLimits::default().work_nodes,
        "worst-case gather output ({nodes} JSON nodes) must stay below ContextLimits::work_nodes"
    );
}

/// 15. Authority revocations (`run_as` lost management -> review; reviewer lost management -> refused).
#[tokio::test]
async fn learning_pass_authority_revocations_run_as_and_reviewer() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Revoke", "revoke", None).await;
    let (mgr, mgr_p) = f.add_member("member", AccessLevel::L2).await;
    f.departments
        .add_member(f.owner, f.company.as_uuid(), dept.id, mgr_p)
        .await
        .unwrap();
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: mgr_p,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    f.set_dept_mode(mgr, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "revoke-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Auth test signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type": "learning.gather", "with": {"max_signals": {"literal": 25}}, "routes": {"success": "apply_auto"}},
            "apply_auto": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "add",
                        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                        "kind": "rule",
                        "text": "Auth-checked rule",
                        "level": 0,
                        "sources": [sig.to_string()],
                        "rationale": "r"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "review"}
            },
            "review": {
                "type": "decision.human",
                "with": {
                    "proposal": {"literal": {"kind": "learning_review"}},
                    "reviewers": {"literal": [{"kind": "principal", "id": mgr_p.as_uuid().to_string()}]},
                    "deadline": {"ref": "/steps/gather/output/review_deadline"},
                    "data_schema": {"literal": {"type": "object", "properties": {"items": {"type": "array"}}, "required": ["items"]}},
                    "feedback_required": {"literal": []}
                },
                "routes": {"choices": {"approve": "apply_review", "reject": "$end"}}
            },
            "apply_review": {
                "type": "learning.apply",
                "with": {
                    "changes": {"ref": "/steps/review/output/data/items"},
                    "handled": {"literal": []},
                    "approval_step": {"literal": "review"}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f.publish_test_pass(mgr, dept.id, desk, wf_src, mgr).await;
    let run = f
        .admit_binding(mgr, binding, desk, json!({}), "revoke-run")
        .await;

    // Revoke `mgr`'s Lead role BEFORE `apply_auto` executes!
    sqlx::query(
        "DELETE FROM department_roles \
          WHERE company_id = $1 AND department_id = $2 AND principal_id = $3",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .bind(mgr_p.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();

    f.drive_run_until(run, &["waiting"]).await;
    let auto_out = f.step_output(run, "apply_auto").await.unwrap();
    assert_eq!(
        auto_out["applied"].as_array().unwrap().len(),
        0,
        "revoked run_as must NOT auto-apply"
    );
    assert_eq!(auto_out["needs_review"].as_array().unwrap().len(), 1);

    let dec_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.submit_decision_as(
        mgr,
        dec_id,
        "revoke-approve",
        "approve",
        json!({"items": [{
            "op": "add",
            "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
            "kind": "rule",
            "text": "Auth-checked rule",
            "level": 0,
            "sources": [sig.to_string()],
            "rationale": "r"
        }]}),
        "",
    )
    .await
    .unwrap();
    f.drive_run_until(run, &["succeeded"]).await;
    let rev_out = f.step_output(run, "apply_review").await.unwrap();
    assert_eq!(rev_out["applied"].as_array().unwrap().len(), 0);
    assert_eq!(rev_out["refused"][0]["code"], "learning.not_authorized");
}

// ================================================================================================
// Batch C — 7 Real Concurrent Race Tests (tokio Barrier + independent tasks on PostgreSQL)
// ================================================================================================

/// Race 1: Two passes of one department start together -> one gathers `ready`, the other gets `busy`.
#[tokio::test]
async fn learning_pass_race_two_passes_start_together() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Race1", "race-1", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "r1-src").await;
    f.insert_signal(
        dept.id,
        desk,
        src_run,
        None,
        None,
        "Concurrent pass signal",
        false,
        AccessLevel::PUBLIC,
        "pending",
        None,
        0,
    )
    .await;

    let run1 = f.admit_pass(f.owner, dept.id, "r1-pass-a").await;
    let run2 = f.admit_pass(f.owner, dept.id, "r1-pass-b").await;
    let claim1 = f.first_claim(run1).await;
    let claim2 = f.first_claim(run2).await;

    let barrier = Arc::new(Barrier::new(2));
    let (p1, p2) = (f.persistence.clone(), f.persistence.clone());
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let (c1, c2) = (claim1.clone(), claim2.clone());
    let (o1, o2) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            p1.gather(&claim1).await.unwrap()
        }),
        tokio::spawn(async move {
            b2.wait().await;
            p2.gather(&claim2).await.unwrap()
        }),
    );
    f.release_claim(&c1).await;
    f.release_claim(&c2).await;
    let mut states = vec![
        o1.unwrap()["state"].as_str().unwrap().to_owned(),
        o2.unwrap()["state"].as_str().unwrap().to_owned(),
    ];
    states.sort();
    assert_eq!(states, vec!["busy", "ready"]);
}

/// Race 2: Signal captured while `learning.gather` claims -> signal is `claimed` or `pending`, never lost.
#[tokio::test]
async fn learning_pass_race_capture_during_gather_claim() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Race2", "race-2", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "r2-src").await;
    let existing = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Existing signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;

    let pass_run = f.admit_pass(f.owner, dept.id, "r2-pass").await;
    let claim = f.first_claim(pass_run).await;

    let barrier = Arc::new(Barrier::new(2));
    let (p1, pool2) = (f.persistence.clone(), f.pool().clone());
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let company = f.company;
    let c_rel = claim.clone();
    let (g_res, c_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            p1.gather(&claim).await.unwrap()
        }),
        tokio::spawn(async move {
            b2.wait().await;
            let mut tx = pool2.begin().await.unwrap();
            let outcome = capture_signal_on(
                &mut tx,
                SignalCaptureInput {
                    company,
                    run: src_run,
                    workflow_id: None,
                    step_key: None,
                    kind: LearningSignalKind::Suggestion,
                    decision_id: None,
                    text: "Racing captured signal".into(),
                    reason: Some("Reason".into()),
                    scope_hint: Some(LearningSignalScopeHint::Department),
                    expected_label: None,
                    author: LearningSignalAuthor::system(),
                    content: SignalCaptureContent::Run,
                },
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            outcome
        }),
    );
    f.release_claim(&c_rel).await;
    let _ = g_res.unwrap();
    let outcome = c_res.unwrap();
    let CaptureOutcome::Inserted(new_id) = outcome else {
        panic!("expected Inserted, got {outcome:?}");
    };
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, state FROM learning_signals WHERE company_id = $1 AND id = ANY($2)",
    )
    .bind(f.company.as_uuid())
    .bind(vec![existing, new_id.as_uuid()])
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    for (id, st) in rows {
        if id == existing {
            assert_eq!(st, "claimed");
        } else {
            assert!(st == "pending" || st == "claimed", "unexpected state {st}");
        }
    }
}

/// Race 3: Manager retires a learning while `learning.apply` edits the same target.
#[tokio::test]
async fn learning_pass_race_manual_retire_vs_apply_edit() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Race3", "race-3", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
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
                text: "Original target rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let (_, src_run) = f.create_source_run(dept.id, desk, "r3-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Edit target",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "apply",
        "steps": {
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "edit",
                        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                        "target": target.id.as_uuid().to_string(),
                        "kind": "rule",
                        "text": "Pass edited rule",
                        "level": 0,
                        "sources": [sig.to_string()],
                        "rationale": "race edit"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, dept.id, desk, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, desk, json!({}), "r3-apply")
        .await;
    sqlx::query(
        "UPDATE learning_signals SET state = 'claimed', pass_run_id = $3 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(sig)
    .bind(run.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let claim = f.first_claim(run).await;

    let barrier = Arc::new(Barrier::new(2));
    let (p1, uc2) = (
        f.persistence.clone(),
        LearningUseCases::new(Arc::new(f.persistence.clone())),
    );
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let (owner, company, target_id) = (f.owner, f.company, target.id);
    let c_rel = claim.clone();
    let (apply_res, retire_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            p1.apply(&claim).await.unwrap()
        }),
        tokio::spawn(async move {
            b2.wait().await;
            uc2.retire_manual(owner, company, target_id, None).await
        }),
    );
    f.release_claim(&c_rel).await;
    let apply_out = apply_res.unwrap();
    let retire_out = retire_res.unwrap();
    let applied = apply_out["applied"].as_array().unwrap().len();
    let refused_changed = apply_out["refused"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["code"] == "learning.changed");
    match (applied, retire_out.is_ok()) {
        (1, false) => {}
        (0, true) => assert!(
            refused_changed,
            "manual retire won, apply must refuse learning.changed: {apply_out}"
        ),
        other => panic!("exactly one writer must win; got {other:?}, apply_out={apply_out}"),
    }
}

/// Race 4: Manager switches desk `auto -> review` while auto `learning.apply` runs with 2 items ->
/// atomic all-or-nothing serialization, ZERO deadlock!
#[tokio::test]
async fn learning_pass_race_desk_auto_to_review_during_auto_apply() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Race4", "race-4", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "r4-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Race mode switch",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "apply",
        "steps": {
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [
                        {
                            "op": "add",
                            "scope": {"kind": "desk", "channel_id": desk.to_string()},
                            "kind": "rule",
                            "text": "Race mode rule A",
                            "level": 0,
                            "sources": [sig.to_string()],
                            "rationale": "a"
                        },
                        {
                            "op": "add",
                            "scope": {"kind": "desk", "channel_id": desk.to_string()},
                            "kind": "rule",
                            "text": "Race mode rule B",
                            "level": 0,
                            "sources": [sig.to_string()],
                            "rationale": "b"
                        }
                    ]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, dept.id, desk, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, desk, json!({}), "r4-apply")
        .await;
    sqlx::query(
        "UPDATE learning_signals SET state = 'claimed', pass_run_id = $3 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(sig)
    .bind(run.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let claim = f.first_claim(run).await;

    let rev = f
        .learning
        .desk_overview(f.owner, f.company, desk)
        .await
        .unwrap()
        .settings
        .revision;
    let barrier = Arc::new(Barrier::new(2));
    let (p1, uc2) = (
        f.persistence.clone(),
        LearningUseCases::new(Arc::new(f.persistence.clone())),
    );
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let (owner, company) = (f.owner, f.company);
    let c_rel = claim.clone();
    let (apply_res, mode_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            p1.apply(&claim).await
        }),
        tokio::spawn(async move {
            b2.wait().await;
            uc2.set_desk_mode(
                owner,
                company,
                desk,
                SetDeskMode {
                    mode: Some(LearningMode::Review),
                    expected_revision: rev,
                    reason: "Switch to review".into(),
                },
            )
            .await
            .unwrap()
        }),
    );
    f.release_claim(&c_rel).await;
    let _ = mode_res.unwrap();
    let out = match apply_res.unwrap() {
        Ok(out) => out,
        // Provisioning restores the shipped version when the mode write wins this race.
        Err(crate::application::workflow::learning_steps::LearningStepError::ScopeUnavailable) => {
            let committed: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM learnings WHERE company_id=$1 AND pass_run_id=$2",
            )
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert_eq!(committed, 0);
            return;
        }
        Err(error) => panic!("unexpected apply error: {error:?}"),
    };
    let applied = out["applied"].as_array().unwrap().len();
    let review = out["needs_review"].as_array().unwrap().len();
    assert!(
        (applied == 2 && review == 0) || (applied == 0 && review == 2),
        "mode switch and auto apply must serialize atomically, never mix: {out}"
    );
}

/// Race 5: Manual add and pass add compete for the 12th (last) department rule slot -> exactly one lands.
#[tokio::test]
async fn learning_pass_race_manual_add_vs_pass_add_last_slot() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Race5", "race-5", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;

    for i in 0..(limits::MAX_DEPARTMENT_RULES - 1) {
        f.learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Pre-filled slot {i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
    }
    let (_, src_run) = f.create_source_run(dept.id, desk, "r5-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Last slot signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "apply",
        "steps": {
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "add",
                        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                        "kind": "rule",
                        "text": "Pass contender for 12th slot",
                        "level": 0,
                        "sources": [sig.to_string()],
                        "rationale": "race cap"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, dept.id, desk, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, desk, json!({}), "r5-apply")
        .await;
    sqlx::query(
        "UPDATE learning_signals SET state = 'claimed', pass_run_id = $3 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(sig)
    .bind(run.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let claim = f.first_claim(run).await;

    let barrier = Arc::new(Barrier::new(2));
    let (p1, uc2) = (
        f.persistence.clone(),
        LearningUseCases::new(Arc::new(f.persistence.clone())),
    );
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let (owner, company, dept_id) = (f.owner, f.company, dept.id);
    let c_rel = claim.clone();
    let (apply_res, manual_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            p1.apply(&claim).await.unwrap()
        }),
        tokio::spawn(async move {
            b2.wait().await;
            uc2.add_manual(
                owner,
                company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept_id,
                    },
                    kind: LearningKind::Rule,
                    text: "Manual contender for 12th slot".into(),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
        }),
    );
    f.release_claim(&c_rel).await;
    let apply_out = apply_res.unwrap();
    let manual_ok = manual_res.unwrap().is_ok();
    let pass_ok = apply_out["applied"].as_array().unwrap().len() == 1;
    assert_ne!(
        manual_ok, pass_ok,
        "exactly one contender must win the 12th slot: manual_ok={manual_ok}, pass_ok={pass_ok}, apply_out={apply_out}"
    );
    let final_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learnings \
          WHERE company_id = $1 AND department_id = $2 AND state = 'active'",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(final_count, limits::MAX_DEPARTMENT_RULES as i64);
}

/// Race 6: Review submission races decision deadline expiry -> exactly one settles the decision;
/// when deadline wins, the next `gather` defers the claimed signal once (`deferrals = 1`).
#[tokio::test]
async fn learning_pass_race_review_submit_vs_deadline_expiry() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Race6", "race-6", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst_id, _) = f.pass_binding_and_analyst(dept.id).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "r6-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Review deadline race signal",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let proposal = json!({
        "choice": "propose_changes",
        "data": {
            "changes": [{
                "op": "add",
                "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                "kind": "rule",
                "text": "Deadline raced rule",
                "level": 0,
                "sources": [sig.to_string()],
                "rationale": "r"
            }],
            "folds": [],
            "handled": [],
            "notes": []
        }
    });
    let llm = scripted_llm(vec![LlmTurn::text(proposal.to_string())]).await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);
    let pass_run = f.admit_pass(f.owner, dept.id, "r6-pass").await;
    f.drive_run_until(pass_run, &["waiting"]).await;
    assert_eq!(llm.finish().await.unwrap(), 1);

    let dec_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(pass_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let view = f
        .persistence
        .read_decision(f.company, f.actor(f.owner), DecisionId(dec_id))
        .await
        .unwrap();
    let past = Utc::now() - chrono::Duration::seconds(5);
    let earlier = past - chrono::Duration::seconds(60);
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_waits SET created_at = $4, deadline = $3 \
          WHERE company_id = $1 AND run_id = $2 AND state = 'waiting'",
    )
    .bind(f.company.as_uuid())
    .bind(pass_run.as_uuid())
    .bind(past)
    .bind(earlier)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let barrier = Arc::new(Barrier::new(2));
    let (p1, p2) = (f.persistence.clone(), f.persistence.clone());
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let (company, actor) = (f.company, f.actor(f.owner));
    let approved = json!({
        "op": "add",
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "kind": "rule",
        "text": "Deadline raced rule",
        "level": 0,
        "sources": [sig.to_string()],
        "rationale": "r"
    });
    let expected_revision = view.revision;
    let expected_artifact = view.artifact_digest;
    let (sub_res, exp_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            p1.submit_decision(SubmitDecision {
                company,
                actor,
                decision: DecisionId(dec_id),
                command_key: DecisionCommandKey::parse("r6-submit").unwrap(),
                expected_revision,
                expected_artifact,
                choice: "approve".into(),
                feedback: String::new(),
                data: json!({"items": [approved], "folds": []}),
                teach: None,
            })
            .await
        }),
        tokio::spawn(async move {
            b2.wait().await;
            p2.sweep_waits(16).await.unwrap()
        }),
    );
    let sub_ok = sub_res.unwrap().is_ok();
    let expired = exp_res.unwrap();
    assert!(
        (sub_ok && expired == 0) || (!sub_ok && expired >= 1),
        "exactly one of submit ({sub_ok}) or expire ({expired}) must win"
    );
    if !sub_ok {
        f.drive_run_until(pass_run, &["failed"]).await;
        let next_run = f.admit_pass(f.owner, dept.id, "r6-pass-next").await;
        let next_claim = f.first_claim(next_run).await;
        let next_out = f.persistence.gather(&next_claim).await.unwrap();
        f.release_claim(&next_claim).await;
        assert_eq!(next_out["state"], "ready");
        assert_eq!(next_out["signals"][0]["deferrals"], 1);
    }
}

/// Race 7 (`FBL-P03-R1` #2): `move_up` on a child department races `capture_signal_on` at the
/// parent's 499/500 pending-signal cap -> zero deadlock, pending == 500, dropped == 1!
#[tokio::test]
async fn learning_pass_race_move_up_vs_parent_cap_capture() {
    parent_queue_capacity(1).await;
}

#[tokio::test]
async fn learning_pass_full_parent_queue_refuses_move_up_without_handling_source() {
    parent_queue_capacity(0).await;
}

async fn parent_queue_capacity(free: i64) {
    let f = Box::pin(PassFixture::new()).await;
    let parent = f.create_dept("Race7Parent", "r7-parent", None).await;
    let child = f
        .create_dept("Race7Child", "r7-child", Some(parent.id))
        .await;
    f.set_dept_mode(f.owner, parent.id, LearningMode::Review)
        .await;
    f.set_dept_mode(f.owner, child.id, LearningMode::Auto).await;
    let parent_desk = f.pass_desk(parent.id).await;
    let child_desk = f.pass_desk(child.id).await;
    let (_, parent_src_run) = f.create_source_run(parent.id, parent_desk, "r7-psrc").await;
    let (_, child_src_run) = f.create_source_run(child.id, child_desk, "r7-csrc").await;

    let filler_author = serde_json::to_value(LearningSignalAuthor::system()).unwrap();
    sqlx::query(
        "INSERT INTO learning_signals ( \
            company_id, id, department_id, channel_id, run_id, kind, text, reason, author, \
            external, access_level, state \
         ) \
         SELECT $1, gen_random_uuid(), $2, $3, $4, 'suggestion', 'Filler ' || g::text, 'r', \
                $6, false, 0::smallint, 'pending' \
           FROM generate_series(1, $5) AS g",
    )
    .bind(f.company.as_uuid())
    .bind(parent.id.as_uuid())
    .bind(parent_desk)
    .bind(parent_src_run.as_uuid())
    .bind(limits::MAX_PENDING_SIGNALS_PER_DEPARTMENT - free)
    .bind(&filler_author)
    .execute(f.pool())
    .await
    .unwrap();

    let child_sig = f
        .insert_signal(
            child.id,
            child_desk,
            child_src_run,
            None,
            None,
            "Promote to parent",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "resources": [],
        "entry": "apply",
        "steps": {
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "move_up",
                        "scope": {"kind": "department", "department_id": child.id.as_uuid().to_string()},
                        "kind": "rule",
                        "text": "Promoted child rule",
                        "level": 0,
                        "sources": [child_sig.to_string()],
                        "rationale": "Applies at parent level"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, child.id, child_desk, wf_src, f.owner)
        .await;
    let run = f
        .admit_binding(f.owner, binding, child_desk, json!({}), "r7-moveup")
        .await;
    sqlx::query(
        "UPDATE learning_signals SET state = 'claimed', pass_run_id = $3 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(child_sig)
    .bind(run.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let claim = f.first_claim(run).await;

    let barrier = Arc::new(Barrier::new(2));
    let (p1, pool2) = (f.persistence.clone(), f.pool().clone());
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let company = f.company;
    let c_rel = claim.clone();
    let (apply_res, cap_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            p1.apply(&claim).await.unwrap()
        }),
        tokio::spawn(async move {
            b2.wait().await;
            let mut tx = pool2.begin().await.unwrap();
            let outcome = capture_signal_on(
                &mut tx,
                SignalCaptureInput {
                    company,
                    run: parent_src_run,
                    workflow_id: None,
                    step_key: None,
                    kind: LearningSignalKind::Suggestion,
                    decision_id: None,
                    text: "Parent direct capture at 499".into(),
                    reason: Some("r".into()),
                    scope_hint: Some(LearningSignalScopeHint::Department),
                    expected_label: None,
                    author: LearningSignalAuthor::system(),
                    content: SignalCaptureContent::Run,
                },
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            outcome
        }),
    );
    let applied = apply_res.unwrap();
    let capture = cap_res.unwrap();
    assert_eq!(f.persistence.apply(&c_rel).await.unwrap(), applied);
    f.release_claim(&c_rel).await;
    let source_state: String =
        sqlx::query_scalar("SELECT state FROM learning_signals WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(child_sig)
            .fetch_one(f.pool())
            .await
            .unwrap();
    if free > 0 && capture == CaptureOutcome::DroppedCap {
        assert_eq!(applied["applied"].as_array().unwrap().len(), 1);
        assert_eq!(source_state, "handled");
    } else {
        if free == 0 {
            assert_eq!(capture, CaptureOutcome::DroppedCap);
        } else {
            assert!(matches!(capture, CaptureOutcome::Inserted(_)));
        }
        assert_eq!(applied["applied"], json!([]));
        assert_eq!(applied["refused"][0]["code"], "learning.parent_queue_full");
        assert_eq!(source_state, "claimed");
    }

    let pending: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learning_signals \
          WHERE company_id = $1 AND department_id = $2 AND state = 'pending'",
    )
    .bind(f.company.as_uuid())
    .bind(parent.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let dropped: i64 = sqlx::query_scalar(
        "SELECT learning_cap_signals_dropped FROM departments WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(parent.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(pending, limits::MAX_PENDING_SIGNALS_PER_DEPARTMENT);
    assert_eq!(
        dropped,
        2 - free,
        "each call without space must be counted dropped exactly once"
    );
}

#[tokio::test]
async fn learning_pass_race_outsider_cap_leaves_room_for_internal_capture() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let outsider_desk = f.create_desk(dept.id, "Public", "public", true).await;
    let internal_desk = f.pass_desk(dept.id).await;
    let (_, external_run) = f
        .create_source_run(dept.id, outsider_desk, "outside-source")
        .await;
    let (_, internal_run) = f
        .create_source_run(dept.id, internal_desk, "inside-source")
        .await;
    sqlx::query(
        "INSERT INTO learning_signals             (company_id, id, department_id, channel_id, run_id, kind, text, reason, author, external, state)          SELECT $1, gen_random_uuid(), $2, $3, $4, 'suggestion', 'Earlier signal ' || seed,                 'Earlier feedback', $6, true, 'pending' FROM generate_series(1, $5) AS seed",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .bind(outsider_desk)
    .bind(external_run.as_uuid())
    .bind(limits::MAX_PENDING_OUTSIDER_SIGNALS - 1)
    .bind(serde_json::to_value(LearningSignalAuthor::system()).unwrap())
    .execute(f.pool())
    .await
    .unwrap();

    let barrier = Barrier::new(3);
    let capture = |run, text: &'static str| {
        let f = &f;
        async move {
            let mut tx = f.pool().begin().await.unwrap();
            let outcome = capture_signal_on(
                &mut tx,
                SignalCaptureInput {
                    company: f.company,
                    run,
                    workflow_id: None,
                    step_key: None,
                    kind: LearningSignalKind::Suggestion,
                    decision_id: None,
                    text: text.into(),
                    reason: Some("Review this feedback".into()),
                    scope_hint: None,
                    expected_label: None,
                    author: LearningSignalAuthor::system(),
                    content: SignalCaptureContent::Run,
                },
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            outcome
        }
    };
    let submit = |run, text| {
        let barrier = &barrier;
        let capture = &capture;
        async move {
            barrier.wait().await;
            capture(run, text).await
        }
    };
    let (a, b, internal) = tokio::join!(
        submit(external_run, "First external contender"),
        submit(external_run, "Second external contender"),
        submit(internal_run, "Internal contender"),
    );
    assert!(matches!(internal, CaptureOutcome::Inserted(_)));
    assert!(matches!(
        (a, b),
        (CaptureOutcome::Inserted(_), CaptureOutcome::DroppedCap)
            | (CaptureOutcome::DroppedCap, CaptureOutcome::Inserted(_))
    ));
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE external), count(*) FILTER (WHERE NOT external)            FROM learning_signals WHERE company_id=$1 AND department_id=$2 AND state='pending'",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(counts, (limits::MAX_PENDING_OUTSIDER_SIGNALS, 1));
    let run = f
        .admit_pass(f.owner, dept.id, "claim-outsider-capacity")
        .await;
    let claim = f.first_claim(run).await;
    let gathered = f.persistence.gather(&claim).await.unwrap();
    assert_eq!(
        gathered["signals"].as_array().unwrap().len(),
        limits::MAX_GATHER_SIGNALS
    );
    f.release_claim(&claim).await;
    assert_eq!(
        capture(
            external_run,
            "A new outsider cannot replace a claimed signal"
        )
        .await,
        CaptureOutcome::DroppedCap,
    );
}

#[tokio::test]
async fn learning_pass_refused_batch_returns_behind_new_feedback() {
    let f = Box::pin(PassFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let invalid = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "First line\nSecond line".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap_err();
    assert!(invalid.to_string().contains("single line"));
    let desk = f.pass_desk(dept.id).await;
    let (_, source) = f.create_source_run(dept.id, desk, "refused-source").await;
    let mut refused_ids = Vec::new();
    for index in 0..limits::MAX_GATHER_SIGNALS {
        refused_ids.push(
            f.insert_signal(
                dept.id,
                desk,
                source,
                None,
                None,
                &format!("Earlier note {index}"),
                false,
                AccessLevel::PUBLIC,
                "pending",
                None,
                0,
            )
            .await,
        );
    }
    let workflow = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil(),
        "input_schema": {"type":"object"},
        "parameter_schema": {"type":"object"},
        "output_schema": {"type":"object"},
        "resources": [],
        "entry": "gather",
        "steps": {
            "gather": {"type":"learning.gather", "with":{"max_signals":{"literal":25}}, "routes":{"success":"apply"}},
            "apply": {"type":"learning.apply", "with":{
                "changes":{"literal":[{
                    "op":"add", "scope":{"kind":"department","department_id":dept.id},
                    "kind":"rule", "text":"First line\nSecond line", "level":0,
                    "sources":refused_ids, "rationale":"Invalid multi-line rule"
                }]},
                "handled":{"literal":[]}
            }, "routes":{"success":"$end"}}
        },
        "limits":{"max_steps":10,"max_context_bytes":131072}
    });
    let (_, _, binding) = f
        .publish_test_pass(f.owner, dept.id, desk, workflow, f.owner)
        .await;
    let first = f
        .admit_binding(f.owner, binding, desk, json!({}), "refused-first")
        .await;
    f.drive_run_until(first, &["succeeded"]).await;
    let output = f.step_output(first, "apply").await.unwrap();
    assert_eq!(output["applied"], json!([]));
    assert_eq!(output["refused"][0]["code"], "learning.invalid_text");
    let later = f
        .insert_signal(
            dept.id,
            desk,
            source,
            None,
            None,
            "A new note.",
            false,
            AccessLevel::PUBLIC,
            "pending",
            None,
            0,
        )
        .await;
    let second = f
        .admit_binding(f.owner, binding, desk, json!({}), "refused-second")
        .await;
    let claim = f.first_claim(second).await;
    let gather = f.persistence.gather(&claim).await.unwrap();
    f.release_claim(&claim).await;
    assert_eq!(gather["signals"][0]["id"], json!(later));
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM learning_signals WHERE company_id=$1 AND id=ANY($2)
          AND state IN ('pending', 'claimed')",
    )
    .bind(f.company.as_uuid())
    .bind(refused_ids)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(remaining as usize, limits::MAX_GATHER_SIGNALS);
}

#[tokio::test]
async fn learning_pass_competing_first_enables_share_the_root_analyst() {
    use crate::application::ports::administration::AdministrationPersistence;

    let f = Box::pin(PassFixture::new()).await;
    let a = f.create_dept("Support A", "support-a", None).await;
    let b = f.create_dept("Support B", "support-b", None).await;
    let (lead, principal) = f.add_member("member", AccessLevel::MAX).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            a.id,
            DepartmentRoleAssignment {
                principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();

    let enable = |unit| {
        let f = &f;
        async move {
            let overview = f
                .learning
                .department_overview(f.owner, f.company, unit)
                .await?;
            f.learning
                .set_department_mode(
                    f.owner,
                    f.company,
                    unit,
                    SetDepartmentMode {
                        mode: LearningMode::Review,
                        expected_revision: overview.settings.revision,
                        reason: "Enable learning".into(),
                    },
                )
                .await
        }
    };
    let (a_result, b_result) = tokio::join!(Box::pin(enable(a.id)), Box::pin(enable(b.id)));
    assert!(
        a_result.is_ok() || b_result.is_ok(),
        "{a_result:?} {b_result:?}"
    );
    for (unit, result) in [(a.id, a_result), (b.id, b_result)] {
        match result {
            Ok(_) => {}
            Err(AppError::DatabaseTimeout(_)) => {
                // A contending enable can reach the normal lock deadline during first provision.
                // Retry after the successful command has released the company lock.
                enable(unit).await.unwrap();
            }
            Err(error) => panic!("enable learning failed: {error}"),
        }
    }
    let (_, analyst, _) = f.pass_binding_and_analyst(a.id).await;
    assert_eq!(f.pass_binding_and_analyst(b.id).await.1, analyst);
    let home: Uuid = sqlx::query_scalar(
        "SELECT member.department_id FROM department_members AS member
         JOIN principals AS principal ON principal.company_id = member.company_id AND principal.id = member.principal_id
         WHERE member.company_id = $1 AND principal.agent_id = $2",
    )
    .bind(f.company.as_uuid()).bind(analyst).fetch_one(f.pool()).await.unwrap();
    assert_eq!(home, f.root.as_uuid());
    let target = crate::application::ports::administration::ManagementTarget::Agent(
        crate::entities::agent_capability::AgentId::new(analyst),
    );
    assert!(
        f.persistence
            .management_role(lead, f.company, target)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        f.persistence
            .management_role(f.owner, f.company, target)
            .await
            .unwrap()
            .is_some()
    );

    for (dept, key) in [(a.id, "root-pass-a"), (b.id, "root-pass-b")] {
        let run = f.admit_pass(f.owner, dept, key).await;
        assert_eq!(f.drive_run_until(run, &["succeeded"]).await, "succeeded");
    }
}

#[tokio::test]
async fn learning_pass_root_default_failure_rolls_back_and_explicit_child_analyst_works() {
    use crate::use_cases::agent::{AgentPlacement, AgentWrite};

    let f = Box::pin(PassFixture::new()).await;
    let unit = f.create_dept("Child model", "child-model", None).await;
    sqlx::query(
        "UPDATE company_model_connections SET unit_id = $2 WHERE company_id = $1 AND unit_id = $3",
    )
    .bind(f.company.as_uuid())
    .bind(unit.id.as_uuid())
    .bind(f.root.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let before = f
        .learning
        .department_overview(f.owner, f.company, unit.id)
        .await
        .unwrap();
    let command = SetDepartmentMode {
        mode: LearningMode::Review,
        expected_revision: before.settings.revision,
        reason: "Enable learning".into(),
    };
    let error = f
        .learning
        .set_department_mode(f.owner, f.company, unit.id, command.clone())
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::BadRequest(_)), "{error:?}");
    let empty: bool = sqlx::query_scalar(
        "SELECT unit.learning_pass_binding_id IS NULL AND unit.learning_pass_schedule_id IS NULL
            AND unit.learning_analyst_agent_id IS NULL AND NOT EXISTS (
                 SELECT 1 FROM agents AS agent WHERE agent.company_id = unit.company_id AND agent.slug = $3
            )
         FROM departments AS unit WHERE unit.company_id = $1 AND unit.id = $2",
    )
    .bind(f.company.as_uuid()).bind(unit.id.as_uuid()).bind(LEARNING_ANALYST_SLUG)
    .fetch_one(f.pool()).await.unwrap();
    assert!(empty);

    let custom = crate::adapters::persistence::test_support::company_agents(&f.persistence)
        .create(
            f.actor(f.owner),
            f.company,
            AgentWrite {
                name: "Custom analyst".into(),
                slug: "custom-analyst".into(),
                ..Default::default()
            },
            Some(AgentPlacement {
                department: unit.id,
                role: None,
            }),
        )
        .await
        .unwrap();
    let selected = f
        .learning
        .configure_pass(
            f.owner,
            f.company,
            unit.id,
            ConfigureLearningPass {
                interval_seconds: None,
                analyst_agent_id: Some(custom.agent.id),
            },
        )
        .await
        .unwrap();
    f.learning
        .set_department_mode(
            f.owner,
            f.company,
            unit.id,
            SetDepartmentMode {
                expected_revision: selected.revision,
                ..command
            },
        )
        .await
        .unwrap();
    assert_eq!(f.pass_binding_and_analyst(unit.id).await.1, custom.agent.id);
}
