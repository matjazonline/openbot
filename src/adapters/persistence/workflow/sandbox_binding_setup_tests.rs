use super::*;
use crate::adapters::persistence::company::{SandboxBindingSetup, sandbox::create_standin_on};
use crate::adapters::persistence::test_support::{shipped_catalogue, thread_use_cases};
use crate::adapters::workflow_agent::AgentActionTools;
use crate::application::{
    agent::ToolCallOrigin,
    ports::sandbox::{CreateSandbox, SandboxPersistence},
    workflow::{
        WorkflowActor,
        actions::{ActionScope, ActionService, ModelToolCallId, SandboxEffectKind},
        agent::{AgentToolDispatch, AgentToolObservation, AgentToolTarget, PreparedTool},
        binding::BindingRunAs,
        channel_reply::{ConfigureChannelReply, ConfigureResponder},
        http::{HttpActionPreparation, HttpToolCall},
        lease::WorkflowFence,
        lifecycle::{StatedConfiguration, prepared_configuration, provisioned_activation},
        mcp::{McpActionPreparation, McpToolCall, McpToolTarget},
        message_admission::{MessageAdmissions, MessageIntentWorkerId},
        sandbox_control::{
            EvalAttemptControl, SandboxController, SandboxEffectFixture, SandboxFixtureScope,
            SandboxFixtureStore, SandboxInject,
        },
    },
};
use crate::entities::{access_level::AccessLevel, company::SandboxKind, transport::PrincipalId};
use serde_json::json;
use std::time::Duration;

fn command(source: &Fixture, kind: SandboxKind) -> CreateSandbox {
    CreateSandbox {
        source: source.target.company,
        creator: source.target.actor.user_id(),
        kind,
        label: "Setup fixture".into(),
        ttl: chrono::Duration::minutes(20),
        ceiling: AccessLevel::L2,
    }
}

