//! Phase `p05` (`plan/.archive/feedback-learning/05-folding-and-effectiveness.md`) database-backed tests:
//! `run_practices` exactness + recent-use scoping + admin link gating, atomic skill folding
//! (reviewed + manual + cross-unit ancestor refusal + `ON DELETE SET NULL (folded_into)` cascade),
//! concurrent Barrier races vs manual retire and skill edit (`learning.changed`), cap-reached
//! fold CTA & `reason = "fold_needed"`, 30d/90d effectiveness + 0-signal `fold_due` pass +
//! empty-`sources` idle retire + viewer-gated `Open draft` notes, and publish `practice_moves`
//! (`Move`, label-only `Retire`, `learning.label_missing` on `ai.classify` & `decision.agent`,
//! converging cap, idempotency, and orphan restoration).
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};
use tokio::sync::{Barrier, Notify};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    adapters::{
        http::pages,
        persistence::{
            PostgresPersistence,
            department::PostgresDepartments,
            test_support::{OwnDatabase, create_channel, own_database, provisioning_templates},
        },
    },
    app_error::AppError,
    application::{
        learning::{
            AddLearning, CAP_REACHED_CODE, FOLD_NEEDED_REASON, LEARNING_CHANGED_CODE,
            LEARNING_LABEL_MISSING_CODE, LearningUseCases, SetDepartmentMode, SetDeskMode, limits,
        },
        ports::{
            channel::ChannelWrite,
            department::{DepartmentRoleAssignment, DepartmentWrite},
        },
        use_cases::{
            company::{CompanyPersistence, CompanyWrite},
            department::DepartmentUseCases,
            skill::{SkillUseCases, SkillWrite},
        },
        workflow::{
            AdmissionResult, AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey,
            RelatedAssociation, RelatedChannelId, WorkflowActor,
            activation::{ActivationRequest, WorkflowJobId},
            agent::SkillRenderMode,
            authoring::{extract_model_step_labels_from_str, is_step_learning_orphaned},
            decisions::*,
            learning_steps::WorkflowLearningSteps,
            lease::{ClaimedWorkflow, LeasePolicy, WorkflowLeases, WorkflowWorkerId},
            lifecycle::{
                BindingTarget, ConfigureBinding, DefinitionTarget, DraftContent, PracticeMove,
                PracticeMoveAction, PublishDraft, SaveDraft, SetBindingActivity,
            },
            polling::PollPolicy,
            registry::ModelStep,
            run_views::{RunReadScope, RunViews},
            storage::{RetentionRoot, WorkflowStorageMaintenance},
            worker::WorkflowWorker,
        },
    },
    domain::{
        entities::{
            access_level::AccessLevel,
            correlation::CorrelationId,
            department::{Department, DepartmentId, DepartmentRole},
            learning::{
                FoldLearningsInput, FoldTarget, LearningKind, LearningMode, LearningScope,
                LearningSignalAuthor,
            },
            skill::LayerSkillTarget,
            transport::PrincipalId,
        },
        workflow::{
            CompanyId, DraftRevision, ExecutionId, RunId, TriggerId, TriggerRef, TriggerSource,
            VersionId, WorkflowBindingId, WorkflowId,
        },
    },
    infra::workflow::WorkflowEngine,
    services::test_support::{
        LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, register_scripted_agent_base_url, scripted_llm,
    },
};

pub(super) const RUN_WATCH_LIMIT: Duration = Duration::from_secs(20);

pub(super) struct FoldFixture {
    pub(super) _db: OwnDatabase,
    pub(super) persistence: PostgresPersistence,
    pub(super) engine: WorkflowEngine,
    pub(super) learning: LearningUseCases,
    pub(super) skills: Arc<SkillUseCases>,
    pub(super) departments: DepartmentUseCases,
    pub(super) company: CompanyId,
    pub(super) owner: Uuid,
    pub(super) root: DepartmentId,
}

impl FoldFixture {
    pub(super) async fn new() -> Self {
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
        .bind(format!("p05-owner-{suffix}"))
        .bind(format!("p05-owner-{suffix}@example.test"))
        .execute(&pool)
        .await
        .unwrap();
        let company_row = CompanyPersistence::create(
            &persistence,
            owner,
            CompanyWrite {
                name: format!("Fold Co {suffix}"),
                slug: format!("fold-{suffix}"),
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
             VALUES ($1, $2, $3, 'sk-test-fold', ARRAY[$4], true)",
        )
        .bind(company.as_uuid())
        .bind(root.as_uuid())
        .bind(SCRIPTED_PROVIDER)
        .bind(SCRIPTED_MODEL)
        .execute(&pool)
        .await
        .unwrap();

        let shared = Arc::new(persistence.clone());
        let engine = WorkflowEngine::for_tests(persistence.clone());
        let learning = LearningUseCases::new(shared.clone());
        let skills = Arc::new(SkillUseCases::new(
            shared.clone(),
            shared.clone(),
            shared.clone(),
        ));
        let departments = DepartmentUseCases::new(
            shared.clone(),
            Arc::new(PostgresDepartments::new(
                persistence.clone(),
                provisioning_templates(),
            )),
        );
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
            skills,
            departments,
            company,
            owner,
            root,
        }
    }

    pub(super) fn pool(&self) -> &sqlx::PgPool {
        self.persistence.pool()
    }

    pub(super) fn actor(&self, user: Uuid) -> WorkflowActor {
        WorkflowActor::authenticated(user).unwrap()
    }