async fn insert_seat(
    setup: &mut SandboxBindingSetup<'_, '_>,
    original: PrincipalId,
    admin: bool,
) -> PrincipalId {
    let company = setup.company();
    let tx = setup.transaction();
    let seat = create_standin_on(tx, company, original).await.unwrap();
    sqlx::query(
        "INSERT INTO department_members(company_id,department_id,principal_id,access_level)
                 SELECT company_id,id,$2,1 FROM departments WHERE company_id=$1 AND is_root",
    )
    .bind(company.as_uuid())
    .bind(seat.as_uuid())
    .execute(&mut **tx)
    .await
    .unwrap();
    if admin {
        sqlx::query("INSERT INTO department_roles(company_id,department_id,principal_id,role)
                     SELECT company_id,id,$2,'admin' FROM departments WHERE company_id=$1 AND is_root")
            .bind(company.as_uuid()).bind(seat.as_uuid()).execute(&mut **tx).await.unwrap();
    }
    seat
}

async fn insert_desk(setup: &mut SandboxBindingSetup<'_, '_>) -> Uuid {
    insert_named_desk(setup, "Setup desk", "setup-desk").await
}

async fn insert_named_desk(
    setup: &mut SandboxBindingSetup<'_, '_>,
    name: &str,
    slug: &str,
) -> Uuid {
    use crate::{
        adapters::persistence::channel::{
            insert_channel_row_on, insert_desk_addresses, write_channel_email_binding,
        },
        application::ports::channel::ChannelWrite,
        entities::department::DepartmentId,
    };
    let company = setup.company();
    let tx = setup.transaction();
    let desk = Uuid::new_v4();
    let root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(company.as_uuid())
            .fetch_one(&mut **tx)
            .await
            .unwrap();
    let write = ChannelWrite {
        name: name.into(),
        slug: slug.into(),
        enabled: true,
        participant_emails: Some(vec!["@public".into()]),
        department_id: Some(DepartmentId::new(root)),
        ..Default::default()
    };
    insert_channel_row_on(tx, company.as_uuid(), desk, &write)
        .await
        .unwrap();
    insert_desk_addresses(tx, company.as_uuid(), desk, &write.slug, &write.alias_slugs)
        .await
        .unwrap();
    write_channel_email_binding(tx, company.as_uuid(), desk, &write)
        .await
        .unwrap();
    desk
}

pub(super) async fn ready_standin_desk() -> (Fixture, PrincipalId, Uuid) {
    let mut fixture = Fixture::new().await;
    let user = fixture.target.actor.user_id();
    let original = PrincipalId::new(fixture.principal(user).await);
    let mut tx = fixture.persistence.pool().begin().await.unwrap();
    let mut setup =
        SandboxBindingSetup::create(&mut tx, &command(&fixture, SandboxKind::Interactive))
            .await
            .unwrap();
    let company = setup.company();
    let seat = insert_seat(&mut setup, original, true).await;
    let desk = insert_desk(&mut setup).await;
    setup.publish().await.unwrap();
    tx.commit().await.unwrap();
    fixture.target.company = company;
    (fixture, seat, desk)
}

pub(super) async fn assert_hosted_integration_class(
    fixture: &Fixture,
    seat: PrincipalId,
    desk: Uuid,
    operation: &str,
    arguments: serde_json::Value,
    endpoint: &str,
    fixture_result: serde_json::Value,
) {
    use crate::{
        adapters::{
            harness::rig::{WorkflowAgentRuntime, providers::ProviderRegistry},
            mcp::{HttpMcpClient, policy::EndpointPolicy},
            workflow_http::{HttpDestinationPolicy, HttpRuntime},
            workflow_mcp::McpRuntime,
            workflow_message::MessageRuntime,
        },
        application::{
            services::test_support::{SCRIPTED_MODEL, SCRIPTED_PROVIDER},
            use_cases::agent::AgentWrite,
            workflow::{
                activation::{ActivationRequest, WorkflowJobId},
                lease::{LeasePolicy, WorkflowWorkerId},
                lifecycle::BindingLifecycle,
                polling::{PollCandidate, PollPolicy, PollWork},
                sandbox_control::SandboxScheduleFire,
                worker::WorkflowWorker,
            },
        },
        entities::schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite},
        infra::workflow::WorkflowEngine,
        use_cases::{agent::AgentPersistence, schedule::SchedulePersistence},
    };
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    let p = &fixture.persistence;
    let company = fixture.target.company;
    let actor = fixture.target.actor;
    sqlx::query(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,sandbox_stub,models,default_for_unit)
         SELECT company_id,id,$2,true,ARRAY[$3],true FROM departments WHERE company_id=$1 AND is_root",
    ).bind(company.as_uuid()).bind(SCRIPTED_PROVIDER).bind(SCRIPTED_MODEL).execute(p.pool()).await.unwrap();
    let tools = crate::adapters::persistence::agent_binding_selection::resolve_bindings_on(
        &mut p.pool().acquire().await.unwrap(),
        company.as_uuid(),
        None,
        &[TypeName::parse(operation).unwrap()],
    )
    .await
    .unwrap();
    let agent = AgentPersistence::create(
        p,
        company.as_uuid(),
        AgentWrite {
            name: "Integration fixture caller".into(),
            slug: "integration-fixture-caller".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Call the installed integration tool.".into()),
            tool_bindings: Some(tools),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    crate::adapters::persistence::test_support::register_native_agent_address(p, &agent).await;
    fixture.publish_agent(agent.id).await;
    let mut definition: serde_json::Value = serde_json::from_str(
        &crate::application::workflow::registry::example("agent.run")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["input_schema"] = json!({"type":"object"});
    definition["steps"]["start"]["with"]["agent"] = json!({"literal":"integration-fixture-caller"});
    let workflow = WorkflowId::new(Uuid::new_v4());
    definition["workflow_id"] = json!(workflow.as_uuid());
    let version = VersionId::new(Uuid::new_v4());
    let directory =
        crate::adapters::persistence::workflow::agent_publication::AgentPublicationDirectory {
            persistence: p.clone(),
            inner: step_builtins::StepBuiltinPublicationDirectory {
                persistence: p.clone(),
            },
        };
    let definitions =
        DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    fixture
        .publish_source(&definitions, workflow, definition.to_string(), version)
        .await
        .unwrap();
    let bundle = p
        .selectable_version(company, version)
        .await
        .unwrap()
        .unwrap();
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    let configured = prepared_configuration(
        BindingTarget {
            company,
            actor,
            binding,
        },
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
        bundle,
        StatedConfiguration {
            params: json!({}),
            resources: None,
            run_as: BindingRunAs::StandIn(seat),
            message_trigger: None,
        },
    )
    .unwrap();
    p.save_binding(configured).await.unwrap();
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
            name: "Hosted integration fixture".into(),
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
    let engine = WorkflowEngine::for_tests(p.clone());
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let origin = url::Url::parse(endpoint)
        .unwrap()
        .origin()
        .ascii_serialization();
    let transport = AgentActionTools::new(
        Arc::new(HttpRuntime::new(
            p.clone(),
            HttpDestinationPolicy::new([origin]).unwrap(),
            lease,
        )),
        Arc::new(McpRuntime::new(
            p.clone(),
            Arc::new(HttpMcpClient::new(
                EndpointPolicy::new([endpoint.to_owned()]).unwrap(),
            )),
            lease,
        )),
        Arc::new(MessageRuntime::new(
            p.clone(),
            super::approval_test_support::composer(p),
            "agents.test".into(),
            lease,
        )),
    );
    for (key, result) in [
        ("hosted-integration-missing", None),
        ("hosted-integration-match", Some(&fixture_result)),
    ] {
        let occurrence = engine
            .services()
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
        let (run, execution, job): (Uuid, Uuid, Uuid) = sqlx::query_as(
            "SELECT occurrence.run_id,execution.id,job.id FROM schedule_runs AS occurrence
              JOIN workflow_executions AS execution ON execution.company_id=occurrence.company_id AND execution.run_id=occurrence.run_id
              JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id
             WHERE occurrence.company_id=$1 AND occurrence.id=$2",
        ).bind(company.as_uuid()).bind(occurrence).fetch_one(p.pool()).await.unwrap();
        let run = RunId::new(run);
        let execution = ExecutionId::new(execution);
        p.attach_model_script(
            SandboxController::Operator(actor),
            SandboxFixtureScope { company, run, execution, level: AccessLevel::PUBLIC },
            json!({"turns":[
                {"kind":"tool_calls","calls":[{"tool":operation.replace('.', "__"), "arguments":arguments}]},
                {"kind":"text","text":"\"Provider stayed local\""}
            ]}),
        ).await.unwrap();
        let runtime = WorkflowAgentRuntime::new(
            ProviderRegistry::standard().unwrap(),
            p.clone(),
            HostedFixtureDispatch {
                persistence: p,
                transport: &transport,
                actor,
                result,
            },
            None,
            lease,
        );
        let worker = WorkflowWorker {
            port: p,
            handler: &runtime,
            notices: None,
            worker: WorkflowWorkerId(Uuid::new_v4()),
            lease,
            poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
            active_jobs: None,
            monitoring: None,
        };
        Box::pin(worker.process(
            PollCandidate {
                work: PollWork::Job,
                scope: ActivationRequest {
                    company,
                    run,
                    execution,
                    job: WorkflowJobId(job),
                },
            },
            &CancellationToken::new(),
        ))
        .await
        .unwrap();
        let observed: Vec<(String, String, String, Option<serde_json::Value>)> = sqlx::query_as(
            "SELECT kind,operation,payload->>'outcome',payload->'result' FROM sandbox_intercepted_effects
              WHERE company_id=$1 AND source_execution_id=$2",
        )
        .bind(company.as_uuid())
        .bind(execution.as_uuid())
        .fetch_all(p.pool())
        .await
        .unwrap();
        assert_eq!(
            observed,
            [(
                "integration".into(),
                operation.into(),
                if result.is_some() {
                    "fixture"
                } else {
                    "sandbox_no_fixture"
                }
                .into(),
                result.cloned(),
            )],
        );
        if let Some(result) = result {
            let (id, checkpoint): (Uuid, serde_json::Value) = sqlx::query_as(
                "SELECT id,checkpoint FROM task_harness_runs
                  WHERE company_id=$1 AND workflow_run_id=$2 AND workflow_execution_id=$3 AND task_id=$4",
            )
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .bind(execution.as_uuid())
            .bind(job)
            .fetch_one(p.pool())
            .await
            .unwrap();
            let saved =
                crate::adapters::persistence::harness_checkpoint::decode(id, checkpoint).unwrap();
            assert_eq!(saved.invocations.len(), 1);
            assert_eq!(saved.invocations[0].result.as_ref(), Some(result));
        }
    }
}

struct HostedFixtureDispatch<'a> {
    persistence: &'a PostgresPersistence,
    transport: &'a AgentActionTools,
    actor: WorkflowActor,
    result: Option<&'a serde_json::Value>,
}

#[async_trait::async_trait]
impl AgentToolDispatch for HostedFixtureDispatch<'_> {
    async fn dispatch(
        &self,
        fence: WorkflowFence,
        tool: &PreparedTool,
        call: ModelToolCallId,
        arguments: serde_json::Value,
    ) -> crate::app_error::AppResult<AgentToolObservation> {
        let Some(expected) = self.result else {
            return self.transport.dispatch(fence, tool, call, arguments).await;
        };
        // The script's saved invocation is available here, before any dispatch. Prepare the real
        // intent so the controller can attach a fixture to its exact issued logical key.
        let scope = ActionScope {
            company: fence.scope.company,
            run: fence.scope.run,
            execution: fence.scope.execution,
        };
        let origin = tool.origin.unwrap();
        let request = match tool.target {
            AgentToolTarget::Http { connection } => {
                self.persistence
                    .http_tool_request(
                        scope,
                        &HttpToolCall {
                            origin: ToolCallOrigin::Agent(origin),
                            connection,
                            operation: tool.name.clone(),
                            arguments: arguments.clone(),
                            call: call.clone(),
                        },
                    )
                    .await?
            }
            AgentToolTarget::Mcp { connection } => {
                self.persistence
                    .mcp_tool_request(
                        scope,
                        &McpToolCall {
                            target: McpToolTarget::Agent { connection, origin },
                            tool: tool.name.clone(),
                            arguments: arguments.clone(),
                            call: call.clone(),
                        },
                    )
                    .await?
            }
            _ => panic!("expected an integration-backed HTTP or MCP tool"),
        };
        assert!(request.context.sandbox_integration && request.context.integration.is_none());
        let intent = ActionService::new(self.persistence.clone())
            .prepare_tool(request, call.clone())
            .await?;
        self.persistence
            .attach_effect_fixture(
                SandboxController::Operator(self.actor),
                SandboxEffectFixture {
                    scope: SandboxFixtureScope {
                        company: scope.company,
                        run: scope.run,
                        execution: scope.execution,
                        level: AccessLevel::PUBLIC,
                    },
                    kind: SandboxEffectKind::Integration,
                    logical_key: IdempotencyKey::parse(intent.invocation.as_uuid().to_string())
                        .unwrap(),
                    operation: tool.name.clone(),
                    argument_digest: intent.approval_subject().argument_digest,
                    result: expected.clone(),
                },
            )
            .await?;
        let first = self
            .transport
            .dispatch(fence, tool, call.clone(), arguments.clone())
            .await?;
        let replay = self
            .transport
            .dispatch(fence, tool, call, arguments)
            .await?;
        for observed in [&first, &replay] {
            assert!(
                matches!(observed, AgentToolObservation::Completed(value) if value == expected),
                "{observed:?}"
            );
        }
        Ok(replay)
    }
}