    pub(super) async fn add_member(&self, access_level: AccessLevel) -> (Uuid, PrincipalId) {
        let suffix = Uuid::new_v4().simple().to_string();
        let user_id = Uuid::new_v4();
        let principal_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users (id, username, email, password_hash) \
             VALUES ($1, $2, $3, 'hash')",
        )
        .bind(user_id)
        .bind(format!("p05-member-{suffix}"))
        .bind(format!("p05-member-{suffix}@example.test"))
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
        (user_id, PrincipalId::new(principal_id))
    }

    pub(super) async fn create_dept(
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

    pub(super) async fn create_desk(
        &self,
        dept: DepartmentId,
        name: &str,
        is_public: bool,
    ) -> Uuid {
        let slug = name.to_ascii_lowercase().replace(' ', "-");
        let ch = create_channel(
            &self.persistence,
            self.company.as_uuid(),
            ChannelWrite {
                name: name.into(),
                slug,
                description: None,
                alias_slugs: vec![],
                participant_emails: if is_public {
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

    pub(super) async fn set_dept_mode(&self, actor: Uuid, dept: DepartmentId, mode: LearningMode) {
        let overview = self
            .learning
            .department_overview(actor, self.company, dept)
            .await
            .unwrap();
        self.learning
            .set_department_mode(
                actor,
                self.company,
                dept,
                SetDepartmentMode {
                    mode,
                    expected_revision: overview.settings.revision,
                    reason: format!("set mode {}", mode.as_str()),
                },
            )
            .await
            .unwrap();
    }

    pub(super) async fn set_desk_mode(&self, actor: Uuid, desk: Uuid, mode: Option<LearningMode>) {
        let overview = self
            .learning
            .desk_overview(actor, self.company, desk)
            .await
            .unwrap();
        self.learning
            .set_desk_mode(
                actor,
                self.company,
                desk,
                SetDeskMode {
                    mode,
                    expected_revision: overview.settings.revision,
                    reason: "set desk mode".into(),
                },
            )
            .await
            .unwrap();
    }

    pub(super) async fn create_skill(
        &self,
        unit: DepartmentId,
        slug: &str,
        instructions: &str,
    ) -> (Uuid, Uuid) {
        let skill = self
            .skills
            .create_company(
                self.owner,
                self.company.as_uuid(),
                Some(unit.as_uuid()),
                SkillWrite {
                    access_level: None,
                    slug: slug.to_owned(),
                    name: format!("Skill {slug}"),
                    description: format!("Description for {slug}"),
                    instructions: instructions.to_owned(),
                    files: None,
                    required_tools: None,
                    created_by: None,
                },
            )
            .await
            .unwrap();
        (skill.id, skill.current_revision_id)
    }

    pub(super) async fn pass_binding_and_analyst(
        &self,
        dept: DepartmentId,
    ) -> (WorkflowBindingId, Uuid) {
        let (binding_id, analyst_id): (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
            "SELECT learning_pass_binding_id, learning_analyst_agent_id \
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
        )
    }

    /// Workflow model steps select agents by key (slug), never by id.
    pub(super) async fn agent_key(&self, agent_id: Uuid) -> String {
        sqlx::query_scalar("SELECT slug::text FROM agents WHERE company_id = $1 AND id = $2")
            .bind(self.company.as_uuid())
            .bind(agent_id)
            .fetch_one(self.pool())
            .await
            .unwrap()
    }

    pub(super) async fn pass_desk(&self, dept: DepartmentId) -> Uuid {
        let (binding_id, _) = self.pass_binding_and_analyst(dept).await;
        sqlx::query_scalar(
            "SELECT channel_id FROM workflow_bindings WHERE company_id = $1 AND id = $2",
        )
        .bind(self.company.as_uuid())
        .bind(binding_id.as_uuid())
        .fetch_one(self.pool())
        .await
        .unwrap()
    }

    pub(super) async fn admit_pass(&self, actor: Uuid, dept: DepartmentId, key: &str) -> RunId {
        let (binding, _) = self.pass_binding_and_analyst(dept).await;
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

    pub(super) async fn publish_and_bind(
        &self,
        actor: Uuid,
        dept: DepartmentId,
        desk: Uuid,
        source: Value,
        run_as: Uuid,
    ) -> (WorkflowId, VersionId, WorkflowBindingId) {
        self.publish_and_bind_seat(actor, dept, desk, source, self.actor(run_as).into(), None)
            .await
    }

    pub(super) async fn publish_and_bind_seat(
        &self,
        actor: Uuid,
        dept: DepartmentId,
        desk: Uuid,
        source: Value,
        run_as: crate::application::workflow::binding::BindingRunAs,
        message_trigger: Option<crate::domain::workflow::MessageTrigger>,
    ) -> (WorkflowId, VersionId, WorkflowBindingId) {
        let wf = WorkflowId::new(Uuid::new_v4());
        let mut src = source;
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
                title: format!("WF {}", wf.as_uuid()),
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
        let association = RelatedAssociation::Channel(RelatedChannelId::new(desk));
        if run_as.user().is_none() {
            use crate::application::workflow::lifecycle::{
                BindingLifecycle, StatedConfiguration, WorkflowDefinitions, prepared_configuration,
                provisioned_activation,
            };
            let bundle = self
                .persistence
                .selectable_version(self.company, version)
                .await
                .unwrap()
                .unwrap();
            let prepared = prepared_configuration(
                b_target,
                association,
                None,
                bundle,
                StatedConfiguration {
                    params: json!({}),
                    resources: None,
                    run_as,
                    message_trigger,
                },
            )
            .unwrap();
            self.persistence.save_binding(prepared).await.unwrap();
            let state = self
                .persistence
                .binding(self.company, binding)
                .await
                .unwrap()
                .unwrap();
            self.persistence
                .save_binding(provisioned_activation(b_target.actor, &state, true).unwrap())
                .await
                .unwrap();
            return (wf, version, binding);
        }
        let bindings = services.bindings();
        let configured = bindings
            .configure(ConfigureBinding {
                target: b_target,
                expected: None,
                association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
                version,
                params: json!({}),
                resources: Default::default(),
                run_as: run_as.user(),
                message_trigger,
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

    pub(super) async fn admit_binding(
        &self,
        actor: Uuid,
        binding: WorkflowBindingId,
        desk: Uuid,
        input: Value,
        key: &str,
    ) -> RunId {
        self.try_admit_binding(actor, binding, desk, input, key)
            .await
            .unwrap_or_else(|error| panic!("{error}"))
    }

    pub(super) async fn try_admit_binding(
        &self,
        actor: Uuid,
        binding: WorkflowBindingId,
        desk: Uuid,
        input: Value,
        key: &str,
    ) -> Result<RunId, String> {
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
                .map_err(|error| error.to_string())?,
                correlation_id: CorrelationId::new(),
                binding_id: binding,
                idempotency_key: IdempotencyKey::parse(key).map_err(|error| error.to_string())?,
                input,
                rerun_of: None,
                history_session: None,
                delivery_policy: DeliveryPolicy::Deliver,
                expected_binding_revision: None,
                admission_claim: None,
            })
            .await
            .map_err(|error| error.to_string())?;
        match res {
            AdmissionResult::Created(run) | AdmissionResult::Replayed(run) => Ok(run),
            other => Err(format!(
                "expected Created/Replayed admission, got {other:?}"
            )),
        }
    }

    pub(super) async fn create_source_run(
        &self,
        dept: DepartmentId,
        desk: Uuid,
        key: &str,
    ) -> (WorkflowId, RunId) {
        let (workflow, run) = self.admit_source_run(dept, desk, key).await;
        self.drive_run_until(run, &["succeeded"]).await;
        (workflow, run)
    }

    async fn admit_source_run(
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
            "entry": "step1",
            "steps": {
                "step1": {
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
        (wf, run)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn insert_signal(
        &self,
        dept: DepartmentId,
        desk: Uuid,
        run: RunId,
        workflow: Option<WorkflowId>,
        step_key: Option<&str>,
        text: &str,
        access_level: AccessLevel,
        state: &str,
        pass_run: Option<RunId>,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let author = serde_json::to_value(LearningSignalAuthor::system()).unwrap();
        sqlx::query(
            "INSERT INTO learning_signals ( \
                company_id, id, department_id, channel_id, run_id, workflow_id, step_key, \
                kind, text, reason, author, external, access_level, state, pass_run_id, deferrals \
             ) VALUES ( \
                $1, $2, $3, $4, $5, $6, $7, 'suggestion', $8, 'reason', $9, false, $10::smallint, \
                $11, $12, 0 \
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
        .bind(access_level.as_i16())
        .bind(state)
        .bind(pass_run.map(|r| r.as_uuid()))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    pub(super) async fn first_claim(&self, run: RunId) -> ClaimedWorkflow {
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

    async fn run_state(&self, run: RunId) -> Result<String, sqlx::Error> {
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(self.company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(self.pool())
            .await
    }

    pub(super) async fn step_output(&self, run: RunId, step_id: &str) -> Option<Value> {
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

    pub(super) async fn submit_decision_as(
        &self,
        actor: Uuid,
        decision_id: Uuid,
        key: &str,
        choice: &str,
        data: Value,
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
                choice: choice.to_owned(),
                feedback: String::new(),
                data,
                teach: None,
            })
            .await
    }

    pub(super) fn decision_notices(&self) -> DecisionNotices {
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

    pub(super) async fn drive_run_until(&self, run: RunId, states: &[&str]) -> String {
        let [state] = self.drive_runs_until([(run, states)]).await;
        state
    }

    pub(super) async fn drive_runs_until<const N: usize>(
        &self,
        runs: [(RunId, &[&str]); N],
    ) -> [String; N] {
        let watches = runs.map(|(run, states)| {
            (
                WorkflowWorkerId(Uuid::new_v4()),
                self.wait_for_run(run, states),
            )
        });
        self.drive_run_watches(watches, async { Ok(()) })
            .await
            .unwrap_or_else(|error| panic!("{error}"))
            .try_into()
            .expect("one state per watched run")
    }

    pub(super) async fn drive_run_watches<F, const N: usize>(
        &self,
        watches: [(WorkflowWorkerId, F); N],
        schedule: impl std::future::Future<Output = Result<(), String>>,
    ) -> Result<Vec<String>, String>
    where
        F: std::future::Future<Output = Result<String, String>>,
    {
        let workers = watches.each_ref().map(|(worker, _)| *worker);
        let watches = watches.map(|(_, watch)| watch);
        let cancel = CancellationToken::new();
        let wakeup = Notify::new();
        // These workers poll every run in the database. A watcher reaching its
        // target must not interrupt another run's in-flight claim.
        let (_, states) = tokio::join!(
            futures::future::join_all(
                workers.map(|worker| Box::pin(self.run_worker(worker, &wakeup, &cancel)))
            ),
            async {
                // Drop pending watches and the schedule's model sender on error,
                // then cancel workers before returning the original error.
                let result = tokio::try_join!(
                    biased;
                    futures::future::try_join_all(watches),
                    schedule,
                );
                cancel.cancel();
                result.map(|(states, ())| states)
            }
        );
        states
    }

    async fn run_worker(
        &self,
        worker: WorkflowWorkerId,
        wakeup: &Notify,
        cancel: &CancellationToken,
    ) {
        let notices = self.decision_notices();
        let worker = WorkflowWorker {
            port: &self.persistence,
            handler: self.engine.handler(),
            notices: Some(&notices),
            worker,
            lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
            poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
            active_jobs: None,
            monitoring: None,
        };
        Box::pin(worker.run(wakeup, cancel)).await;
    }

    pub(super) async fn wait_for_run(&self, run: RunId, states: &[&str]) -> Result<String, String> {
        let deadline = tokio::time::Instant::now() + RUN_WATCH_LIMIT;
        loop {
            let state = self
                .run_state(run)
                .await
                .map_err(|error| format!("reading run {}: {error}", run.as_uuid()))?;
            if states.contains(&state.as_str()) {
                return Ok(state);
            }
            if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                return Err(self.unexpected_run_state(run, states, &state).await);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!(
                    "timed out waiting for run {} to reach {states:?}; current state = {state}",
                    run.as_uuid()
                ));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn unexpected_run_state(&self, run: RunId, states: &[&str], state: &str) -> String {
        let execs = sqlx::query_as::<_, (String, Option<Value>)>(
            "SELECT step_id, committed_output FROM workflow_executions
              WHERE company_id = $1 AND run_id = $2
              ORDER BY activation DESC LIMIT 8",
        )
        .bind(self.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_all(self.pool())
        .await
        .map(|rows| format!("{rows:?}"))
        .unwrap_or_else(|error| format!("read failed: {error}"));
        let failures = sqlx::query_scalar::<_, String>(
            "SELECT text FROM learning_signals
              WHERE company_id = $1 AND run_id = $2 AND kind = 'run_failure'",
        )
        .bind(self.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_all(self.pool())
        .await
        .map(|rows| format!("{rows:?}"))
        .unwrap_or_else(|error| format!("read failed: {error}"));
        format!(
            "run {} reached unexpected terminal state '{state}' (expected {states:?}); execs = {execs}; failures = {failures}",
            run.as_uuid()
        )
    }
}

/// 1. Reviewed fold (existing + new skill): never auto-applies in auto mode; reviewed approve
///    writes one revision per fold with `decision_id`, retires absorbed learnings with
///    `retired_reason = 'folded'` and `folded_into = new_rev_id`; child-dept manager cannot
///    overwrite an ancestor/root skill; deleting the folded skill clears `folded_into` via
///    `ON DELETE SET NULL (folded_into)` without removing the retired learning or opening manual edits.
#[tokio::test]
async fn learning_fold_retires_absorbed_and_writes_one_revision() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Billing", "billing", None).await;
    let child = f
        .create_dept("Billing EU", "billing-eu", Some(dept.id))
        .await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "fold-src-1").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Fold these billing rules",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;

    // Create a D-owned skill and attach to D.
    let (existing_skill_id, rev1_id) = f
        .create_skill(dept.id, "billing-playbook", "Initial billing instructions.")
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept.id.as_uuid(),
            },
            existing_skill_id,
        )
        .await
        .unwrap();

    // Add 3 active department rules on D.
    let l1 = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Always check VAT registration before refunding.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let l2 = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Include invoice ID on every credit memo.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let l3 = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Verify SEPA IBAN checksum before payout.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();

    // Run full learning-review pass in AUTO mode with 2 proposed folds (existing + new).
    let (_, analyst_id) = f.pass_binding_and_analyst(dept.id).await;
    let existing_fold = json!({
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "target": {
            "kind": "existing",
            "skill_id": existing_skill_id.to_string(),
            "expected_revision_id": rev1_id.to_string()
        },
        "instructions": "Initial billing instructions.\n- Check VAT registration.\n- Include invoice ID on credit memos.",
        "absorbs": [l1.id.as_uuid().to_string(), l2.id.as_uuid().to_string()],
        "rationale": "Consolidate billing VAT and credit memo rules."
    });
    let new_fold = json!({
        "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
        "target": {
            "kind": "new",
            "slug": "sepa-payouts",
            "name": "SEPA Payouts",
            "description": "Checks for SEPA payouts"
        },
        "instructions": "Verify SEPA IBAN checksum before every payout.",
        "absorbs": [l3.id.as_uuid().to_string()],
        "rationale": "Extract SEPA payout checks into a dedicated skill."
    });
    let proposal_turn = json!({
        "choice": "propose_changes",
        "data": {
            "changes": [],
            "folds": [existing_fold, new_fold],
            "handled": [sig.to_string()],
            "notes": []
        }
    });
    let llm = scripted_llm(vec![LlmTurn::text(proposal_turn.to_string())]).await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);

    let pass_run = f.admit_pass(f.owner, dept.id, "fold-e2e-pass").await;
    let state = f.drive_run_until(pass_run, &["waiting"]).await;
    assert_eq!(
        state, "waiting",
        "folds must NEVER auto-apply even in auto mode"
    );
    assert_eq!(llm.finish().await.unwrap(), 1);

    let auto_out = f.step_output(pass_run, "apply_auto").await.unwrap();
    assert_eq!(auto_out["applied_folds"].as_array().unwrap().len(), 0);
    let proposed_folds = auto_out["needs_review_folds"].as_array().unwrap().clone();
    assert_eq!(proposed_folds.len(), 2);

    // Approve both folds in the human review decision.
    let decision_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(pass_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let approved_folds: Vec<Value> = proposed_folds
        .into_iter()
        .map(|item| {
            // A reviewer submits only the decision `data_schema` fields; the proposal's display
            // fields (`scope_label`, `skill_name`, `current_instructions`, `digest`, ...) are
            // refused by `additionalProperties: false`, and the approval digest ignores them.
            json!({
                "keep": true,
                "scope": item["scope"],
                "target": item["target"],
                "instructions": item["instructions"],
                "absorbs": item["absorbs"],
                "rationale": item["rationale"],
            })
        })
        .collect();
    f.submit_decision_as(
        f.owner,
        decision_id,
        "approve-folds-1",
        "approve",
        json!({"items": [], "folds": approved_folds}),
    )
    .await
    .unwrap();

    let done = f.drive_run_until(pass_run, &["succeeded"]).await;
    assert_eq!(done, "succeeded");
    let rev_out = f.step_output(pass_run, "apply_review").await.unwrap();
    assert_eq!(rev_out["applied_folds"].as_array().unwrap().len(), 2);

    // Existing skill has revision #2 with decision_id; l1 and l2 are retired/folded into rev2.
    let (rev2_id, rev2_num, rev2_dec): (Uuid, i32, Option<Uuid>) = sqlx::query_as(
        "SELECT sr.id, sr.number, sr.decision_id \
           FROM skills AS s \
           JOIN skill_revisions AS sr ON sr.id = s.current_revision_id \
          WHERE s.company_id = $1 AND s.id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(existing_skill_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(rev2_num, 2);
    assert_eq!(rev2_dec, Some(decision_id));

    for lid in [l1.id, l2.id] {
        let (st, reason, folded_into): (String, Option<String>, Option<Uuid>) = sqlx::query_as(
            "SELECT state, retired_reason, folded_into FROM learnings WHERE company_id = $1 AND id = $2",
        )
        .bind(f.company.as_uuid())
        .bind(lid.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(st, "retired");
        assert_eq!(reason.as_deref(), Some("folded"));
        assert_eq!(folded_into, Some(rev2_id));
    }

    // New skill created, attached to D, decision_id set, l3 folded into its rev1.
    let (new_skill_id, new_rev_id, new_dec): (Uuid, Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT s.id, sr.id, sr.decision_id \
           FROM skills AS s \
           JOIN skill_revisions AS sr ON sr.id = s.current_revision_id \
          WHERE s.company_id = $1 AND s.slug = 'sepa-payouts'",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(new_dec, Some(decision_id));
    let l3_folded: Option<Uuid> =
        sqlx::query_scalar("SELECT folded_into FROM learnings WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(l3.id.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(l3_folded, Some(new_rev_id));
    let attached_new: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM layer_skills WHERE company_id = $1 AND department_id = $2 AND skill_id = $3)",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .bind(new_skill_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(attached_new);

    // Cross-unit ancestor skill overwrite refusal: child-dept manager attaches root skill to child
    // and attempts to fold a child learning into the root-owned skill -> refused Forbidden.
    let (child_mgr, child_mgr_p) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            child.id,
            DepartmentRoleAssignment {
                principal: child_mgr_p,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let (root_skill_id, root_rev_id) = f
        .create_skill(f.root, "company-root-skill", "Company-wide instructions.")
        .await;
    f.skills
        .attach_layer_skill(
            child_mgr,
            f.company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: child.id.as_uuid(),
            },
            root_skill_id,
        )
        .await
        .unwrap();
    let child_l = f
        .learning
        .add_manual(
            child_mgr,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: child.id,
                },
                kind: LearningKind::Rule,
                text: "EU invoices require IBAN.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let ancestor_err = f
        .learning
        .fold_manual(
            child_mgr,
            f.company,
            FoldLearningsInput {
                scope: LearningScope::Department {
                    department_id: child.id,
                },
                target: FoldTarget::Existing {
                    skill_id: root_skill_id,
                    expected_revision_id: root_rev_id,
                },
                instructions: "Hijacked root instructions.".into(),
                absorbs: vec![child_l.id],
            },
        )
        .await
        .expect_err("child manager must not overwrite ancestor-owned skill");
    assert!(
        matches!(ancestor_err, AppError::Forbidden(_)),
        "expected Forbidden for ancestor skill overwrite, got {ancestor_err:?}"
    );

    // Skill deletion clears folded_into via ON DELETE SET NULL (folded_into) while preserving
    // the retired learning row and continuing to reject manual mutations on retired rows.
    f.skills
        .delete_company(f.owner, f.company.as_uuid(), existing_skill_id)
        .await
        .unwrap();
    let (st_after, reason_after, folded_after): (String, Option<String>, Option<Uuid>) =
        sqlx::query_as(
            "SELECT state, retired_reason, folded_into FROM learnings WHERE company_id = $1 AND id = $2",
        )
        .bind(f.company.as_uuid())
        .bind(l1.id.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(st_after, "retired");
    assert_eq!(reason_after.as_deref(), Some("folded"));
    assert_eq!(folded_after, None);

    let manual_edit =
        sqlx::query("UPDATE learnings SET text = 'tampered' WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(l1.id.as_uuid())
            .execute(f.pool())
            .await;
    assert!(
        manual_edit.is_err(),
        "retired learnings must remain immutable after folded_into cascade"
    );
}

/// 2. Concurrent race: fold vs manual retire on one absorbed learning (`Barrier`) resolves
///    cleanly without deadlock, and folding a retired learning is refused whole with `learning.changed`.
#[tokio::test]
async fn learning_fold_races_manual_retire_refused_whole() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("RaceRetire", "race-retire", None).await;
    let (skill_id, rev1_id) = f.create_skill(dept.id, "race-retire-skill", "Base.").await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept.id.as_uuid(),
            },
            skill_id,
        )
        .await
        .unwrap();
    let l1 = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Rule one.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let l2 = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Rule two.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();

    let barrier = Arc::new(Barrier::new(2));
    let (u1, u2) = (f.learning.clone(), f.learning.clone());
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let (company, owner, dept_id, l1_id, l2_id) = (f.company, f.owner, dept.id, l1.id, l2.id);

    let (fold_res, retire_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            u1.fold_manual(
                owner,
                company,
                FoldLearningsInput {
                    scope: LearningScope::Department {
                        department_id: dept_id,
                    },
                    target: FoldTarget::Existing {
                        skill_id,
                        expected_revision_id: rev1_id,
                    },
                    instructions: "Folded instructions.".into(),
                    absorbs: vec![l1_id, l2_id],
                },
            )
            .await
        }),
        tokio::spawn(async move {
            b2.wait().await;
            u2.retire_manual(owner, company, l1_id, None).await
        }),
    );
    let fold_out = fold_res.unwrap();
    let retire_out = retire_res.unwrap();
    match (fold_out, retire_out) {
        (Err(AppError::Conflict(msg)), Ok(_)) => {
            assert!(msg.contains(LEARNING_CHANGED_CODE), "got {msg}");
            // Whole fold refused: l2 is STILL active and skill STILL at rev1!
            let l2_state: String =
                sqlx::query_scalar("SELECT state FROM learnings WHERE company_id = $1 AND id = $2")
                    .bind(f.company.as_uuid())
                    .bind(l2.id.as_uuid())
                    .fetch_one(f.pool())
                    .await
                    .unwrap();
            assert_eq!(l2_state, "active");
            let cur_rev: Uuid = sqlx::query_scalar(
                "SELECT current_revision_id FROM skills WHERE company_id = $1 AND id = $2",
            )
            .bind(f.company.as_uuid())
            .bind(skill_id)
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert_eq!(cur_rev, rev1_id);
        }
        (Ok(_), Err(_)) => {
            // Fold won first: verify deterministic refusal on a fresh retired pair as well.
            let l3 = f
                .learning
                .add_manual(
                    f.owner,
                    f.company,
                    AddLearning {
                        scope: LearningScope::Department {
                            department_id: dept.id,
                        },
                        kind: LearningKind::Rule,
                        text: "Rule three.".into(),
                        label: None,
                        access_level: AccessLevel::PUBLIC,
                    },
                )
                .await
                .unwrap();
            let l4 = f
                .learning
                .add_manual(
                    f.owner,
                    f.company,
                    AddLearning {
                        scope: LearningScope::Department {
                            department_id: dept.id,
                        },
                        kind: LearningKind::Rule,
                        text: "Rule four.".into(),
                        label: None,
                        access_level: AccessLevel::PUBLIC,
                    },
                )
                .await
                .unwrap();
            f.learning
                .retire_manual(f.owner, f.company, l3.id, None)
                .await
                .unwrap();
            let cur_rev: Uuid = sqlx::query_scalar(
                "SELECT current_revision_id FROM skills WHERE company_id = $1 AND id = $2",
            )
            .bind(f.company.as_uuid())
            .bind(skill_id)
            .fetch_one(f.pool())
            .await
            .unwrap();
            let err = f
                .learning
                .fold_manual(
                    f.owner,
                    f.company,
                    FoldLearningsInput {
                        scope: LearningScope::Department {
                            department_id: dept.id,
                        },
                        target: FoldTarget::Existing {
                            skill_id,
                            expected_revision_id: cur_rev,
                        },
                        instructions: "Must refuse whole.".into(),
                        absorbs: vec![l3.id, l4.id],
                    },
                )
                .await
                .unwrap_err();
            assert!(err.to_string().contains(LEARNING_CHANGED_CODE));
            let l4_state: String =
                sqlx::query_scalar("SELECT state FROM learnings WHERE company_id = $1 AND id = $2")
                    .bind(f.company.as_uuid())
                    .bind(l4.id.as_uuid())
                    .fetch_one(f.pool())
                    .await
                    .unwrap();
            assert_eq!(l4_state, "active");
        }
        other => panic!("expected mutually exclusive fold vs manual retire, got {other:?}"),
    }
}

/// 3. Concurrent race: fold vs skill edit on the same skill (`Barrier`) — exactly one wins,
///    zero deadlocks (global lock order `skills FOR UPDATE` before `learnings FOR UPDATE`),
///    and stale `expected_revision_id` refuses whole fold with `learning.changed`.
#[tokio::test]
async fn learning_fold_races_skill_edit_refused_whole() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("RaceEdit", "race-edit", None).await;
    let (skill_id, rev1_id) = f.create_skill(dept.id, "race-edit-skill", "Base v1.").await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept.id.as_uuid(),
            },
            skill_id,
        )
        .await
        .unwrap();
    let l1 = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Rule alpha.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();

    let barrier = Arc::new(Barrier::new(2));
    let (u1, s2) = (f.learning.clone(), f.skills.clone());
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let (company, owner, dept_id, l1_id) = (f.company, f.owner, dept.id, l1.id);

    let (fold_res, edit_res) = tokio::join!(
        tokio::spawn(async move {
            b1.wait().await;
            u1.fold_manual(
                owner,
                company,
                FoldLearningsInput {
                    scope: LearningScope::Department {
                        department_id: dept_id,
                    },
                    target: FoldTarget::Existing {
                        skill_id,
                        expected_revision_id: rev1_id,
                    },
                    instructions: "Folded v2.".into(),
                    absorbs: vec![l1_id],
                },
            )
            .await
        }),
        tokio::spawn(async move {
            b2.wait().await;
            s2.update_company(
                owner,
                company.as_uuid(),
                skill_id,
                rev1_id,
                SkillWrite {
                    access_level: None,
                    slug: "race-edit-skill".into(),
                    name: "Skill race-edit-skill".into(),
                    description: "Updated".into(),
                    instructions: "Manual edit v2.".into(),
                    files: None,
                    required_tools: None,
                    created_by: None,
                },
            )
            .await
        }),
    );
    let fold_out = fold_res.unwrap();
    let edit_out = edit_res.unwrap();
    assert!(
        fold_out.is_ok() ^ edit_out.is_ok(),
        "exactly one of fold ({fold_out:?}) or skill edit ({edit_out:?}) must win"
    );
    if let Err(AppError::Conflict(msg)) = &fold_out {
        assert!(msg.contains(LEARNING_CHANGED_CODE), "got {msg}");
        let l1_state: String =
            sqlx::query_scalar("SELECT state FROM learnings WHERE company_id = $1 AND id = $2")
                .bind(f.company.as_uuid())
                .bind(l1.id.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
        assert_eq!(l1_state, "active");
    } else {
        // Edit lost — verify stale expected_revision_id deterministically fails with learning.changed.
        let l2 = f
            .learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept.id,
                    },
                    kind: LearningKind::Rule,
                    text: "Rule beta.".into(),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        let err = f
            .learning
            .fold_manual(
                f.owner,
                f.company,
                FoldLearningsInput {
                    scope: LearningScope::Department {
                        department_id: dept.id,
                    },
                    target: FoldTarget::Existing {
                        skill_id,
                        expected_revision_id: rev1_id, // stale!
                    },
                    instructions: "Should fail stale.".into(),
                    absorbs: vec![l2.id],
                },
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains(LEARNING_CHANGED_CODE));
        let l2_state: String =
            sqlx::query_scalar("SELECT state FROM learnings WHERE company_id = $1 AND id = $2")
                .bind(f.company.as_uuid())
                .bind(l2.id.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
        assert_eq!(l2_state, "active");
    }
}

/// 4. Manual fold (no decision_id), cap-reached manual UI CTA link to Fold, and auto-mode
///    cap-reached `add` routing to `needs_review` with `reason = "fold_needed"`.
#[tokio::test]
async fn learning_fold_manual_fold_and_cap_link() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("DeskCap", "desk-cap", None).await;
    let desk = f.create_desk(dept.id, "Capped Desk", false).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    f.set_desk_mode(f.owner, desk, Some(LearningMode::Auto))
        .await;

    // Fill desk to MAX_DESK_RULES (10).
    let mut ids = Vec::new();
    for i in 0..limits::MAX_DESK_RULES {
        let row = f
            .learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Desk { channel_id: desk },
                    kind: LearningKind::Rule,
                    text: format!("Desk rule #{i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        ids.push(row.id);
    }

    // 11th manual add hits CAP_REACHED_CODE, and desk_learning_card renders the Fold link.
    let err = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Desk { channel_id: desk },
                kind: LearningKind::Rule,
                text: "Overflow rule".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap_err();
    let err_msg = err.to_string();
    assert!(err_msg.contains(CAP_REACHED_CODE), "got {err_msg}");
    let overview = f
        .learning
        .desk_overview(f.owner, f.company, desk)
        .await
        .unwrap();
    let html = pages::desk_learning_card(
        f.company.as_uuid(),
        &overview,
        pages::LearningPanelFeedback {
            error: Some(&err_msg),
            ..Default::default()
        },
    );
    assert!(html.contains("Fold learnings into a skill"));
    assert!(html.contains(&format!("/ui/channels/{desk}/learnings/fold")));

    // Auto-mode learning.apply on this capped desk routes `add` to needs_review with reason="fold_needed".
    let (_, src_run) = f.create_source_run(dept.id, desk, "cap-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Another desk rule",
            AccessLevel::PUBLIC,
            "pending",
            None,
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
                "with": {"max_signals": {"literal": 5}},
                "routes": {"success": "apply"}
            },
            "apply": {
                "type": "learning.apply",
                "with": {
                    "changes": {"literal": [{
                        "op": "add",
                        "scope": {"kind": "desk", "channel_id": desk.to_string()},
                        "kind": "rule",
                        "text": "11th auto rule",
                        "level": 0,
                        "sources": [sig.to_string()],
                        "rationale": "overflow"
                    }]},
                    "handled": {"literal": []}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 65536}
    });
    let pass = f
        .publish_and_bind(f.owner, dept.id, desk, wf_src, f.owner)
        .await;
    super::learning_pass_tests::register_test_pass(f.pool(), f.company, dept.id, pass).await;
    let (_, _, binding) = pass;
    let run = f
        .admit_binding(f.owner, binding, desk, json!({}), "cap-auto-run")
        .await;
    f.drive_run_until(run, &["succeeded"]).await;
    let apply_out = f.step_output(run, "apply").await.unwrap();
    assert_eq!(apply_out["applied"].as_array().unwrap().len(), 0);
    let nr = apply_out["needs_review"].as_array().unwrap();
    assert_eq!(nr.len(), 1);
    assert_eq!(nr[0]["reason"], FOLD_NEEDED_REASON);

    // Manual fold creates a new skill (decision_id = NULL) and frees slots on the desk.
    let fold = f
        .learning
        .fold_manual(
            f.owner,
            f.company,
            FoldLearningsInput {
                scope: LearningScope::Desk { channel_id: desk },
                target: FoldTarget::New {
                    slug: "capped-desk-handbook".into(),
                    name: "Capped Desk Handbook".into(),
                    description: "Folded desk rules".into(),
                },
                instructions: "Consolidated rules 0..3.".into(),
                absorbs: ids[0..4].to_vec(),
            },
        )
        .await
        .unwrap();
    assert_eq!(fold.revision_number, 1);
    assert_eq!(fold.retired_learnings.len(), 4);
    let dec_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT decision_id FROM skill_revisions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(fold.revision_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(dec_id, None);
}

/// 5. `run_practices` exactness for both `Tools` (`agent.run`) and `ModelOnly` (`ai.classify`),
///    run-view reconstruction, cascade deletion with executions, and viewer access / admin-link
///    gating on `learning_recent_use` and `skill_revision_recent_use`.
#[tokio::test]
async fn learning_fold_run_practices_matches_prepared_and_recent_use_scoping() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Ops", "ops", None).await;
    let public_desk = f.create_desk(dept.id, "Ops Public", true).await;
    let private_desk = f.create_desk(dept.id, "Ops Secret", false).await;

    // A PUBLIC-clearance lead of Ops reads its learnings (management read); recent use then
    // hides any run above the viewer's clearance.
    let (member_id, member_p) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: member_p,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();

    // Create a department rule + department skill attached to Ops.
    let dept_rule = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: dept.id,
                },
                kind: LearningKind::Rule,
                text: "Always tag priority incidents.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let (dept_skill_id, dept_rev_id) = f
        .create_skill(dept.id, "ops-triage", "Triage incidents by severity.")
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept.id.as_uuid(),
            },
            dept_skill_id,
        )
        .await
        .unwrap();

    // Setting a department mode provisions its learning pass and analyst agent.
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst_id) = f.pass_binding_and_analyst(dept.id).await;
    let analyst_key = f.agent_key(analyst_id).await;

    // Publish a workflow with BOTH `ai.classify` (ModelOnly) AND `agent.run` (Tools)!
    let wf_src = json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object"},
        "parameter_schema": {"type": "object"},
        "output_schema": {"type": "string"},
        "resources": [],
        "entry": "classify_step",
        "steps": {
            "classify_step": {
                "type": "ai.classify",
                "with": {
                    "agent": {"literal": analyst_key},
                    "context": {"literal": {"ticket": "Classify this ticket."}},
                    "output_schema": {"literal": {"type": "string", "enum": ["sev1", "sev2"]}}
                },
                "routes": {"success": "handle_step"}
            },
            "handle_step": {
                "type": "agent.run",
                "with": {
                    "agent": {"literal": analyst_key},
                    "context": {"literal": {"ticket": "Handle ticket."}},
                    "output_schema": {"literal": {"type": "string"}}
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 10, "max_context_bytes": 65536}
    });

    let (pub_wf, _, pub_binding) = f
        .publish_and_bind(f.owner, dept.id, public_desk, wf_src.clone(), f.owner)
        .await;
    // Model-only steps take step-scope practices only (01 C1, 04): department rules and skills
    // reach `agent.run` alone, so the classifier gets its own step rule and step skill.
    let step_rule = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: pub_wf,
                    step_key: "classify_step".into(),
                },
                kind: LearningKind::Rule,
                text: "Sev1 means customer-facing outage.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let (step_skill_id, step_rev_id) = f
        .create_skill(dept.id, "classify-guide", "Classify by customer impact.")
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Step {
                workflow_id: pub_wf.as_uuid(),
                step_key: "classify_step".into(),
            },
            step_skill_id,
        )
        .await
        .unwrap();
    let (_, _, priv_binding) = f
        .publish_and_bind(f.owner, dept.id, private_desk, wf_src, f.owner)
        .await;

    let llm = scripted_llm(vec![
        LlmTurn::text("\"sev1\""),
        LlmTurn::text("\"Handled public ticket.\""),
        LlmTurn::text("\"sev2\""),
        LlmTurn::text("\"Handled secret ticket.\""),
    ])
    .await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);

    sqlx::raw_sql(
        "CREATE TABLE practice_insert_probe (execution_id uuid NOT NULL);
         CREATE FUNCTION count_practice_insert() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             INSERT INTO practice_insert_probe SELECT DISTINCT execution_id FROM inserted;
             RETURN NULL;
         END $$;
         CREATE TRIGGER count_practice_insert AFTER INSERT ON run_practices
           REFERENCING NEW TABLE AS inserted FOR EACH STATEMENT EXECUTE FUNCTION count_practice_insert();",
    ).execute(f.pool()).await.unwrap();

    let pub_run = f
        .admit_binding(f.owner, pub_binding, public_desk, json!({}), "rp-pub")
        .await;
    f.drive_run_until(pub_run, &["succeeded"]).await;
    let priv_run = f
        .admit_binding(f.owner, priv_binding, private_desk, json!({}), "rp-priv")
        .await;
    f.drive_run_until(priv_run, &["succeeded"]).await;
    assert_eq!(llm.finish().await.unwrap(), 4);
    let probe: Vec<Uuid> =
        sqlx::query_scalar("SELECT execution_id FROM practice_insert_probe ORDER BY execution_id")
            .fetch_all(f.pool())
            .await
            .unwrap();
    let executions: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT execution_id FROM run_practices ORDER BY execution_id")
            .fetch_all(f.pool())
            .await
            .unwrap();
    assert_eq!(
        executions.len(),
        3,
        "the private classifier has no attached practices"
    );
    assert_eq!(
        probe, executions,
        "each nonempty freeze executes one INSERT statement"
    );

    // Verify run_practices recorded a learning and a skill revision on BOTH classify_step
    // (ModelOnly, step scope only) AND handle_step (Tools, department chain).
    let rows: Vec<(String, Option<Uuid>, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT we.step_id, rp.learning_id, rp.skill_revision_id, rp.layer \
           FROM run_practices AS rp \
           JOIN workflow_executions AS we \
             ON we.company_id = rp.company_id AND we.run_id = rp.run_id AND we.id = rp.execution_id \
          WHERE rp.company_id = $1 AND rp.run_id = $2 \
          ORDER BY we.step_id, rp.layer",
    )
    .bind(f.company.as_uuid())
    .bind(pub_run.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert!(
        rows.iter()
            .any(|(s, l, _, _)| s == "classify_step" && *l == Some(step_rule.id.as_uuid())),
        "ModelOnly step must record learning in run_practices: {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(s, _, sr, _)| s == "classify_step" && *sr == Some(step_rev_id)),
        "ModelOnly step must record skill revision in run_practices: {rows:?}"
    );
    assert!(
        !rows.iter().any(|(s, l, sr, _)| s == "classify_step"
            && (*l == Some(dept_rule.id.as_uuid()) || *sr == Some(dept_rev_id))),
        "ModelOnly step must not record department practices: {rows:?}"
    );
    // Exactness: each step's rows are exactly what its prepared document followed, so an extra
    // or mis-layered row fails (plan 05 "run_practices matches the prepared document").
    let set_of = |step: &str| -> BTreeSet<(Option<Uuid>, Option<Uuid>, String)> {
        rows.iter()
            .filter(|(s, ..)| s == step)
            .map(|(_, l, sr, layer)| (*l, *sr, layer.clone()))
            .collect()
    };
    assert_eq!(
        set_of("classify_step"),
        BTreeSet::from([
            (Some(step_rule.id.as_uuid()), None, "step".to_owned()),
            (None, Some(step_rev_id), "step".to_owned()),
        ]),
        "{rows:?}"
    );
    assert_eq!(
        set_of("handle_step"),
        BTreeSet::from([
            (Some(dept_rule.id.as_uuid()), None, "department".to_owned()),
            (None, Some(dept_rev_id), "department".to_owned()),
        ]),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(s, l, _, _)| s == "handle_step" && *l == Some(dept_rule.id.as_uuid())),
        "Tools step must record learning in run_practices: {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(s, _, sr, _)| s == "handle_step" && *sr == Some(dept_rev_id)),
        "Tools step must record skill revision in run_practices: {rows:?}"
    );

    // Run views reconstruct practices & skills from run_practices!
    let classify_exec: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_executions \
          WHERE company_id = $1 AND run_id = $2 AND step_id = 'classify_step' \
          ORDER BY activation DESC LIMIT 1",
    )
    .bind(f.company.as_uuid())
    .bind(pub_run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let classify_view = f
        .persistence
        .step_view(
            RunReadScope {
                company: f.company,
                run: pub_run,
                viewer: f.actor(f.owner),
            },
            classify_exec,
        )
        .await
        .unwrap()
        .unwrap();
    assert!(!classify_view.practices.is_empty());
    assert_eq!(classify_view.skills.mode, SkillRenderMode::Inline);
    assert_eq!(classify_view.skills.items.len(), 1);
    assert_eq!(classify_view.skills.items[0].revision_id, step_rev_id);

    // Recent-use scoping: the Ops lead reaches both desks, so both runs count until the private
    // run's content rises above the lead's PUBLIC clearance. Owner always sees both and gets run
    // links; the lead (not a company admin) never does.
    let lead_before = f
        .learning
        .learning_recent_use(member_id, f.company, dept_rule.id, 10)
        .await
        .unwrap();
    assert_eq!(lead_before.run_count, 2);
    assert_eq!(lead_before.hidden_count, 0);
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET content_level = 3 WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(priv_run.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let owner_usage = f
        .learning
        .learning_recent_use(f.owner, f.company, dept_rule.id, 10)
        .await
        .unwrap();
    assert_eq!(owner_usage.run_count, 2);
    assert_eq!(owner_usage.hidden_count, 0);
    assert!(owner_usage.can_open_runs);
    let owner_html = pages::practice_recent_use_fragment(f.company.as_uuid(), &owner_usage);
    assert!(owner_html.contains("/ui/workflow-runs?company_id="));

    let member_usage = f
        .learning
        .learning_recent_use(member_id, f.company, dept_rule.id, 10)
        .await
        .unwrap();
    assert_eq!(member_usage.run_count, 1);
    assert_eq!(member_usage.hidden_count, 1);
    assert!(!member_usage.can_open_runs);
    assert_eq!(member_usage.runs.len(), 1);
    assert_eq!(member_usage.runs[0].run_id, pub_run.as_uuid());
    let member_html = pages::practice_recent_use_fragment(f.company.as_uuid(), &member_usage);
    assert!(
        !member_html.contains("/ui/workflow-runs"),
        "non-admin must not get admin-only /ui/workflow-runs href: {member_html}"
    );
    assert!(member_html.contains("1 not shown above your access"));

    // Skill revision recent use matches identically for owner.
    let rev_map = f
        .learning
        .skill_revision_recent_use(f.owner, f.company, dept_skill_id, &[dept_rev_id])
        .await
        .unwrap();
    let rev_usage = rev_map.get(&dept_rev_id).unwrap();
    assert_eq!(rev_usage.run_count, 2);
    assert_eq!(rev_usage.hidden_count, 0);
    assert!(rev_usage.can_open_runs);
    assert!(!rev_usage.truncated);

    // Viewing usage needs the read the underlying record needs (`FBL-P05-B1-F1`): the Ops lead
    // manages the skill's unit; a high-clearance member who manages nothing gets NotFound for
    // both the skill revision and the department learning.
    f.learning
        .skill_revision_recent_use(member_id, f.company, dept_skill_id, &[dept_rev_id])
        .await
        .unwrap();
    let (outsider, _) = f.add_member(AccessLevel::MAX).await;
    assert!(matches!(
        f.learning
            .skill_revision_recent_use(outsider, f.company, dept_skill_id, &[dept_rev_id])
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.learning
            .learning_recent_use(outsider, f.company, dept_rule.id, 10)
            .await,
        Err(AppError::NotFound(_))
    ));

    // `run_practices` cascades with the run: retire the private run through production storage
    // retention (no replica mode) and its rows are gone while the other run's remain.
    let count_for = |run: RunId| {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*)::bigint FROM run_practices WHERE company_id = $1 AND run_id = $2",
        )
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(f.pool())
    };
    // The private workflow has no step practices: only `handle_step`'s department rule + skill.
    assert_eq!(count_for(priv_run).await.unwrap(), 2);
    let old = Utc::now() - chrono::Duration::days(100);
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET finished_at = $3 WHERE company_id = $1 AND id = $2")
        .bind(f.company.as_uuid())
        .bind(priv_run.as_uuid())
        .bind(old)
        .execute(&mut *tx)
        .await
        .unwrap();
    // Retained history pins an `agent.run` source run; expire its payload first, writing what
    // `agent_history_retention` writes.
    sqlx::query(
        "UPDATE agent_history_exchanges SET payload_retained = false, \
                payload_expired_at = clock_timestamp(), output = NULL, frozen_preparation = NULL \
          WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(priv_run.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let retired = f
        .persistence
        .retire_tree(RetentionRoot {
            finished_at: old,
            company: f.company,
            run: priv_run,
        })
        .await
        .unwrap();
    assert!(retired.is_some(), "the private run must retire");
    assert_eq!(count_for(priv_run).await.unwrap(), 0);
    assert_eq!(count_for(pub_run).await.unwrap(), 4);
}

/// 6. Effectiveness metrics (`runs_with`, `signals_after`, `idle`), 0-signal `fold_due` pass
///    readiness + editable-only `fold_skills` (`N2`), empty-`sources` idle retire (`F7`), and
///    viewer-gated `Open draft` notes on `LearningReviewView` (`F4`).
#[tokio::test]
async fn learning_fold_effectiveness_counts_idle_and_review_view() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Support", "support", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let desk = f.pass_desk(dept.id).await;

    // Attach 1 D-owned skill AND 1 root-owned skill to dept.
    let (dept_skill_id, _) = f
        .create_skill(dept.id, "support-owned", "Owned by support.")
        .await;
    let (root_skill_id, _) = f
        .create_skill(f.root, "root-shared", "Owned by root.")
        .await;
    for sid in [dept_skill_id, root_skill_id] {
        f.skills
            .attach_layer_skill(
                f.owner,
                f.company.as_uuid(),
                LayerSkillTarget::Department {
                    department_id: dept.id.as_uuid(),
                },
                sid,
            )
            .await
            .unwrap();
    }

    // Add 9 active department rules (9 / MAX_DEPARTMENT_RULES 12 = 75% -> fold_due = true).
    assert!(limits::is_fold_due(9, limits::MAX_DEPARTMENT_RULES));
    assert!(!limits::is_fold_due(8, limits::MAX_DEPARTMENT_RULES));
    let mut rule_ids = Vec::new();
    for i in 0..9 {
        let row = f
            .learning
            .add_manual(
                f.owner,
                f.company,
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept.id,
                    },
                    kind: LearningKind::Rule,
                    text: format!("Support rule #{i}"),
                    label: None,
                    access_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        rule_ids.push(row.id);
    }

    // Backdate a step learning >90d on a workflow step that has 0 runs -> idle = true.
    let (src_wf, src_run) = f.create_source_run(dept.id, desk, "eff-src").await;
    let idle_step_learning = Uuid::new_v4();
    let mut tx = f.pool().begin().await.unwrap();
    // Model steps removed by later versions can retain a historical active learning.
    sqlx::query(
        "INSERT INTO learnings (id, company_id, workflow_id, scope, step_key, kind,
                               text, origin, created_by, created_at)
         VALUES ($1,$2,$3,'step','unused_step','rule','Old unused step rule.',
                 'manual',$4,clock_timestamp()-interval '100 days')",
    )
    .bind(idle_step_learning)
    .bind(f.company.as_uuid())
    .bind(src_wf.as_uuid())
    .bind(
        serde_json::to_value(crate::entities::creation::CreationProvenance::user(f.owner)).unwrap(),
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    // An old department rule no run followed, in a department that had runs: not idle (the
    // scope ran), whatever its own `run_practices` say (`FBL-P05-B1-F7`).
    sqlx::query(
        "UPDATE learnings SET created_at = clock_timestamp() - interval '100 days' \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(rule_ids[1].as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // 0-signal pass with fold_due == true must return state="ready" and ONLY dept_skill_id in fold_skills!
    let pass0 = f.admit_pass(f.owner, dept.id, "eff-pass-0sig").await;
    let claim0 = f.first_claim(pass0).await;
    let gather0 = f.persistence.gather(&claim0).await.unwrap();
    for field in ["runs_with", "signals_after", "idle"] {
        assert!(
            gather0["learnings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get(field).is_none())
        );
    }
    assert_eq!(
        gather0["state"], "ready",
        "fold_due must proceed with 0 signals"
    );
    assert_eq!(gather0["caps"]["department_rules"]["fold_due"], true);
    let fold_skills = gather0["fold_skills"].as_array().unwrap();
    assert_eq!(fold_skills.len(), 1);
    assert_eq!(fold_skills[0]["skill_id"], dept_skill_id.to_string());
    assert!(
        !fold_skills
            .iter()
            .any(|s| s["skill_id"] == root_skill_id.to_string()),
        "ancestor-owned skill must not appear in fold_skills"
    );
    // Clear active pass lock so next pass can run.
    sqlx::query(
        "UPDATE departments SET learning_pass_run_id = NULL WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(dept.id.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();

    let mut used_runs = vec![src_run];
    for index in 1..5 {
        let (_, run) = f
            .create_source_run(dept.id, desk, &format!("eff-run-{index}"))
            .await;
        used_runs.push(run);
    }
    for run in &used_runs {
        sqlx::query(
            "INSERT INTO run_practices (company_id, run_id, execution_id, learning_id, layer)
             SELECT company_id, run_id, id, $3, 'department'
               FROM workflow_executions WHERE company_id = $1 AND run_id = $2
              ORDER BY activation LIMIT 1",
        )
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .bind(rule_ids[0].as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    }
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            Some(src_wf),
            Some("step1"),
            "Rule 0 did not stop the issue",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let duplicate = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            Some(src_wf),
            Some("step1"),
            "Rule 0 also missed the other case",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    // Explicit department feedback wins over the populated step identity.
    sqlx::query("UPDATE learning_signals SET scope_hint = 'department' WHERE id = ANY($1)")
        .bind([sig, duplicate].as_slice())
        .execute(f.pool())
        .await
        .unwrap();
    let other_scope = f
        .insert_signal(
            dept.id,
            desk,
            used_runs[1],
            None,
            None,
            "Desk-only feedback",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    sqlx::query("UPDATE learning_signals SET scope_hint = 'desk' WHERE id = $1")
        .bind(other_scope)
        .execute(f.pool())
        .await
        .unwrap();

    // Run full learning-review pass proposing:
    // - edit on rule_ids[0] (one matching run out of five),
    // - retire with EMPTY sources: [] on idle_step_learning (allowed per F7!),
    // - structured note pointing to src_wf.
    let (_, analyst_id) = f.pass_binding_and_analyst(dept.id).await;
    let proposal = json!({
        "choice": "propose_changes",
        "data": {
            "changes": [
                {
                    "op": "edit",
                    "target": rule_ids[0].as_uuid().to_string(),
                    "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                    "kind": "rule",
                    "text": "Support rule #0 — clarified",
                    "level": 0,
                    "sources": [sig.to_string()],
                    "rationale": "Clarify after signal"
                },
                {
                    "op": "retire",
                    "target": idle_step_learning.to_string(),
                    "scope": {"kind": "step", "workflow_id": src_wf.as_uuid().to_string(), "step_key": "unused_step"},
                    "kind": "rule",
                    "sources": [],
                    "rationale": "Idle for >90 days with zero runs"
                },
                {
                    "op": "retire",
                    "target": rule_ids[1].as_uuid().to_string(),
                    "scope": {"kind": "department", "department_id": dept.id.as_uuid().to_string()},
                    "kind": "rule",
                    "sources": [],
                    "rationale": "Never followed"
                }
            ],
            "folds": [],
            "handled": [],
            "notes": [{
                "text": "Consider simplifying step1 in this workflow.",
                "workflow_id": src_wf.as_uuid().to_string(),
                "step_key": "step1"
            }]
        }
    });
    let llm = scripted_llm(vec![LlmTurn::text(proposal.to_string())]).await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);

    let pass1 = f.admit_pass(f.owner, dept.id, "eff-pass-review").await;
    let st = f.drive_run_until(pass1, &["waiting"]).await;
    assert_eq!(st, "waiting");
    assert_eq!(llm.finish().await.unwrap(), 1);

    let decision_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(pass1.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();

    let late = f
        .insert_signal(
            dept.id,
            desk,
            used_runs[2],
            None,
            None,
            "Feedback captured after the pass",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    sqlx::query("UPDATE learning_signals SET scope_hint = 'department' WHERE id = $1")
        .bind(late)
        .execute(f.pool())
        .await
        .unwrap();

    // Owner (manages src_wf): sees live effectiveness counts AND Open draft href on structured note!
    let owner_lr = f
        .engine
        .services()
        .learning_review(f.company, f.actor(f.owner), DecisionId(decision_id))
        .await
        .unwrap()
        .expect("owner review view");
    assert_eq!(owner_lr.items.len(), 3);
    let edit_item = owner_lr.items.iter().find(|i| i.op == "edit").unwrap();
    assert_eq!(edit_item.runs_with, Some(5));
    assert_eq!(edit_item.runs_with_feedback, Some(1));
    assert!(!edit_item.idle);
    let retire_item = owner_lr
        .items
        .iter()
        .find(|i| i.target.as_deref() == Some(&idle_step_learning.to_string()))
        .unwrap();
    assert!(retire_item.idle);
    assert_eq!(retire_item.runs_with, None);
    assert_eq!(retire_item.runs_with_feedback, None);
    let old_rule_item = owner_lr
        .items
        .iter()
        .find(|i| i.target.as_deref() == Some(&rule_ids[1].as_uuid().to_string()))
        .unwrap();
    assert!(!old_rule_item.idle);
    assert_eq!(owner_lr.notes.len(), 1);
    let href = owner_lr.notes[0]
        .open_draft_href
        .as_deref()
        .expect("manager must receive Open draft href");
    assert!(href.contains(&format!("workflow_id={}", src_wf.as_uuid())));
    assert!(href.contains(&format!("note_decision_id={decision_id}")));
    assert!(href.contains("note_index=0"));

    // Non-manager reviewer: add a member as Reviewer on dept (does NOT manage src_wf) -> NO Open draft href!
    let (rev_user, rev_principal) = f.add_member(AccessLevel::PUBLIC).await;
    // Fixture only: the insert guard demands a provable member notice, which is not under test.
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO workflow_decision_reviewers \
           (company_id, reviewer_label, decision_id, ordinal, principal_id, notice_delivery_id, notice_opted_out) \
         VALUES ($1, 'reviewer', $2, 15, $3, NULL, true)",
    )
    .bind(f.company.as_uuid())
    .bind(decision_id)
    .bind(rev_principal.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let non_mgr_lr = f
        .engine
        .services()
        .learning_review(f.company, f.actor(rev_user), DecisionId(decision_id))
        .await
        .unwrap()
        .expect("reviewer view");
    assert_eq!(
        non_mgr_lr.notes[0].open_draft_href, None,
        "non-manager must NOT get Open draft href"
    );
}

/// 7. Publish `practice_moves`: `learning.label_missing` on both `ai.classify` and `decision.agent`,
///    label-only `Retire` preserving valid rules/examples/skills, removed-step `Move` superseding
///    learnings + re-pointing step skills + idempotent replay vs conflicting-moves rejection,
///    and unmoved orphans staying active/unrendered and resuming automatically when restored.
#[tokio::test]
async fn learning_fold_publish_moves_retires_label_missing_and_orphan_restoration() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Triage", "triage", None).await;
    // Setting a department mode provisions its learning pass and analyst agent.
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst_id) = f.pass_binding_and_analyst(dept.id).await;
    let analyst_key = f.agent_key(analyst_id).await;
    let wf = WorkflowId::new(Uuid::new_v4());
    let services = f.engine.services();
    let defs = services.definitions(vec![], vec![]);
    let target = DefinitionTarget {
        company: f.company,
        actor: f.actor(f.owner),
        workflow: wf,
    };

    let make_src = |triage_key: &str,
                    triage_labels: &[&str],
                    route_key: Option<&str>,
                    route_choices: &[&str]| {
        let mut steps = serde_json::Map::new();
        steps.insert(
            triage_key.to_owned(),
            json!({
                "type": "ai.classify",
                "with": {
                    "agent": {"literal": analyst_key},
                    "context": {"literal": {"ticket": "Classify."}},
                    "output_schema": {"literal": {"type": "string", "enum": triage_labels}}
                },
                "routes": {"success": route_key.unwrap_or("$end")}
            }),
        );
        if let Some(rk) = route_key {
            let mut choices = serde_json::Map::new();
            for c in route_choices {
                choices.insert((*c).to_owned(), json!("$end"));
            }
            steps.insert(
                rk.to_owned(),
                json!({
                    "type": "decision.agent",
                    "with": {
                        "agent": {"literal": analyst_key},
                        "context": {"literal": {"ticket": "Route."}},
                        "data_schema": {"literal": {"type": "string", "maxLength": 128}}
                    },
                    "routes": {"choices": choices}
                }),
            );
        }
        json!({
            "format_version": 1,
            "workflow_id": wf.as_uuid().to_string(),
            "input_schema": {"type": "object"},
            "parameter_schema": {"type": "object"},
            "output_schema": {"type": "object"},
            "resources": [],
            "entry": triage_key,
            "steps": steps,
            "limits": {"max_steps": 10, "max_context_bytes": 65536}
        })
        .to_string()
    };

    // v1: triage [billing, support, refund] -> route [escalate, resolve]
    let v1_src = make_src(
        "triage",
        &["billing", "support", "refund"],
        Some("route"),
        &["escalate", "resolve"],
    );
    defs.save(SaveDraft {
        target,
        expected: None,
        content: DraftContent {
            title: "Triage WF".into(),
            description: String::new(),
            source: v1_src,
        },
    })
    .await
    .unwrap();
    let v1 = VersionId::new(Uuid::new_v4());
    defs.publish(PublishDraft {
        target,
        expected: DraftRevision::new(1).unwrap(),
        version: v1,
        key: IdempotencyKey::parse("pm-pub-v1").unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();

    // Attach step learnings + step skill on `triage` and `route`.
    let triage_rule = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: wf,
                    step_key: "triage".into(),
                },
                kind: LearningKind::Rule,
                text: "Prefer billing when invoice is mentioned.".into(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let triage_ex_billing = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: wf,
                    step_key: "triage".into(),
                },
                kind: LearningKind::Example,
                text: "Charged twice on card".into(),
                label: Some("billing".into()),
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let triage_ex_refund = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: wf,
                    step_key: "triage".into(),
                },
                kind: LearningKind::Example,
                text: "Please refund my order".into(),
                label: Some("refund".into()),
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let route_ex_escalate = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: wf,
                    step_key: "route".into(),
                },
                kind: LearningKind::Example,
                text: "VIP outage reported".into(),
                label: Some("escalate".into()),
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let (step_skill_id, _) = f
        .create_skill(dept.id, "triage-guide", "Triage guide.")
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Step {
                workflow_id: wf.as_uuid(),
                step_key: "triage".into(),
            },
            step_skill_id,
        )
        .await
        .unwrap();

    // 7a. learning.label_missing on ai.classify Move (destination lacks "refund").
    let bad_classify_src = make_src(
        "triage_v2",
        &["billing", "support"],
        Some("route"),
        &["escalate", "resolve"],
    );
    defs.save(SaveDraft {
        target,
        expected: Some(DraftRevision::new(1).unwrap()),
        content: DraftContent {
            title: "Triage WF".into(),
            description: String::new(),
            source: bad_classify_src,
        },
    })
    .await
    .unwrap();
    let err_classify = defs
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(2).unwrap(),
            version: VersionId::new(Uuid::new_v4()),
            key: IdempotencyKey::parse("pm-bad-classify").unwrap(),
            practice_moves: vec![PracticeMove {
                from_step: "triage".into(),
                action: PracticeMoveAction::Move {
                    to_step: "triage_v2".into(),
                },
            }],
        })
        .await
        .err()
        .expect("expected learning.label_missing on ai.classify");
    assert!(
        format!("{err_classify:?}").contains(LEARNING_LABEL_MISSING_CODE),
        "expected learning.label_missing on ai.classify, got {err_classify:?}"
    );

    // 7b. learning.label_missing on decision.agent Move (destination lacks "escalate").
    let bad_decide_src = make_src(
        "triage",
        &["billing", "support", "refund"],
        Some("route_v2"),
        &["resolve"],
    );
    defs.save(SaveDraft {
        target,
        expected: Some(DraftRevision::new(2).unwrap()),
        content: DraftContent {
            title: "Triage WF".into(),
            description: String::new(),
            source: bad_decide_src,
        },
    })
    .await
    .unwrap();
    let err_decide = defs
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(3).unwrap(),
            version: VersionId::new(Uuid::new_v4()),
            key: IdempotencyKey::parse("pm-bad-decide").unwrap(),
            practice_moves: vec![PracticeMove {
                from_step: "route".into(),
                action: PracticeMoveAction::Move {
                    to_step: "route_v2".into(),
                },
            }],
        })
        .await
        .err()
        .expect("expected learning.label_missing on decision.agent");
    assert!(
        format!("{err_decide:?}").contains(LEARNING_LABEL_MISSING_CODE),
        "expected learning.label_missing on decision.agent, got {err_decide:?}"
    );

    // 7c. Label-only Retire on `triage` (drops "refund", keeps "billing" & "support"):
    // retires ONLY the "refund" example and preserves rule, "billing" example, and step skill!
    let v2_src = make_src(
        "triage",
        &["billing", "support"],
        Some("route"),
        &["escalate", "resolve"],
    );
    defs.save(SaveDraft {
        target,
        expected: Some(DraftRevision::new(3).unwrap()),
        content: DraftContent {
            title: "Triage WF".into(),
            description: String::new(),
            source: v2_src,
        },
    })
    .await
    .unwrap();
    defs.publish(PublishDraft {
        target,
        expected: DraftRevision::new(4).unwrap(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse("pm-pub-v2").unwrap(),
        practice_moves: vec![PracticeMove {
            from_step: "triage".into(),
            action: PracticeMoveAction::Retire { retire: true },
        }],
    })
    .await
    .unwrap();
    let (refund_state, refund_reason): (String, Option<String>) = sqlx::query_as(
        "SELECT state, retired_reason FROM learnings WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(triage_ex_refund.id.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(refund_state, "retired");
    assert_eq!(refund_reason.as_deref(), Some("orphan_retired"));
    for kept in [triage_rule.id, triage_ex_billing.id] {
        let st: String =
            sqlx::query_scalar("SELECT state FROM learnings WHERE company_id = $1 AND id = $2")
                .bind(f.company.as_uuid())
                .bind(kept.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
        assert_eq!(
            st, "active",
            "label-only retire must preserve valid rule/example"
        );
    }
    let skill_still_on_triage: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM layer_skills WHERE company_id = $1 AND workflow_id = $2 AND step_key = 'triage' AND skill_id = $3)",
    )
    .bind(f.company.as_uuid())
    .bind(wf.as_uuid())
    .bind(step_skill_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        skill_still_on_triage,
        "label-only retire must preserve step skill"
    );

    // 7d. Removed-step Move (`triage` -> `triage_new`) + idempotent retry equivalence check!
    let v3_src = make_src(
        "triage_new",
        &["billing", "support"],
        Some("route"),
        &["escalate", "resolve"],
    );
    defs.save(SaveDraft {
        target,
        expected: Some(DraftRevision::new(4).unwrap()),
        content: DraftContent {
            title: "Triage WF".into(),
            description: String::new(),
            source: v3_src,
        },
    })
    .await
    .unwrap();
    let v3_id = VersionId::new(Uuid::new_v4());
    let move_v3 = vec![PracticeMove {
        from_step: "triage".into(),
        action: PracticeMoveAction::Move {
            to_step: "triage_new".into(),
        },
    }];
    defs.publish(PublishDraft {
        target,
        expected: DraftRevision::new(5).unwrap(),
        version: v3_id,
        key: IdempotencyKey::parse("pm-pub-v3").unwrap(),
        practice_moves: move_v3.clone(),
    })
    .await
    .unwrap();
    // Exact idempotent replay succeeds!
    defs.publish(PublishDraft {
        target,
        expected: DraftRevision::new(5).unwrap(),
        version: v3_id,
        key: IdempotencyKey::parse("pm-pub-v3").unwrap(),
        practice_moves: move_v3,
    })
    .await
    .unwrap();
    // Same key with DIFFERENT practice_moves is rejected!
    let replay_mismatch = defs
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(5).unwrap(),
            version: v3_id,
            key: IdempotencyKey::parse("pm-pub-v3").unwrap(),
            practice_moves: Vec::new(),
        })
        .await;
    assert!(
        replay_mismatch.is_err(),
        "idempotent replay with mismatched practice_moves must be rejected"
    );

    // Verify learnings superseded onto triage_new & step skill moved to triage_new!
    let moved_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learnings \
          WHERE company_id = $1 AND workflow_id = $2 AND step_key = 'triage_new' \
            AND state = 'active' AND replaces_id IS NOT NULL",
    )
    .bind(f.company.as_uuid())
    .bind(wf.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(moved_count, 2);
    let moved_skill: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM layer_skills WHERE company_id = $1 AND workflow_id = $2 AND step_key = 'triage_new' AND skill_id = $3)",
    )
    .bind(f.company.as_uuid())
    .bind(wf.as_uuid())
    .bind(step_skill_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(moved_skill);

    // 7e. Unmoved orphan (`route` removed without practice_moves) stays active, is marked orphaned,
    // is excluded when labels don't match, and automatically applies again when restored in v5!
    let v4_src = make_src("triage_new", &["billing", "support"], None, &[]);
    defs.save(SaveDraft {
        target,
        expected: Some(DraftRevision::new(5).unwrap()),
        content: DraftContent {
            title: "Triage WF".into(),
            description: String::new(),
            source: v4_src.clone(),
        },
    })
    .await
    .unwrap();
    defs.publish(PublishDraft {
        target,
        expected: DraftRevision::new(6).unwrap(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse("pm-pub-v4").unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();
    let v4_steps = extract_model_step_labels_from_str(&v4_src);
    let wf_overview = f
        .learning
        .workflow_overview(f.owner, f.company, wf)
        .await
        .unwrap();
    let route_view = wf_overview
        .active
        .iter()
        .find(|l| l.id == route_ex_escalate.id)
        .expect("unmoved route learning must stay active");
    assert!(is_step_learning_orphaned(route_view, &v4_steps));

    // Confirm load_practices_on filters out examples whose label is not in allowed_labels.
    let mut conn = f.pool().acquire().await.unwrap();
    let empty_labels = BTreeSet::new();
    let filtered = crate::adapters::persistence::learning::load_practices_on(
        &mut conn,
        f.company,
        crate::adapters::persistence::learning::PracticeStep {
            kind: ModelStep::Decide,
            channel_id: None,
            workflow_id: wf,
            step_key: "route",
            allowed_labels: Some(&empty_labels),
        },
        AccessLevel::MAX,
    )
    .await
    .unwrap();
    assert!(filtered.is_empty(), "removed-label example must not load");

    // Publish v5 restoring `route` with ["escalate", "resolve"]: no longer orphaned and loads again!
    let v5_src = make_src(
        "triage_new",
        &["billing", "support"],
        Some("route"),
        &["escalate", "resolve"],
    );
    defs.save(SaveDraft {
        target,
        expected: Some(DraftRevision::new(6).unwrap()),
        content: DraftContent {
            title: "Triage WF".into(),
            description: String::new(),
            source: v5_src.clone(),
        },
    })
    .await
    .unwrap();
    defs.publish(PublishDraft {
        target,
        expected: DraftRevision::new(7).unwrap(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse("pm-pub-v5").unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();
    let v5_steps = extract_model_step_labels_from_str(&v5_src);
    assert!(!is_step_learning_orphaned(route_view, &v5_steps));
    let restored = crate::adapters::persistence::learning::load_practices_on(
        &mut conn,
        f.company,
        crate::adapters::persistence::learning::PracticeStep {
            kind: ModelStep::Decide,
            channel_id: None,
            workflow_id: wf,
            step_key: "route",
            allowed_labels: Some(&v5_steps["route"].labels),
        },
        AccessLevel::MAX,
    )
    .await
    .unwrap();
    assert_eq!(restored.groups.len(), 1);
    assert_eq!(restored.groups[0].entries.len(), 1);
    assert_eq!(
        restored.groups[0].entries[0].id,
        route_ex_escalate.id.as_uuid()
    );
}

/// 8. Publish `practice_moves` validation the gate promised (`FBL-P05-B1-F5`): duplicate
///    `from_step`, `from`/`to` overlap, and converging moves checked cumulatively against the
///    target's cap; and the p01 clearance rule on every path that retires or supersedes step
///    learnings (`FBL-P05-B1-F2`): publish moves/retires, orphan move and orphan retire.
#[tokio::test]
async fn learning_fold_publish_moves_validation_and_clearance() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Intake", "intake", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Review)
        .await;
    let (_, analyst_id) = f.pass_binding_and_analyst(dept.id).await;
    let analyst_key = f.agent_key(analyst_id).await;
    let wf = WorkflowId::new(Uuid::new_v4());
    let source = |steps: &[(&str, &[&str])]| {
        let mut map = serde_json::Map::new();
        for (index, (key, labels)) in steps.iter().enumerate() {
            let next = steps.get(index + 1).map_or("$end", |(next, _)| *next);
            map.insert(
                (*key).to_owned(),
                json!({
                    "type": "ai.classify",
                    "with": {
                        "agent": {"literal": analyst_key},
                        "context": {"literal": {"ticket": "Classify."}},
                        "output_schema": {"literal": {"type": "string", "enum": labels}}
                    },
                    "routes": {"success": next}
                }),
            );
        }
        json!({
            "format_version": 1,
            "workflow_id": wf.as_uuid().to_string(),
            "input_schema": {"type": "object"},
            "parameter_schema": {"type": "object"},
            "output_schema": {"type": "object"},
            "resources": [],
            "entry": steps[0].0,
            "steps": map,
            "limits": {"max_steps": 10, "max_context_bytes": 65536}
        })
        .to_string()
    };
    let services = f.engine.services();
    let defs = services.definitions(vec![], vec![]);
    let owner_target = DefinitionTarget {
        company: f.company,
        actor: f.actor(f.owner),
        workflow: wf,
    };
    defs.save(SaveDraft {
        target: owner_target,
        expected: None,
        content: DraftContent {
            title: "Intake".into(),
            description: String::new(),
            source: source(&[("a", &["x", "y"]), ("b", &["x", "y"]), ("c", &["x", "y"])]),
        },
    })
    .await
    .unwrap();
    // The Intake department manages the workflow, so its lead may publish it.
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_definitions SET managing_department_id = $3 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company.as_uuid())
    .bind(wf.as_uuid())
    .bind(dept.id.as_uuid())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    defs.publish(PublishDraft {
        target: owner_target,
        expected: DraftRevision::new(1).unwrap(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse("pv-v1").unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();

    // `a` holds 6 rules (one at level 3), `b` holds 5: 11 converging on `c` exceeds 10.
    let add_rule = |step: &'static str, text: String, level: AccessLevel| {
        f.learning.add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: wf,
                    step_key: step.into(),
                },
                kind: LearningKind::Rule,
                text,
                label: None,
                access_level: level,
            },
        )
    };
    let restricted = add_rule(
        "a",
        "Restricted rule on a".into(),
        AccessLevel::try_from(3).unwrap(),
    )
    .await
    .unwrap();
    for i in 0..5 {
        add_rule("a", format!("Rule a{i}"), AccessLevel::PUBLIC)
            .await
            .unwrap();
        add_rule("b", format!("Rule b{i}"), AccessLevel::PUBLIC)
            .await
            .unwrap();
    }
    const _: () = assert!(limits::MAX_STEP_RULES < 11);

    // v2 keeps only `c`, without label `y`.
    defs.save(SaveDraft {
        target: owner_target,
        expected: Some(DraftRevision::new(1).unwrap()),
        content: DraftContent {
            title: "Intake".into(),
            description: String::new(),
            source: source(&[("c", &["x"])]),
        },
    })
    .await
    .unwrap();
    let publish = |target: DefinitionTarget, key: &str, moves: Vec<PracticeMove>| {
        defs.publish(PublishDraft {
            target,
            expected: DraftRevision::new(2).unwrap(),
            version: VersionId::new(Uuid::new_v4()),
            key: IdempotencyKey::parse(key).unwrap(),
            practice_moves: moves,
        })
    };
    let to = |from: &str, to: &str| PracticeMove {
        from_step: from.into(),
        action: PracticeMoveAction::Move { to_step: to.into() },
    };
    let retire = |from: &str| PracticeMove {
        from_step: from.into(),
        action: PracticeMoveAction::Retire { retire: true },
    };
    let active_on = |step: &'static str| {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*)::bigint FROM learnings \
              WHERE company_id = $1 AND workflow_id = $2 AND step_key = $3 AND state = 'active'",
        )
        .bind(f.company.as_uuid())
        .bind(wf.as_uuid())
        .bind(step)
        .fetch_one(f.pool())
    };

    let duplicate = publish(owner_target, "pv-dup", vec![retire("a"), retire("a")])
        .await
        .err()
        .expect("duplicate from_step refused");
    assert!(
        format!("{duplicate:?}").contains("Duplicate from_step"),
        "{duplicate:?}"
    );
    let overlap = publish(owner_target, "pv-overlap", vec![to("a", "c"), retire("c")])
        .await
        .err()
        .expect("overlapping from/to refused");
    assert!(format!("{overlap:?}").contains("overlap"), "{overlap:?}");
    let converging = publish(owner_target, "pv-cap", vec![to("a", "c"), to("b", "c")])
        .await
        .err()
        .expect("converging moves over the cap refused");
    assert!(
        format!("{converging:?}").contains(CAP_REACHED_CODE),
        "{converging:?}"
    );
    assert_eq!(active_on("a").await.unwrap(), 6);
    assert_eq!(active_on("b").await.unwrap(), 5);
    assert_eq!(active_on("c").await.unwrap(), 0);

    // A PUBLIC-clearance lead of the managing unit may publish, but not retire the level-3 rule.
    let (lead, lead_p) = f.add_member(AccessLevel::PUBLIC).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            dept.id,
            DepartmentRoleAssignment {
                principal: lead_p,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let lead_target = DefinitionTarget {
        company: f.company,
        actor: f.actor(lead),
        workflow: wf,
    };
    let below = publish(lead_target, "pv-lead", vec![retire("a"), retire("b")])
        .await
        .err()
        .expect("publish retiring a learning above the publisher's clearance refused");
    assert!(format!("{below:?}").contains("access level"), "{below:?}");
    assert_eq!(
        active_on("a").await.unwrap(),
        6,
        "refused whole: nothing retired"
    );
    assert_eq!(active_on("b").await.unwrap(), 5);

    // The lead publishes without moves: `a` and `b` stay active as orphans.
    publish(lead_target, "pv-plain", Vec::new()).await.unwrap();
    let orphan_move = f
        .learning
        .move_orphan_step_practices(lead, f.company, wf, "a", "c")
        .await
        .expect_err("orphan move of a learning above the actor's clearance refused");
    assert!(
        format!("{orphan_move:?}").contains("access level"),
        "{orphan_move:?}"
    );
    let orphan_retire = f
        .learning
        .retire_orphan_step_practices(lead, f.company, wf, "a")
        .await
        .expect_err("orphan retire of a learning above the actor's clearance refused");
    assert!(
        format!("{orphan_retire:?}").contains("access level"),
        "{orphan_retire:?}"
    );
    assert_eq!(active_on("a").await.unwrap(), 6);
    // Within clearance the same lead may retire `b`'s orphans, and the owner may retire `a`'s.
    assert_eq!(
        f.learning
            .retire_orphan_step_practices(lead, f.company, wf, "b")
            .await
            .unwrap(),
        5
    );
    f.learning
        .retire_orphan_step_practices(f.owner, f.company, wf, "a")
        .await
        .unwrap();
    assert_eq!(active_on("a").await.unwrap(), 0);
    let restricted_state: String =
        sqlx::query_scalar("SELECT state FROM learnings WHERE company_id = $1 AND id = $2")
            .bind(f.company.as_uuid())
            .bind(restricted.id.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(restricted_state, "retired");
}

/// 9. A model-proposed fold may name only its own scope's learnings and a skill that scope owns
///    (`FBL-P05-B1-F3`): out-of-scope absorbs or targets are refused in `apply_auto` and never
///    reach the review with their text.
#[tokio::test]
async fn learning_fold_unreviewed_fold_out_of_scope_is_refused_before_review() {
    let f = Box::pin(FoldFixture::new()).await;
    let dept = f.create_dept("Claims", "claims", None).await;
    let other = f.create_dept("Legal", "legal", None).await;
    f.set_dept_mode(f.owner, dept.id, LearningMode::Auto).await;
    let desk = f.pass_desk(dept.id).await;
    let (_, src_run) = f.create_source_run(dept.id, desk, "scope-src").await;
    let sig = f
        .insert_signal(
            dept.id,
            desk,
            src_run,
            None,
            None,
            "Fold claims rules",
            AccessLevel::PUBLIC,
            "pending",
            None,
        )
        .await;
    let rule_in = |department: DepartmentId, text: &str| {
        f.learning.add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: department,
                },
                kind: LearningKind::Rule,
                text: text.to_owned(),
                label: None,
                access_level: AccessLevel::PUBLIC,
            },
        )
    };
    let own_rule = rule_in(dept.id, "Claims rule").await.unwrap();
    let legal_rule = rule_in(other.id, "Legal secret rule").await.unwrap();
    let (legal_skill, legal_rev) = f
        .create_skill(other.id, "legal-playbook", "Legal-only instructions.")
        .await;
    f.skills
        .attach_layer_skill(
            f.owner,
            f.company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: other.id.as_uuid(),
            },
            legal_skill,
        )
        .await
        .unwrap();

    let dept_scope = json!({"kind": "department", "department_id": dept.id.as_uuid().to_string()});
    let foreign_absorb = json!({
        "scope": dept_scope,
        "target": {"kind": "new", "slug": "claims-pack", "name": "Claims pack", "description": "Claims"},
        "instructions": "Combined.",
        "absorbs": [legal_rule.id.as_uuid().to_string()],
        "rationale": "Pull in another department's rule"
    });
    let foreign_target = json!({
        "scope": dept_scope,
        "target": {
            "kind": "existing",
            "skill_id": legal_skill.to_string(),
            "expected_revision_id": legal_rev.to_string()
        },
        "instructions": "Overwrite.",
        "absorbs": [own_rule.id.as_uuid().to_string()],
        "rationale": "Target another department's skill"
    });
    let proposal = json!({
        "choice": "propose_changes",
        "data": {"changes": [], "folds": [foreign_absorb, foreign_target], "handled": [sig.to_string()], "notes": []}
    });
    let (_, analyst_id) = f.pass_binding_and_analyst(dept.id).await;
    let llm = scripted_llm(vec![LlmTurn::text(proposal.to_string())]).await;
    register_scripted_agent_base_url(analyst_id, &llm.base_url);

    let pass_run = f.admit_pass(f.owner, dept.id, "scope-pass").await;
    assert_eq!(f.drive_run_until(pass_run, &["waiting"]).await, "waiting");
    assert_eq!(llm.finish().await.unwrap(), 1);
    let auto_out = f.step_output(pass_run, "apply_auto").await.unwrap();
    assert!(
        auto_out["needs_review_folds"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(auto_out["dismissals"], json!([sig]));
    let refused = auto_out["refused_folds"].as_array().unwrap();
    assert_eq!(refused.len(), 2, "{auto_out}");
    assert!(
        refused
            .iter()
            .all(|r| r["code"] == "learning.fold_out_of_scope"),
        "{auto_out}"
    );
    assert!(!auto_out.to_string().contains("Legal secret rule"));
    assert!(!auto_out.to_string().contains("Legal-only instructions."));
}

#[path = "sandbox_learning_tests.rs"]
mod sandbox_learning;