async fn configured(
    setup: &mut SandboxBindingSetup<'_, '_>,
    actor: WorkflowActor,
    desk: Uuid,
    seat: PrincipalId,
) -> PreparedBinding {
    let definition = crate::application::workflow::channel_reply::examples::response_examples()
        .remove(0)
        .source;
    configured_definition(setup, actor, desk, seat, None, definition).await
}

pub(super) async fn active_sandbox_desk_binding(
    fixture: &Fixture,
    kind: SandboxKind,
) -> (CompanyId, Uuid, WorkflowBindingId) {
    let p = &fixture.persistence;
    let actor = fixture.target.actor;
    let original = PrincipalId::new(fixture.principal(actor.user_id()).await);
    let mut tx = p.pool().begin().await.unwrap();
    let mut setup = SandboxBindingSetup::create(&mut tx, &command(fixture, kind))
        .await
        .unwrap();
    let company = setup.company();
    let seat = insert_seat(&mut setup, original, true).await;
    let desk = insert_desk(&mut setup).await;
    let configure = configured(&mut setup, actor, desk, seat).await;
    let binding = configure.state().configuration.id();
    setup.save_binding(&configure).await.unwrap();
    let state = binding_rows::read_binding(setup.transaction(), company, binding)
        .await
        .unwrap()
        .unwrap();
    setup
        .save_binding(&provisioned_activation(actor, &state, true).unwrap())
        .await
        .unwrap();
    setup.publish().await.unwrap();
    tx.commit().await.unwrap();
    (company, desk, binding)
}

async fn configured_definition(
    setup: &mut SandboxBindingSetup<'_, '_>,
    actor: WorkflowActor,
    desk: Uuid,
    seat: PrincipalId,
    owner_agent: Option<Uuid>,
    definition: serde_json::Value,
) -> PreparedBinding {
    let company = setup.company();
    let bundle =
        publish_fixture_workflow_on(setup.transaction(), company, actor, owner_agent, definition)
            .await;
    prepared_configuration(
        BindingTarget {
            company,
            actor,
            binding: WorkflowBindingId::new(Uuid::new_v4()),
        },
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
        bundle,
        StatedConfiguration {
            params: json!({}),
            resources: None,
            run_as: BindingRunAs::StandIn(seat),
            message_trigger: Some(crate::domain::workflow::MessageTrigger::Any),
        },
    )
    .unwrap()
}

pub(super) async fn publish_fixture_workflow_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    owner_agent: Option<Uuid>,
    mut definition: serde_json::Value,
) -> std::sync::Arc<crate::application::workflow::publication::PublishedBundle> {
    let workflow = WorkflowId::new(Uuid::new_v4());
    definition["workflow_id"] = json!(workflow.as_uuid());
    let draft = CompanyWorkflowDraft::saved(
        company,
        workflow,
        DraftRevision::new(1).unwrap(),
        DraftContent {
            title: "Setup fixture".into(),
            description: String::new(),
            source: definition.to_string(),
        },
        None,
    );
    let templates =
        provisioning::ProvisioningDeployment::new(shipped_catalogue(), &[], "agents.test");
    definitions::insert_draft_on(tx, &draft, actor, "saved", owner_agent)
        .await
        .unwrap();
    provisioning::publish_learning_draft_on(
        tx,
        &templates,
        &draft,
        actor,
        VersionId::new(Uuid::new_v4()),
        IdempotencyKey::parse(format!("publish-setup:{}", workflow.as_uuid())).unwrap(),
    )
    .await
    .unwrap()
    .unwrap()
}

async fn verify_setup(kind: SandboxKind, exercise_control: bool) {
    let fixture = Fixture::new().await;
    let p = &fixture.persistence;
    let actor = fixture.target.actor;
    let original_author = PrincipalId::new(fixture.principal(actor.user_id()).await);
    let member = super::message_tests::support::member(&fixture, "admin").await;
    let original_seat = PrincipalId::new(fixture.principal(member).await);
    let mut tx = p.pool().begin().await.unwrap();
    let mut setup = SandboxBindingSetup::create(&mut tx, &command(&fixture, kind))
        .await
        .unwrap();
    let company = setup.company();
    let author = insert_seat(&mut setup, original_author, false).await;
    let seat = insert_seat(&mut setup, original_seat, true).await;
    let desk = insert_desk(&mut setup).await;
    let configure = configured(&mut setup, actor, desk, seat).await;
    let binding = configure.state().configuration.id();
    setup.save_binding(&configure).await.unwrap();
    let state = binding_rows::read_binding(setup.transaction(), company, binding)
        .await
        .unwrap()
        .unwrap();
    setup
        .save_binding(&provisioned_activation(actor, &state, true).unwrap())
        .await
        .unwrap();
    let active = binding_rows::read_binding(setup.transaction(), company, binding)
        .await
        .unwrap()
        .unwrap();
    setup
        .save_response(
            &ConfigureChannelReply {
                company,
                actor,
                target: AddressTarget::Desk(desk),
                expected: None,
                responder: Some(ConfigureResponder {
                    binding,
                    expected_binding_revision: active.revision,
                    contract: channel_reply::native_contract(),
                }),
                approval_policy: None,
            },
            None,
        )
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    if kind == SandboxKind::Attempt {
        sqlx::query("UPDATE sandbox_companies SET locked_by_eval_run_id=$2 WHERE company_id=$1")
            .bind(company.as_uuid())
            .bind(eval)
            .execute(&mut **setup.transaction())
            .await
            .unwrap();
    }
    setup.publish().await.unwrap();
    tx.commit().await.unwrap();
    type BindingEventRecord = (String, Uuid, Option<String>, Uuid, Option<Uuid>, Uuid, bool);
    let rows: Vec<BindingEventRecord> = sqlx::query_as(
        "SELECT event.event_kind,event.actor_id,event.acting_role,event.setup_source_company_id,
                config.run_as_user_id,config.run_as_standin_principal_id,config.run_as_standin_membership_id=member.id
           FROM workflow_binding_events AS event JOIN workflow_binding_revisions AS config
             ON config.company_id=event.company_id AND config.binding_id=event.binding_id
                AND config.revision=event.configuration_revision
           JOIN department_members AS member ON member.company_id=config.company_id
                AND member.principal_id=config.run_as_standin_principal_id
          WHERE event.company_id=$1 AND event.binding_id=$2 ORDER BY event.state_revision",
    ).bind(company.as_uuid()).bind(binding.as_uuid()).fetch_all(p.pool()).await.unwrap();
    assert_eq!(
        rows,
        ["configured", "activated"].map(|kind| (
            kind.into(),
            actor.user_id(),
            None,
            fixture.target.company.as_uuid(),
            None,
            seat.as_uuid(),
            true,
        ))
    );
    let forged = sqlx::query(
        "INSERT INTO workflow_binding_events(company_id,binding_id,state_revision,
             configuration_revision,event_kind,actor_id,setup_source_company_id)
         SELECT company_id,binding_id,state_revision,configuration_revision,event_kind,actor_id,setup_source_company_id
           FROM workflow_binding_events WHERE company_id=$1 AND binding_id=$2 AND state_revision=1",
    ).bind(company.as_uuid()).bind(binding.as_uuid()).execute(p.pool()).await.unwrap_err();
    assert_eq!(
        forged
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("workflow_binding_setup_event_scope")
    );
    if kind == SandboxKind::Attempt {
        assert!(
            p.save_binding(provisioned_activation(actor, &active, false).unwrap())
                .await
                .is_err()
        );
        assert!(
            !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM membership_of($1,$2))")
                .bind(actor.user_id())
                .bind(company.as_uuid())
                .fetch_one(p.pool())
                .await
                .unwrap()
        );
    }
    if !exercise_control {
        return;
    }
    let access = EvalAttemptControl::for_fixture(company, eval);
    let controller = if kind == SandboxKind::Attempt {
        SandboxController::Attempt(&access)
    } else {
        SandboxController::Operator(actor)
    };
    let accepted = thread_use_cases(p, "agents.test")
        .inject_sandbox(
            p,
            controller,
            SandboxInject {
                company,
                target: AddressTarget::Desk(desk),
                author,
                target_thread_id: None,
                reply_to: None,
                subject: Some("Setup reply".into()),
                body: "Answer this fixture".into(),
                content_level: AccessLevel::PUBLIC,
                mentions: Vec::new(),
                key: IdempotencyKey::parse("setup-control").unwrap(),
            },
        )
        .await
        .unwrap();
    assert!(accepted.accepted, "{:?}", accepted.rejection);
    let service = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight);
    let messages = MessageAdmissions::new(p.clone(), service, p.clone());
    let intents = messages
        .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
        .await
        .unwrap();
    assert_eq!(intents.len(), 1);
    messages
        .process(intents.into_iter().next().unwrap())
        .await
        .unwrap();
    let (writer, executor, contextual, operator, eval_run, owner): (Uuid,Uuid,Uuid,Option<Uuid>,Option<Uuid>,bool) = sqlx::query_as(
        "SELECT receipt.author_principal_id,run.actor_standin_principal_id,context.actor_standin_principal_id,
               receipt.operator_user_id,receipt.eval_run_id,owned.run_id=run.id
           FROM workflow_runs AS run JOIN sandbox_control_receipts AS receipt
             ON receipt.company_id=run.company_id AND receipt.id=run.origin_sandbox_control_id
           JOIN channel_reply_contexts AS context
             ON context.company_id=receipt.company_id AND context.origin_sandbox_control_id=receipt.id
           JOIN channel_reply_runs AS owned ON owned.company_id=context.company_id AND owned.intent_id=context.intent_id
          WHERE run.company_id=$1 AND run.binding_id=$2",
    ).bind(company.as_uuid()).bind(binding.as_uuid()).fetch_one(p.pool()).await.unwrap();
    assert!(owner);
    assert_ne!(writer, executor);
    assert_eq!(
        (writer, executor, contextual),
        (author.as_uuid(), seat.as_uuid(), seat.as_uuid())
    );
    if kind == SandboxKind::Attempt {
        assert_eq!((operator, eval_run), (None, Some(eval)));
    } else {
        assert_eq!((operator, eval_run), (Some(actor.user_id()), None));
    }
    Box::pin(publish_owned_response(p, company, binding)).await;
}

async fn publish_owned_response(
    p: &PostgresPersistence,
    company: CompanyId,
    binding: WorkflowBindingId,
) {
    use crate::{
        application::workflow::{
            activation::{ActivationRequest, WorkflowJobId},
            channel_reply::{
                ChannelReplyPublisher, ReplyPublicationOutcome, ReplyPublicationPage,
                ReplyPublicationWorker, ReplyPublications,
            },
            lease::{LeasePolicy, WorkflowWorkerId},
            message::MessagePlanner,
            polling::{PollCandidate, PollPolicy, PollWork},
            worker::WorkflowWorker,
        },
        infra::workflow::WorkflowEngine,
    };
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    let (run, execution, job): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT run.id,execution.id,task.id FROM workflow_runs AS run JOIN workflow_executions AS execution
         ON execution.company_id=run.company_id AND execution.run_id=run.id
         JOIN background_tasks AS task ON task.company_id=run.company_id AND task.workflow_execution_id=execution.id
         WHERE run.company_id=$1 AND run.binding_id=$2",
    ).bind(company.as_uuid()).bind(binding.as_uuid()).fetch_one(p.pool()).await.unwrap();
    let engine = WorkflowEngine::for_tests(p.clone());
    let notices = super::approval_test_support::notices(p);
    let worker = WorkflowWorker {
        port: p,
        handler: engine.handler(),
        notices: Some(&notices),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    worker
        .process(
            PollCandidate {
                work: PollWork::Job,
                scope: ActivationRequest {
                    company,
                    run: RunId::new(run),
                    execution: ExecutionId::new(execution),
                    job: WorkflowJobId(job),
                },
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let mut replies = p
        .claim_replies(
            ReplyPublicationWorker(Uuid::new_v4()),
            ReplyPublicationPage::try_from(1).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replies.len(), 1);
    let reply = replies.pop().unwrap();
    let publisher = ChannelReplyPublisher::new(
        p.clone(),
        MessagePlanner::new(
            super::approval_test_support::composer(p),
            Arc::new(p.clone()),
            "agents.test".into(),
        ),
    );
    let outcome = publisher.publish_claim(reply).await.unwrap();
    let ReplyPublicationOutcome::Published(receipt) = &outcome else {
        panic!("expected a local response: {outcome:?}")
    };
    assert!(receipt.delivery.is_none());
    assert_eq!(publisher.publish_claim(reply).await.unwrap(), outcome);
    let (content, level, same_thread): (String, i16, bool) = sqlx::query_as(
        "SELECT message.clean_text_body,message.access_level::smallint,filed.thread_id=owner.thread_id
         FROM channel_reply_decisions AS decision JOIN channel_reply_owners AS owner
            ON owner.company_id=decision.company_id AND owner.run_id=decision.run_id
         JOIN messages AS message ON message.company_id=decision.company_id AND message.id=decision.message_id
         JOIN thread_messages AS filed ON filed.company_id=message.company_id AND filed.message_id=message.id
         WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.state='published'",
    ).bind(company.as_uuid()).bind(run).fetch_one(p.pool()).await.unwrap();
    assert_eq!(
        (content.as_str(), level, same_thread),
        ("Completed", 0, true)
    );
}

#[tokio::test]
async fn sandbox_auth_creating_binding_writer_uses_exact_source_and_editor() {
    Box::pin(verify_setup(SandboxKind::Interactive, false)).await;
    Box::pin(verify_setup(SandboxKind::Attempt, false)).await;
}

#[tokio::test]
async fn sandbox_identity_controlled_execution_keeps_binding_seat_and_controller_distinct() {
    Box::pin(verify_setup(SandboxKind::Interactive, true)).await;
    Box::pin(verify_setup(SandboxKind::Attempt, true)).await;
}

#[tokio::test]
async fn sandbox_identity_scripted_attempt_decision_requires_its_bound_eval_run() {
    use crate::application::workflow::{
        activation::{ActivationRequest, WorkflowJobId},
        decisions::{DecisionCommandKey, DecisionDisposition, DecisionId, WorkflowDecisions},
        sandbox_control::{SandboxDecision, SandboxDecisionStore},
        triggers::MessageTriggerInput,
    };

    let fixture = Fixture::new().await;
    let p = &fixture.persistence;
    let editor = fixture.target.actor;
    let original_author = PrincipalId::new(fixture.principal(editor.user_id()).await);
    let member = super::message_tests::support::member(&fixture, "admin").await;
    let original_reviewer = PrincipalId::new(fixture.principal(member).await);
    let mut tx = p.pool().begin().await.unwrap();
    let mut setup = SandboxBindingSetup::create(&mut tx, &command(&fixture, SandboxKind::Attempt))
        .await
        .unwrap();
    let company = setup.company();
    let author = insert_seat(&mut setup, original_author, false).await;
    let reviewer = insert_seat(&mut setup, original_reviewer, true).await;
    let desk = insert_desk(&mut setup).await;
    let mut definition: serde_json::Value = serde_json::from_str(
        &crate::application::workflow::registry::example("decision.human")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["input_schema"] = MessageTriggerInput::schema();
    definition["steps"]["start"]["with"]["reviewers"] =
        json!({"literal":[{"kind":"principal","id":reviewer.as_uuid()}]});
    definition["steps"]["start"]["with"]["deadline"] =
        json!({"literal":(chrono::Utc::now()+chrono::Duration::minutes(10)).to_rfc3339()});
    definition["steps"]["start"]["routes"]["choices"] =
        json!({"continue":"finish","revise":"finish"});
    definition["steps"]["finish"] = json!({"type":"data.map","with":{
        "value":{"literal":1},"output_schema":{"literal":{"type":"integer"}}
    },"routes":{"success":"$end"}});
    let configure =
        configured_definition(&mut setup, editor, desk, reviewer, None, definition).await;
    let binding = configure.state().configuration.id();
    setup.save_binding(&configure).await.unwrap();
    let state = binding_rows::read_binding(setup.transaction(), company, binding)
        .await
        .unwrap()
        .unwrap();
    setup
        .save_binding(&provisioned_activation(editor, &state, true).unwrap())
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    sqlx::query("UPDATE sandbox_companies SET locked_by_eval_run_id=$2 WHERE company_id=$1")
        .bind(company.as_uuid())
        .bind(eval)
        .execute(&mut **setup.transaction())
        .await
        .unwrap();
    setup.publish().await.unwrap();
    tx.commit().await.unwrap();

    let capability = EvalAttemptControl::for_fixture(company, eval);
    let accepted = thread_use_cases(p, "agents.test")
        .inject_sandbox(
            p,
            SandboxController::Attempt(&capability),
            SandboxInject {
                company,
                target: AddressTarget::Desk(desk),
                author,
                target_thread_id: None,
                reply_to: None,
                subject: Some("Attempt decision".into()),
                body: "Read this sandbox-only input".into(),
                content_level: AccessLevel::PUBLIC,
                mentions: vec![],
                key: IdempotencyKey::parse("attempt-review-fixture").unwrap(),
            },
        )
        .await
        .unwrap();
    assert!(accepted.accepted);
    let service = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight);
    let messages = MessageAdmissions::new(p.clone(), service, p.clone());
    let mut queued = messages
        .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
        .await
        .unwrap();
    assert_eq!(queued.len(), 1);
    messages.process(queued.pop().unwrap()).await.unwrap();
    let (run, execution, job): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT run.id,execution.id,job.id FROM workflow_runs AS run
          JOIN workflow_executions AS execution ON execution.company_id=run.company_id AND execution.run_id=run.id
          JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id
         WHERE run.company_id=$1 AND run.binding_id=$2",
    )
    .bind(company.as_uuid())
    .bind(binding.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let scope = ActivationRequest {
        company,
        run: RunId::new(run),
        execution: ExecutionId::new(execution),
        job: WorkflowJobId(job),
    };
    assert!(
        p.park_decision(scope, &super::approval_test_support::notices(p))
            .await
            .unwrap()
            .is_some()
    );
    let (decision, revision, artifact): (Uuid, i64, String) = sqlx::query_as(
        "SELECT id,revision,proposal_digest FROM workflow_decisions WHERE company_id=$1 AND run_id=$2",
    )
    .bind(company.as_uuid())
    .bind(run)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let request = || SandboxDecision {
        company,
        decision: DecisionId(decision),
        reviewer,
        key: DecisionCommandKey::parse("attempt-bound-decision").unwrap(),
        revision,
        artifact: artifact.clone(),
        choice: "continue".into(),
        feedback: String::new(),
        data: json!("local scripted reply"),
        content_level: AccessLevel::PUBLIC,
    };
    let wrong_run = EvalAttemptControl::for_fixture(company, Uuid::new_v4());
    let wrong_company = EvalAttemptControl::for_fixture(fixture.target.company, eval);
    for controller in [
        SandboxController::Operator(editor),
        SandboxController::Attempt(&wrong_run),
        SandboxController::Attempt(&wrong_company),
    ] {
        assert!(matches!(
            p.submit_sandbox_decision(controller, request()).await,
            Err(AppError::NotFound(_))
        ));
    }
    let first = p
        .submit_sandbox_decision(SandboxController::Attempt(&capability), request())
        .await
        .unwrap();
    let second = p
        .submit_sandbox_decision(SandboxController::Attempt(&capability), request())
        .await
        .unwrap();
    assert_eq!(first.disposition, DecisionDisposition::Applied);
    assert_eq!(second.disposition, DecisionDisposition::Replayed);
    assert!(first.successor.is_some());
    assert_eq!(first.successor, second.successor);
    let receipts: Vec<(Uuid, Option<Uuid>, Uuid, Uuid)> = sqlx::query_as(
        "SELECT decision.submitted_by,receipt.operator_user_id,receipt.eval_run_id,
                event.actor_standin_principal_id
           FROM workflow_decisions AS decision JOIN sandbox_control_receipts AS receipt
             ON receipt.company_id=decision.company_id AND receipt.id=decision.sandbox_control_id
           JOIN workflow_run_events AS event ON event.company_id=decision.company_id
             AND event.sandbox_control_id=receipt.id AND event.event_kind='decision_submitted'
          WHERE decision.company_id=$1 AND decision.id=$2",
    )
    .bind(company.as_uuid())
    .bind(decision)
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(
        receipts,
        [(reviewer.as_uuid(), None, eval, reviewer.as_uuid())]
    );
}

#[tokio::test]
async fn sandbox_identity_room_turn_uses_agreed_local_standin() {
    Box::pin(verify_room_seats(SandboxKind::Interactive)).await;
    Box::pin(verify_room_seats(SandboxKind::Attempt)).await;
}

#[tokio::test]
async fn sandbox_identity_attempt_cross_desk_call_preserves_its_three_seats_and_eval_run() {
    Box::pin(verify_attempt_cross_desk_call()).await;
}

async fn verify_attempt_cross_desk_call() {
    use crate::application::workflow::{
        lease::{LeasePolicy, WorkflowWorkerId},
        polling::PollPolicy,
        sandbox_control::{SandboxFixtureScope, SandboxFixtureStore},
        triggers::MessageTriggerInput,
        worker::WorkflowWorker,
    };
    use crate::infra::workflow::WorkflowEngine;
    use tokio_util::sync::CancellationToken;

    let fixture = Fixture::new().await;
    let p = &fixture.persistence;
    let editor = fixture.target.actor;
    let author = PrincipalId::new(fixture.principal(editor.user_id()).await);
    let caller = super::message_tests::support::member(&fixture, "admin").await;
    let caller = PrincipalId::new(fixture.principal(caller).await);
    let responder = super::message_tests::support::member(&fixture, "member").await;
    let responder = PrincipalId::new(fixture.principal(responder).await);
    let mut tx = p.pool().begin().await.unwrap();
    let mut setup = SandboxBindingSetup::create(&mut tx, &command(&fixture, SandboxKind::Attempt))
        .await
        .unwrap();
    let company = setup.company();
    let author = insert_seat(&mut setup, author, false).await;
    let caller = insert_seat(&mut setup, caller, true).await;
    let responder = insert_seat(&mut setup, responder, true).await;
    let origin = insert_desk(&mut setup).await;
    let destination = insert_named_desk(&mut setup, "Call destination", "call-destination").await;
    let responder_source =
        crate::application::workflow::channel_reply::examples::response_examples()
            .remove(0)
            .source;
    let destination_binding = configured_definition(
        &mut setup,
        editor,
        destination,
        responder,
        None,
        responder_source,
    )
    .await;
    let destination_binding =
        activate_call_fixture_binding(&mut setup, editor, destination_binding).await;
    setup
        .save_response(
            &ConfigureChannelReply {
                company,
                actor: editor,
                target: AddressTarget::Desk(destination),
                expected: None,
                responder: Some(ConfigureResponder {
                    binding: destination_binding.configuration.id(),
                    expected_binding_revision: destination_binding.revision,
                    contract: channel_reply::native_contract(),
                }),
                approval_policy: None,
            },
            None,
        )
        .await
        .unwrap();

    seed_attempt_call_agent(&mut setup).await;
    let mut definition: serde_json::Value = serde_json::from_str(
        &crate::application::workflow::registry::example("agent.run")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["input_schema"] = MessageTriggerInput::schema();
    definition["steps"]["start"]["with"]["agent"] = json!({"literal":"attempt-caller"});
    let origin_binding =
        configured_definition(&mut setup, editor, origin, caller, None, definition).await;
    let binding = activate_call_fixture_binding(&mut setup, editor, origin_binding)
        .await
        .configuration
        .id();
    let eval = Uuid::new_v4();
    sqlx::query("UPDATE sandbox_companies SET locked_by_eval_run_id=$2 WHERE company_id=$1")
        .bind(company.as_uuid())
        .bind(eval)
        .execute(&mut **setup.transaction())
        .await
        .unwrap();
    setup.publish().await.unwrap();
    tx.commit().await.unwrap();

    let capability = EvalAttemptControl::for_fixture(company, eval);
    let input = thread_use_cases(p, "agents.test")
        .inject_sandbox(
            p,
            SandboxController::Attempt(&capability),
            SandboxInject {
                company,
                target: AddressTarget::Desk(origin),
                author,
                target_thread_id: None,
                reply_to: None,
                subject: Some("Attempt cross-desk request".into()),
                body: "Ask the configured desk".into(),
                content_level: AccessLevel::PUBLIC,
                mentions: vec![],
                key: IdempotencyKey::parse("attempt-call-input").unwrap(),
            },
        )
        .await
        .unwrap();
    assert!(input.accepted);
    let admission = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight);
    let messages = MessageAdmissions::new(p.clone(), admission, p.clone());
    let mut pending = messages
        .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    messages.process(pending.pop().unwrap()).await.unwrap();
    let (run, execution): (Uuid, Uuid) = sqlx::query_as(
        "SELECT run.id,execution.id FROM workflow_runs AS run JOIN workflow_executions AS execution
          ON execution.company_id=run.company_id AND execution.run_id=run.id AND execution.step_id='start'
         WHERE run.company_id=$1 AND run.binding_id=$2",
    )
    .bind(company.as_uuid())
    .bind(binding.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    p.attach_model_script(
        SandboxController::Attempt(&capability),
        SandboxFixtureScope {
            company,
            run: RunId::new(run),
            execution: ExecutionId::new(execution),
            level: AccessLevel::PUBLIC,
        },
        json!({"turns":[
            {"kind":"tool_calls","calls":[{"tool":"channel__call","arguments":{
                "channel_id":destination,"content":{"body":"Answer this attempt locally"}
            }}]},
            {"kind":"text","text":"\"The attempt desk answered\""}
        ]}),
    )
    .await
    .unwrap();
    let engine = WorkflowEngine::for_tests(p.clone());
    let notices = super::approval_test_support::notices(p);
    let worker = WorkflowWorker {
        port: p,
        handler: engine.handler(),
        notices: Some(&notices),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let stop = CancellationToken::new();
    let wake = tokio::sync::Notify::new();
    let (_, state) = tokio::join!(Box::pin(worker.run(&wake, &stop)), async {
        let terminal = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let state: String = sqlx::query_scalar(
                    "SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2",
                )
                .bind(company.as_uuid())
                .bind(run)
                .fetch_one(p.pool())
                .await
                .unwrap();
                if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                    return state;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        stop.cancel();
        terminal.expect("the attempt's cross-desk workflow settles")
    });
    assert_eq!(state, "succeeded");
    type AttemptCallRecord = (Uuid, Uuid, Uuid, Option<Uuid>, Uuid, bool, bool, String);
    let calls: Vec<AttemptCallRecord> = sqlx::query_as(
        "SELECT receipt.author_principal_id, parent.actor_standin_principal_id,
                child.actor_standin_principal_id, receipt.operator_user_id, receipt.eval_run_id,
                call.sandbox_control_id=parent.origin_sandbox_control_id AND
                  call.sandbox_control_id=child.origin_sandbox_control_id,
                call.run_as_standin_principal_id=child.actor_standin_principal_id AND
                  call.run_as_standin_membership_id=child.actor_standin_membership_id,
                child.state
           FROM workflow_channel_calls AS call JOIN workflow_runs AS child
             ON child.company_id=call.company_id AND child.id=call.child_run_id
           JOIN workflow_runs AS parent ON parent.company_id=call.company_id AND parent.id=call.run_id
           JOIN sandbox_control_receipts AS receipt
             ON receipt.company_id=call.company_id AND receipt.id=call.sandbox_control_id
          WHERE call.company_id=$1 AND parent.id=$2",
    ).bind(company.as_uuid()).bind(run).fetch_all(p.pool()).await.unwrap();
    assert_eq!(
        calls,
        [(
            author.as_uuid(),
            caller.as_uuid(),
            responder.as_uuid(),
            None,
            eval,
            true,
            true,
            "succeeded".into()
        )]
    );
    let result: serde_json::Value = sqlx::query_scalar(
        "SELECT committed_output FROM workflow_executions WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(execution)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(result, json!("The attempt desk answered"));
}

async fn activate_call_fixture_binding(
    setup: &mut SandboxBindingSetup<'_, '_>,
    editor: WorkflowActor,
    configure: PreparedBinding,
) -> crate::application::workflow::lifecycle::BindingState {
    let company = setup.company();
    let binding = configure.state().configuration.id();
    setup.save_binding(&configure).await.unwrap();
    let state = binding_rows::read_binding(setup.transaction(), company, binding)
        .await
        .unwrap()
        .unwrap();
    setup
        .save_binding(&provisioned_activation(editor, &state, true).unwrap())
        .await
        .unwrap();
    binding_rows::read_binding(setup.transaction(), company, binding)
        .await
        .unwrap()
        .unwrap()
}

async fn seed_attempt_call_agent(setup: &mut SandboxBindingSetup<'_, '_>) {
    use crate::{
        adapters::persistence::{
            agent::insert_agent_on,
            integration::email_binding::sync_principal_email_binding_on,
            participant::create_agent_principal_on,
            unit_resources::{ReachFrom, check_agent_model_reach_on},
        },
        application::{
            agent::{AgentKey, ModelSettings, ResolvedAgentDefinition, ResolvedAgentTool},
            services::test_support::{SCRIPTED_MODEL, SCRIPTED_PROVIDER},
            use_cases::agent::AgentWrite,
            workflow::channel_call::builtin_channel_call_snapshot,
        },
        entities::agent_capability::{AgentBuiltinTool, AgentId, AgentToolBinding},
    };
    let company = setup.company();
    let tx = setup.transaction();
    let agent = AgentId::new(Uuid::new_v4());
    let tool = AgentToolBinding::builtin(AgentBuiltinTool::ChannelCall);
    let instructions = "Ask only the configured destination desk.";
    let write = AgentWrite {
        name: "Attempt caller".into(),
        slug: "attempt-caller".into(),
        system_prompt: Some(instructions.into()),
        provider: Some(SCRIPTED_PROVIDER.into()),
        model: Some(SCRIPTED_MODEL.into()),
        tool_bindings: Some(vec![tool.clone()]),
        ..Default::default()
    };
    let stub = sqlx::query(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,sandbox_stub,models,default_for_unit)
         SELECT company_id,id,$2,true,ARRAY[$3],true FROM departments WHERE company_id=$1 AND is_root",
    ).bind(company.as_uuid()).bind(SCRIPTED_PROVIDER).bind(SCRIPTED_MODEL).execute(&mut **tx).await.unwrap();
    assert_eq!(stub.rows_affected(), 1);
    insert_agent_on(tx, agent.as_uuid(), Some(company.as_uuid()), &write)
        .await
        .unwrap();
    let principal = create_agent_principal_on(tx, company.as_uuid(), agent.as_uuid(), &write.name)
        .await
        .unwrap();
    let home = sqlx::query(
        "INSERT INTO department_members(company_id,department_id,principal_id,access_level)
         SELECT company_id,id,$2,0 FROM departments WHERE company_id=$1 AND is_root",
    )
    .bind(company.as_uuid())
    .bind(principal.as_uuid())
    .execute(&mut **tx)
    .await
    .unwrap();
    assert_eq!(home.rows_affected(), 1);
    sqlx::query(
        "INSERT INTO addresses(company_id,slug,target_kind,principal_id,is_primary)
         VALUES($1,$2,'principal',$3,true)",
    )
    .bind(company.as_uuid())
    .bind(&write.slug)
    .bind(principal.as_uuid())
    .execute(&mut **tx)
    .await
    .unwrap();
    sync_principal_email_binding_on(tx, company.as_uuid(), principal)
        .await
        .unwrap();
    let snapshot = builtin_channel_call_snapshot(company).unwrap();
    let definition = ResolvedAgentDefinition {
        company_id: company,
        agent_id: agent,
        key: AgentKey::parse(write.slug).unwrap(),
        instructions: instructions.into(),
        native_permissions: write.native_permissions,
        model: Some(ModelSettings {
            provider: crate::domain::workflow::TypeName::parse(SCRIPTED_PROVIDER).unwrap(),
            model: SCRIPTED_MODEL.into(),
            max_output_tokens: 1024,
        }),
        tools: vec![ResolvedAgentTool {
            binding: tool.clone(),
            input_schema: snapshot.contract.input_schema,
            output_schema: snapshot.contract.output_schema,
            policy: snapshot.policy,
            approval_required: false,
            unit_id: None,
        }],
        skills: vec![],
    };
    // Seed the immutable revision a future attempt installer supplies. Keep constraints and
    // runtime authorization enabled, and do not give the attempt's source editor a login seat.
    let content = String::from_utf8(definition.canonical_content().unwrap()).unwrap();
    let digest = definition.content_hash().unwrap();
    let revision = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agent_revisions(company_id,agent_id,id,draft_revision,content,digest)
         SELECT company_id,id,$3,draft_revision,$4,$5 FROM agents WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(agent.as_uuid())
    .bind(revision)
    .bind(content)
    .bind(digest.as_slice())
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_revision_bindings(company_id,agent_id,revision_id,binding_id,position)
         VALUES($1,$2,$3,$4,0)",
    )
    .bind(company.as_uuid())
    .bind(agent.as_uuid())
    .bind(revision)
    .bind(tool.id.as_uuid())
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_binding_grants(company_id,agent_id,binding_id) VALUES($1,$2,$3)",
    )
    .bind(company.as_uuid())
    .bind(agent.as_uuid())
    .bind(tool.id.as_uuid())
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_active_revisions(company_id,agent_id,revision_id) VALUES($1,$2,$3)",
    )
    .bind(company.as_uuid())
    .bind(agent.as_uuid())
    .bind(revision)
    .execute(&mut **tx)
    .await
    .unwrap();
    super::super::agent_authority::check_definition_on(
        tx,
        &definition,
        crate::application::workflow::publication::AgentUseMode::Tools,
    )
    .await
    .unwrap();
    check_agent_model_reach_on(
        tx,
        company,
        ReachFrom::Agent(agent.as_uuid()),
        definition.model.as_ref(),
        crate::app_error::UnitCheckStage::Admission,
    )
    .await
    .unwrap();
}

async fn verify_room_seats(kind: SandboxKind) {
    use crate::{
        adapters::persistence::{
            agent::insert_agent_on,
            channel::{insert_desk_addresses, write_channel_email_binding},
            integration::email_binding::sync_principal_email_binding_on,
            participant::create_agent_principal_on,
        },
        application::{
            ports::channel::ChannelWrite,
            use_cases::agent::AgentWrite,
            workflow::{
                lifecycle::provisioned_room_binding,
                room_turns::{RoomTurnQueue, RoomTurns},
            },
        },
        entities::room_addressing::MentionSpan,
    };
    let fixture = Fixture::new().await;
    let p = &fixture.persistence;
    let actor = fixture.target.actor;
    let original_author = PrincipalId::new(fixture.principal(actor.user_id()).await);
    let member = super::message_tests::support::member(&fixture, "admin").await;
    let original_seat = PrincipalId::new(fixture.principal(member).await);
    let mut tx = p.pool().begin().await.unwrap();
    let mut setup = SandboxBindingSetup::create(&mut tx, &command(&fixture, kind))
        .await
        .unwrap();
    let company = setup.company();
    let author = insert_seat(&mut setup, original_author, false).await;
    let seat = insert_seat(&mut setup, original_seat, true).await;
    let room = Uuid::new_v4();
    let agent_id = Uuid::new_v4();
    let root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(company.as_uuid())
            .fetch_one(&mut **setup.transaction())
            .await
            .unwrap();
    let agent = {
        let tx = setup.transaction();
        insert_agent_on(
            tx,
            agent_id,
            Some(company.as_uuid()),
            &AgentWrite {
                name: "Fixture helper".into(),
                slug: "fixture-helper".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let agent = create_agent_principal_on(tx, company.as_uuid(), agent_id, "Fixture helper")
            .await
            .unwrap();
        sqlx::query("INSERT INTO department_members(company_id,department_id,principal_id,access_level) VALUES($1,$2,$3,0)")
            .bind(company.as_uuid()).bind(root).bind(agent.as_uuid()).execute(&mut **tx).await.unwrap();
        sqlx::query(
            "INSERT INTO addresses(company_id,slug,target_kind,principal_id,is_primary)
                      VALUES($1,'fixture-helper','principal',$2,true)",
        )
        .bind(company.as_uuid())
        .bind(agent.as_uuid())
        .execute(&mut **tx)
        .await
        .unwrap();
        sync_principal_email_binding_on(tx, company.as_uuid(), agent)
            .await
            .unwrap();
        sqlx::query("INSERT INTO channels(id,company_id,name,access_mode,enabled,add_3rd_party,department_id,kind,created_by)
                      VALUES($1,$2,'Fixture room','members',true,false,$3,'room',$4)")
            .bind(room).bind(company.as_uuid()).bind(root)
            .bind(json!(crate::entities::creation::CreationProvenance::system()))
            .execute(&mut **tx).await.unwrap();
        let write = ChannelWrite {
            slug: "fixture-room".into(),
            enabled: true,
            ..Default::default()
        };
        insert_desk_addresses(tx, company.as_uuid(), room, &write.slug, &[])
            .await
            .unwrap();
        write_channel_email_binding(tx, company.as_uuid(), room, &write)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO room_members(company_id,channel_id,principal_id,created_by)
                      SELECT $1,$2,principal,$4 FROM unnest($3::uuid[]) AS principal",
        )
        .bind(company.as_uuid())
        .bind(room)
        .bind([author.as_uuid(), seat.as_uuid(), agent.as_uuid()])
        .bind(json!(
            crate::entities::creation::CreationProvenance::system()
        ))
        .execute(&mut **tx)
        .await
        .unwrap();
        agent
    };
    let mut definition = crate::application::workflow::channel_reply::examples::response_examples()
        .remove(0)
        .source;
    let mentions = json!({"type":"array","maxItems":16,"items":{"type":"string","maxLength":160}});
    definition["output_schema"]["properties"]["mentions"] = mentions.clone();
    definition["steps"]["start"]["with"]["output_schema"]["literal"]["properties"]["mentions"] =
        mentions;
    let pending =
        configured_definition(&mut setup, actor, room, seat, Some(agent_id), definition).await;
    let binding = pending.state().configuration.id();
    let changes = provisioned_room_binding(
        BindingTarget {
            company,
            actor,
            binding,
        },
        BindingRunAs::StandIn(seat),
        RelatedChannelId::new(room),
        agent,
        &pending.state().configuration,
    )
    .unwrap();
    for change in &changes {
        setup.save_binding(change).await.unwrap();
    }
    setup
        .save_response(
            &ConfigureChannelReply {
                company,
                actor,
                target: AddressTarget::Desk(room),
                expected: None,
                approval_policy: None,
                responder: Some(ConfigureResponder {
                    binding,
                    expected_binding_revision: changes[1].state().revision,
                    contract: channel_reply::room_contract(),
                }),
            },
            Some(agent),
        )
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    if kind == SandboxKind::Attempt {
        sqlx::query("UPDATE sandbox_companies SET locked_by_eval_run_id=$2 WHERE company_id=$1")
            .bind(company.as_uuid())
            .bind(eval)
            .execute(&mut **setup.transaction())
            .await
            .unwrap();
    }
    setup.publish().await.unwrap();
    tx.commit().await.unwrap();
    let capability = EvalAttemptControl::for_fixture(company, eval);
    let controller = if kind == SandboxKind::Attempt {
        SandboxController::Attempt(&capability)
    } else {
        SandboxController::Operator(actor)
    };
    let result = thread_use_cases(p, "agents.test")
        .inject_sandbox(
            p,
            controller,
            SandboxInject {
                company,
                target: AddressTarget::Desk(room),
                author,
                target_thread_id: None,
                reply_to: None,
                subject: Some("Fixture discussion".into()),
                body: "@fixture-helper Answer here".into(),
                content_level: AccessLevel::PUBLIC,
                mentions: vec![MentionSpan {
                    start: 0,
                    end: "@fixture-helper".len(),
                    principal: agent,
                }],
                key: IdempotencyKey::parse("sandbox-room-root").unwrap(),
            },
        )
        .await
        .unwrap();
    assert!(result.accepted, "{:?}", result.rejection);
    let service = || WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight);
    let messages = MessageAdmissions::new(p.clone(), service(), p.clone());
    let mut intents = messages
        .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
        .await
        .unwrap();
    assert_eq!(intents.len(), 1);
    messages.process(intents.pop().unwrap()).await.unwrap();
    let mut turns = p
        .claim_turns(MessageIntentWorkerId(Uuid::new_v4()), 1)
        .await
        .unwrap();
    assert_eq!(turns.len(), 1);
    RoomTurns::new(p.clone(), service())
        .process(turns.pop().unwrap())
        .await
        .unwrap();
    let ownership: (Uuid, Uuid, Uuid, Option<Uuid>, Option<Uuid>, bool) = sqlx::query_as(
        "SELECT discussion.initiator_principal_id,discussion.actor_standin_principal_id,
                run.actor_standin_principal_id,receipt.operator_user_id,receipt.eval_run_id,
                owned.owner_kind='room_turn' AND owned.origin_sandbox_control_id=discussion.sandbox_control_id
           FROM room_discussions AS discussion JOIN room_turns AS turn
             ON turn.company_id=discussion.company_id AND turn.discussion_id=discussion.id
           JOIN workflow_runs AS run ON run.company_id=turn.company_id AND run.id=turn.run_id
           JOIN sandbox_control_receipts AS receipt ON receipt.company_id=run.company_id AND receipt.id=run.origin_sandbox_control_id
           JOIN channel_reply_owners AS owned ON owned.company_id=run.company_id AND owned.run_id=run.id
          WHERE run.company_id=$1 AND run.binding_id=$2",
    ).bind(company.as_uuid()).bind(binding.as_uuid()).fetch_one(p.pool()).await.unwrap();
    let (operator, eval_id) = if kind == SandboxKind::Attempt {
        (None, Some(eval))
    } else {
        (Some(actor.user_id()), None)
    };
    assert_eq!(
        ownership,
        (
            author.as_uuid(),
            seat.as_uuid(),
            seat.as_uuid(),
            operator,
            eval_id,
            true
        )
    );
    Box::pin(publish_owned_response(p, company, binding)).await;
}

#[tokio::test]
async fn sandbox_auth_creating_binding_writer_rejects_reuse_and_mismatched_facts() {
    let fixture = Fixture::new().await;
    let p = &fixture.persistence;
    let actor = fixture.target.actor;
    let original = PrincipalId::new(fixture.principal(actor.user_id()).await);
    let mut tx = p.pool().begin().await.unwrap();
    let mut setup = SandboxBindingSetup::create(&mut tx, &command(&fixture, SandboxKind::Attempt))
        .await
        .unwrap();
    let company = setup.company();
    let local = insert_seat(&mut setup, original, false).await;
    let desk = insert_desk(&mut setup).await;
    let mismatched = configured(&mut setup, actor, desk, original).await;
    assert!(setup.save_binding(&mismatched).await.is_err());
    let configure = prepared_configuration(
        BindingTarget {
            company,
            actor,
            binding: WorkflowBindingId::new(Uuid::new_v4()),
        },
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
        mismatched.state().configuration.bundle().clone(),
        StatedConfiguration {
            params: json!({}),
            resources: None,
            run_as: BindingRunAs::StandIn(local),
            message_trigger: None,
        },
    )
    .unwrap();
    assert!(setup.save_binding(&configure).await.is_err());
    let wrong_editor = prepared_configuration(
        BindingTarget {
            company,
            actor: WorkflowActor::authenticated(Uuid::new_v4()).unwrap(),
            binding: WorkflowBindingId::new(Uuid::new_v4()),
        },
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
        mismatched.state().configuration.bundle().clone(),
        StatedConfiguration {
            params: json!({}),
            resources: None,
            run_as: BindingRunAs::StandIn(local),
            message_trigger: None,
        },
    )
    .unwrap();
    assert!(matches!(
        setup.save_binding(&wrong_editor).await,
        Err(AppError::NotFound(_))
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workflow_bindings WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_one(&mut **setup.transaction())
            .await
            .unwrap(),
        0
    );
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(company.as_uuid())
        .execute(&mut **setup.transaction())
        .await
        .unwrap();
    assert!(matches!(
        setup.save_binding(&configure).await,
        Err(AppError::NotFound(_))
    ));
    tx.rollback().await.unwrap();
    assert!(
        p.company_access(actor.user_id(), company.as_uuid())
            .await
            .unwrap()
            .is_none()
    );

    let (abandoned, _) = p
        .create_sandbox(&command(&fixture, SandboxKind::Attempt))
        .await
        .unwrap();
    let error = sqlx::query(
        "UPDATE sandbox_companies SET creation_xact=pg_current_xact_id() WHERE company_id=$1",
    )
    .bind(abandoned.id)
    .execute(p.pool())
    .await
    .unwrap_err();
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("sandbox_companies_lifecycle_update")
    );
}

#[tokio::test]
async fn sandbox_auth_creating_binding_writer_serializes_publication_and_revocation() {
    let fixture = Fixture::new().await;
    let p = &fixture.persistence;
    let mut request = command(&fixture, SandboxKind::Attempt);
    request.creator = super::message_tests::support::member(&fixture, "admin").await;
    request.ceiling = AccessLevel::PUBLIC;
    let mut tx = p.pool().begin().await.unwrap();
    let setup = SandboxBindingSetup::create(&mut tx, &request)
        .await
        .unwrap();
    let company = setup.company();
    let mut revoke = p.pool().begin().await.unwrap();
    {
        let lock = sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
            .bind(request.source.as_uuid())
            .execute(&mut *revoke);
        tokio::pin!(lock);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), &mut lock)
                .await
                .is_err()
        );
        setup.publish().await.unwrap();
        tx.commit().await.unwrap();
        lock.await.unwrap();
    }
    crate::adapters::persistence::test_support::revoke_membership(
        &mut revoke,
        request.source.as_uuid(),
        request.creator,
    )
    .await;
    revoke.commit().await.unwrap();
    let status: String =
        sqlx::query_scalar("SELECT status FROM sandbox_companies WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(status, "ready");
    let mut lost = p.pool().begin().await.unwrap();
    assert!(matches!(
        SandboxBindingSetup::create(&mut lost, &request).await,
        Err(AppError::NotFound(_))
    ));
    lost.rollback().await.unwrap();
}
