use super::*;
use crate::{
    application::{
        agent::{AgentPublicationKey, AgentPublicationScope, AgentPublications, PublishAgent},
        ports::sandbox::{CreateSandbox, SandboxPersistence},
        use_cases::agent::{AgentPersistence, AgentWrite},
        workflow::{
            binding::BindingRunAs,
            learning_steps::LearningReviewSource,
            polling::{PollCandidate, PollWork},
            registry,
            sandbox_control::{
                SandboxController, SandboxDecision, SandboxDecisionStore, SandboxFixtureScope,
                SandboxFixtureStore, SandboxScheduleFire,
            },
        },
    },
    entities::{
        agent_capability::AgentId,
        company::SandboxKind,
        learning::LearningSourceView,
        schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite},
    },
    use_cases::schedule::SchedulePersistence,
};

#[tokio::test]
async fn sandbox_memory_wall_workflow_load_and_save_use_scoped_fixtures_without_memory_service() {
    use crate::{
        adapters::memory_service::MemoryServiceHttp,
        application::workflow::{
            actions::SandboxEffectKind, activation::WorkflowActivation,
            sandbox_control::SandboxEffectFixture,
        },
        entities::agent_capability::{AgentBuiltinTool, AgentToolBinding},
        infra::memory_config::{MemoryServiceConfig, ProvisionerToken},
    };
    use sha2::{Digest, Sha256};

    let (mut f, _, standin) = Box::pin(learning_sandbox()).await;
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = MemoryServiceConfig {
        base_url: format!("http://{}", socket.local_addr().unwrap()),
        provisioner: ProvisionerToken::parse(secrecy::SecretString::from(concat!(
            "msk_adm_0190f1a2b3c44d5e8f9a0b1c2d3e4f50_",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        )))
        .unwrap(),
        request_timeout: Duration::from_secs(1),
        recall_deadline: Duration::from_millis(500),
        interactive_in_flight: 1,
        background_in_flight: 1,
    };
    let client = Arc::new(MemoryServiceHttp::new(&config).unwrap());
    f.engine = WorkflowEngine::for_tests(f.persistence.clone()).with_memory(
        client.clone(),
        client,
        config.provisioner.credential_id(),
        1,
    );
    let loaded = json!({
        "items":[{"id":Uuid::new_v4(),"scope":"root","kind":"fact","title":"Local fixture",
                  "content":"Sandbox-only memory","occurred_at":"2026-01-02T03:04:05Z",
                  "access_level":0,"revision":1}],
        "exposed_level":0,"omitted":0
    });
    let saved =
        json!({"saved":[{"id":Uuid::new_v4(),"revision":1}],"access_level":0,"replayed":false});
    for (operation, desk_name, expected) in [
        ("memory.load", "Memory load fixture", loaded),
        ("memory.save", "Memory save fixture", saved),
    ] {
        let desk = f.create_desk(f.root, desk_name, true).await;
        let source = serde_json::from_str(&registry::example(operation).unwrap().source).unwrap();
        let (_, _, binding) = f
            .publish_and_bind_seat(
                f.owner,
                f.root,
                desk,
                source,
                BindingRunAs::StandIn(standin),
                None,
            )
            .await;
        let schedule = local_schedule(&f, desk, binding).await;
        let missing = fire_schedule(&f, schedule, &format!("sandbox-{operation}-missing")).await;
        assert_eq!(f.drive_run_until(missing, &["failed"]).await, "failed");
        let missing_code: String = sqlx::query_scalar(
            "SELECT failure.workflow_failure_code FROM task_attempts AS failure
         JOIN background_tasks AS task ON task.id=failure.task_id
         JOIN workflow_executions AS execution ON execution.company_id=task.company_id
            AND execution.id=task.workflow_execution_id
         WHERE execution.company_id=$1 AND execution.run_id=$2",
        )
        .bind(f.company.as_uuid())
        .bind(missing.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(missing_code, "sandbox_no_fixture");
        let run = fire_schedule(&f, schedule, &format!("sandbox-{operation}-fixture")).await;
        let (execution, job): (Uuid, Uuid) = sqlx::query_as(
        "SELECT execution.id, job.id FROM workflow_executions AS execution JOIN background_tasks AS job
           ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id
          WHERE execution.company_id=$1 AND execution.run_id=$2",
    ).bind(f.company.as_uuid()).bind(run.as_uuid()).fetch_one(f.pool()).await.unwrap();
        let execution = ExecutionId::new(execution);
        let activated = f
            .persistence
            .activate(ActivationRequest {
                company: f.company,
                run,
                execution,
                job: WorkflowJobId(job),
            })
            .await
            .unwrap();
        let digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&activated.inputs).unwrap())
        );
        f.persistence
            .attach_effect_fixture(
                SandboxController::Operator(f.actor(f.owner)),
                SandboxEffectFixture {
                    scope: SandboxFixtureScope {
                        company: f.company,
                        run,
                        execution,
                        level: AccessLevel::PUBLIC,
                    },
                    kind: SandboxEffectKind::Memory,
                    operation: crate::domain::workflow::TypeName::parse(operation).unwrap(),
                    logical_key: IdempotencyKey::parse(format!(
                        "{}:{operation}",
                        execution.as_uuid()
                    ))
                    .unwrap(),
                    argument_digest: serde_json::from_value(json!(digest)).unwrap(),
                    result: expected.clone(),
                },
            )
            .await
            .unwrap();
        assert_eq!(f.drive_run_until(run, &["succeeded"]).await, "succeeded");
        let effects: Vec<(String, Value)> = sqlx::query_as(
            "SELECT operation,payload->'result' FROM sandbox_intercepted_effects
          WHERE company_id=$1 AND kind='memory' AND source_run_id=$2 AND source_execution_id=$3",
        )
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .bind(execution.as_uuid())
        .fetch_all(f.pool())
        .await
        .unwrap();
        assert_eq!(effects, vec![(operation.into(), expected)]);
    }

    let agent = AgentPersistence::create(
        &f.persistence,
        f.company.as_uuid(),
        AgentWrite {
            name: "Recall fixture".into(),
            slug: "recall-fixture".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Return the requested JSON result.".into()),
            tool_bindings: Some(vec![AgentToolBinding::builtin(
                AgentBuiltinTool::SearchMemory,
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
    let preview = f.persistence.preview_agent(scope).await.unwrap();
    f.persistence
        .publish_agent(PublishAgent {
            scope,
            expected_draft_revision: preview.draft_revision,
            expected_active_revision: preview.active_revision,
            key: AgentPublicationKey::parse("sandbox-recall-fixture").unwrap(),
        })
        .await
        .unwrap();
    let mut definition: Value =
        serde_json::from_str(&registry::example("agent.run").unwrap().source).unwrap();
    definition["steps"]["start"]["with"]["agent"] = json!({"literal":"recall-fixture"});
    let desk = f
        .create_desk(f.root, "Automatic recall fixture", true)
        .await;
    let (_, _, binding) = f
        .publish_and_bind_seat(
            f.owner,
            f.root,
            desk,
            definition,
            BindingRunAs::StandIn(standin),
            None,
        )
        .await;
    let schedule = local_schedule(&f, desk, binding).await;
    let run = fire_schedule(&f, schedule, "sandbox-automatic-recall").await;
    let execution: Uuid =
        sqlx::query_scalar("SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2")
            .bind(f.company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    f.persistence
        .attach_model_script(
            SandboxController::Operator(f.actor(f.owner)),
            SandboxFixtureScope {
                company: f.company,
                run,
                execution: ExecutionId::new(execution),
                level: AccessLevel::PUBLIC,
            },
            json!({"turns":[{"kind":"text","text":"\"local\""}]}),
        )
        .await
        .unwrap();
    assert_eq!(f.drive_run_until(run, &["succeeded"]).await, "succeeded");
    let local_attempts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_intercepted_effects WHERE company_id=$1 AND source_run_id=$2
          AND kind='memory' AND operation='memory.recall'",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(local_attempts, 1);

    assert!(
        tokio::time::timeout(Duration::from_millis(100), socket.accept())
            .await
            .is_err()
    );
    let namespaces: i64 =
        sqlx::query_scalar("SELECT count(*) FROM memory_namespaces WHERE company_id=$1")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(namespaces, 0);
}

#[tokio::test]
async fn sandbox_schedule_exclusion_worker_leaves_recurrence_and_explicit_fire_reuses_occurrence() {
    use crate::{
        adapters::persistence::workflow::schedule_test_support::schedulable_binding,
        application::workflow::{
            sandbox_control::SandboxScheduleStore,
            schedule_admission::{
                Materialized, ScheduleMaterializer, ScheduleMaterializerWorker,
                ScheduleOccurrences, ScheduleWorkerId,
            },
        },
    };
    use tokio_util::sync::CancellationToken;

    let (mut f, _, standin) = Box::pin(learning_sandbox()).await;
    let sandbox = f.company;
    let sandbox_desk = f.create_desk(f.root, "Scheduled sandbox", true).await;
    let definition = json!({
        "format_version":1,"workflow_id":Uuid::nil(),"input_schema":{"type":"object"},
        "parameter_schema":{"type":"object"},"output_schema":{"type":"object"},
        "resources":[],"entry":"start","steps":{"start":{"type":"data.map","with":{
            "value":{"literal":{"ok":true}},"output_schema":{"literal":{"type":"object"}}
        },"routes":{"success":"$end"}}},"limits":{"max_steps":10,"max_context_bytes":65536}
    });
    let (_, _, binding) = f
        .publish_and_bind_seat(
            f.owner,
            f.root,
            sandbox_desk,
            definition,
            BindingRunAs::StandIn(standin),
            None,
        )
        .await;
    let sandbox_schedule = local_schedule(&f, sandbox_desk, binding).await;

    let production: Uuid =
        sqlx::query_scalar("SELECT source_company_id FROM sandbox_companies WHERE company_id=$1")
            .bind(sandbox.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    f.company = CompanyId::new(production);
    f.root = DepartmentId::new(f.persistence.test_root_unit(production).await);
    let production_desk = f.create_desk(f.root, "Scheduled production", true).await;
    let production_binding = schedulable_binding(&f.persistence, production, f.owner).await;
    let production_schedule = local_schedule(
        &f,
        production_desk,
        WorkflowBindingId::new(production_binding),
    )
    .await;
    let due = chrono::Utc::now() - chrono::Duration::minutes(1);
    sqlx::query("UPDATE channel_schedules SET enabled=true,next_run_at=$1 WHERE id=ANY($2)")
        .bind(due)
        .bind(&[production_schedule, sandbox_schedule][..])
        .execute(f.pool())
        .await
        .unwrap();

    let services = f.engine.services();
    let worker = ScheduleMaterializerWorker {
        materializer: ScheduleMaterializer::new(f.persistence.clone(), services.service()),
        worker: ScheduleWorkerId(Uuid::new_v4()),
        poll: std::time::Duration::from_millis(10),
    };
    let stop = CancellationToken::new();
    let task = tokio::spawn({
        let stop = stop.clone();
        async move { worker.run(&stop).await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        loop {
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM schedule_runs WHERE schedule_id=$1 AND run_id IS NOT NULL",
            )
            .bind(production_schedule)
            .fetch_one(f.pool())
            .await
            .unwrap();
            if count == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let command = SandboxScheduleFire {
        company: sandbox,
        schedule: sandbox_schedule,
        key: IdempotencyKey::parse("named-sandbox-fire").unwrap(),
    };
    let controller = || SandboxController::Operator(f.actor(f.owner));
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM schedule_runs WHERE schedule_id=$1")
        .bind(sandbox_schedule)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(before, 0);
    let reserved = f
        .persistence
        .reserve_schedule_fire(controller(), &command)
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        services.fire_sandbox_schedule(controller(), &command),
        services.fire_sandbox_schedule(controller(), &command),
    );
    assert_eq!(first.unwrap(), reserved);
    assert_eq!(second.unwrap(), reserved);
    wait_materialized(f.pool(), reserved).await;
    stop.cancel();
    task.await.unwrap();
    let (user, seat): (Option<Uuid>, Uuid) = sqlx::query_as(
        "SELECT run.actor_id,run.actor_standin_principal_id FROM schedule_runs AS occurrence
         JOIN workflow_runs AS run ON run.company_id=occurrence.company_id AND run.id=occurrence.run_id
         WHERE occurrence.schedule_id=$1 AND occurrence.id=$2")
        .bind(sandbox_schedule).bind(reserved).fetch_one(f.pool()).await.unwrap();
    assert_eq!(user, None);
    assert_eq!(seat, standin.as_uuid());
    let (enabled, unchanged, total): (bool, bool, i64) = sqlx::query_as(
        "SELECT schedule.enabled,schedule.next_run_at=$2,(SELECT count(*) FROM schedule_runs WHERE schedule_id=schedule.id)
         FROM channel_schedules AS schedule WHERE schedule.id=$1")
        .bind(sandbox_schedule).bind(due).fetch_one(f.pool()).await.unwrap();
    assert_eq!((enabled, unchanged, total), (true, true, 1));

    // Let the real admission fence hold the next fire with an existing queued run.
    f.persistence
        .configure_capacity(
            crate::application::workflow::capacity::WorkflowCapacityPolicy::new(8, 4).unwrap(),
        )
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_capacity_policy SET queued_run_limit=1 WHERE singleton")
        .execute(f.pool())
        .await
        .unwrap();
    let deferred = services
        .fire_sandbox_schedule(
            controller(),
            &SandboxScheduleFire {
                key: IdempotencyKey::parse("deferred-sandbox-fire").unwrap(),
                company: sandbox,
                schedule: sandbox_schedule,
            },
        )
        .await
        .unwrap();
    let (state, attempts, delayed): (String, i32, bool) = sqlx::query_as(
        "SELECT materialization_status,materialization_attempts,materialization_available_at>clock_timestamp()
           FROM schedule_runs WHERE id=$1 AND run_id IS NULL",
    )
    .bind(deferred)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!((state.as_str(), attempts, delayed), ("pending", 0, true));

    let interrupted = f
        .persistence
        .reserve_schedule_fire(
            controller(),
            &SandboxScheduleFire {
                key: IdempotencyKey::parse("interrupted-sandbox-fire").unwrap(),
                ..command
            },
        )
        .await
        .unwrap();
    let abandoned = ScheduleWorkerId(Uuid::new_v4());
    let old = f
        .persistence
        .claim_occurrence(
            sandbox,
            interrupted,
            abandoned,
            chrono::Utc::now() + chrono::Duration::milliseconds(200),
        )
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE workflow_capacity_policy SET queued_run_limit=3 WHERE singleton")
        .execute(f.pool())
        .await
        .unwrap();
    let materializer = ScheduleMaterializer::new(f.persistence.clone(), services.service());
    let worker = ScheduleMaterializerWorker {
        materializer: ScheduleMaterializer::new(f.persistence.clone(), services.service()),
        worker: ScheduleWorkerId(Uuid::new_v4()),
        poll: std::time::Duration::from_millis(25),
    };
    let stop = CancellationToken::new();
    let task = tokio::spawn({
        let stop = stop.clone();
        async move { worker.run(&stop).await }
    });
    tokio::join!(
        wait_materialized(f.pool(), deferred),
        wait_materialized(f.pool(), interrupted),
    );
    stop.cancel();
    task.await.unwrap();
    assert_eq!(
        materializer.materialize(abandoned, &old).await.unwrap(),
        Materialized::LeaseLost
    );
    let (enabled, unchanged, fires, runs, interrupted_attempts): (bool, bool, i64, i64, i32) =
        sqlx::query_as(
            "SELECT schedule.enabled,schedule.next_run_at=$2,count(occurrence.id),count(DISTINCT occurrence.run_id),
                    max(occurrence.materialization_attempts) FILTER (WHERE occurrence.id=$3)
               FROM channel_schedules AS schedule JOIN schedule_runs AS occurrence ON occurrence.schedule_id=schedule.id
              WHERE schedule.id=$1 GROUP BY schedule.id",
        )
        .bind(sandbox_schedule)
        .bind(due)
        .bind(interrupted)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(
        (enabled, unchanged, fires, runs, interrupted_attempts),
        (true, true, 3, 3, 2)
    );
}

async fn wait_materialized(pool: &sqlx::PgPool, occurrence: Uuid) {
    tokio::time::timeout(std::time::Duration::from_secs(22), async {
        loop {
            let done: bool = sqlx::query_scalar(
                "SELECT materialization_status='materialized' AND run_id IS NOT NULL
                   FROM schedule_runs WHERE id=$1",
            )
            .bind(occurrence)
            .fetch_one(pool)
            .await
            .unwrap();
            if done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("worker materializes the accepted fire without a second command");
}

#[tokio::test]
async fn sandbox_identity_controlled_reply_settles_exact_wait_and_replays() {
    use crate::{
        adapters::{
            http::routes::SandboxControlHarness, persistence::test_support::thread_use_cases,
        },
        application::workflow::{sandbox_control::SandboxInject, triggers::MessageTriggerInput},
        entities::{address::AddressTarget, message::CanonicalMessageId},
    };
    use axum::http::StatusCode;
    let (f, _, seat, author) = Box::pin(sandbox_with_standins(true)).await;
    let author = author.unwrap();
    let source_desk = f.create_desk(f.root, "Reply caller", true).await;
    let reply_desk = f.create_desk(f.root, "Reply destination", true).await;
    let mut definition: Value =
        serde_json::from_str(&registry::example("message.send").unwrap().source).unwrap();
    definition["steps"]["start"]["with"]["destinations"] =
        json!({"literal":[{"kind":"channel","id":reply_desk}]});
    definition["steps"]["start"]["routes"]["success"] = json!("answer");
    definition["steps"]["answer"] = json!({"type":"wait.event","with":{
        "event":{"literal":"message.reply"},
        "correlation":{"ref":"/steps/start/output/messages/0/message_id"},
        "deadline":{"literal":(Utc::now()+chrono::Duration::minutes(10)).to_rfc3339()},
        "payload_schema":{"literal":MessageTriggerInput::schema()}
    },"routes":{"success":"$end"}});
    let (_, _, binding) = f
        .publish_and_bind_seat(
            f.owner,
            f.root,
            source_desk,
            definition,
            BindingRunAs::StandIn(seat),
            None,
        )
        .await;
    let schedule = local_schedule(&f, source_desk, binding).await;
    let run = fire_schedule(&f, schedule, "sandbox-owed-reply").await;
    assert_eq!(f.drive_run_until(run, &["waiting"]).await, "waiting");
    let (thread, message): (Uuid, Uuid) = sqlx::query_as(
        "SELECT thread_id,message_id FROM workflow_message_destinations WHERE company_id=$1 AND run_id=$2",
    ).bind(f.company.as_uuid()).bind(run.as_uuid()).fetch_one(f.pool()).await.unwrap();
    let choices = f
        .persistence
        .sandbox_reply_choices(
            f.company,
            f.owner,
            AddressTarget::Desk(reply_desk),
            thread,
            message,
        )
        .await
        .unwrap();
    assert!(
        choices
            .iter()
            .any(|(principal, _)| *principal == author.as_uuid())
    );
    let threads = thread_use_cases(&f.persistence, "agents.test");
    let controller = || SandboxController::Operator(f.actor(f.owner));
    let reply = |target, text: &str| SandboxInject {
        company: f.company,
        target,
        author,
        target_thread_id: Some(thread),
        reply_to: Some(CanonicalMessageId::new(message)),
        subject: None,
        body: text.to_owned(),
        content_level: AccessLevel::PUBLIC,
        mentions: vec![],
        key: IdempotencyKey::parse("sandbox-answer-1").unwrap(),
    };
    assert!(matches!(
        threads
            .inject_sandbox(
                &f.persistence,
                controller(),
                reply(AddressTarget::Desk(source_desk), "Wrong desk")
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    let router = SandboxControlHarness::new(&f.persistence, f.engine.services());
    let path = format!(
        "/api/companies/{}/sandbox/reply/{message}",
        f.company.as_uuid()
    );
    let payload = json!({
        "desk":reply_desk,"author":author.as_uuid(),"thread":thread,
        "body":"A canonical local answer","content_level":0,"command_key":"sandbox-answer-1"
    });
    assert_eq!(
        router.submit(&path, None, payload.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut wrong_thread = payload.clone();
    wrong_thread["thread"] = json!(Uuid::new_v4());
    assert_eq!(
        router.submit(&path, Some(f.owner), wrong_thread).await.0,
        StatusCode::NOT_FOUND
    );
    let answer = || router.submit(&path, Some(f.owner), payload.clone());
    let (first, replay) = tokio::join!(answer(), answer());
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    assert_eq!(first, replay);
    assert!(first.1["message_id"].is_string());
    assert_eq!(first.1["thread_id"], json!(thread));
    assert_eq!(f.drive_run_until(run, &["succeeded"]).await, "succeeded");
    assert!(
        f.persistence
            .sandbox_reply_choices(
                f.company,
                f.owner,
                AddressTarget::Desk(reply_desk),
                thread,
                message,
            )
            .await
            .unwrap()
            .is_empty()
    );
    let result: Vec<(Uuid, Uuid, String, Option<String>)> = sqlx::query_as(
        "SELECT receipt.author_principal_id,receipt.operator_user_id,event.event_name,event.payload->>'message'
           FROM sandbox_control_receipts AS receipt JOIN workflow_wait_events AS event
             ON event.company_id=receipt.company_id AND event.run_id=receipt.target_reply_run_id
            AND event.correlation=receipt.target_reply_message_id::text
          WHERE receipt.company_id=$1 AND receipt.target_reply_run_id=$2 AND receipt.kind='reply'",
    ).bind(f.company.as_uuid()).bind(run.as_uuid()).fetch_all(f.pool()).await.unwrap();
    assert_eq!(
        result,
        [(
            author.as_uuid(),
            f.owner,
            "message.reply".into(),
            Some("A canonical local answer".into())
        )]
    );
}

#[tokio::test]
async fn sandbox_identity_cross_desk_call_uses_destination_seat_and_original_controller() {
    use super::super::channel_call_support::{destination, literal};
    use crate::{
        application::workflow::channel_reply::{
            ChannelReplies, ConfigureChannelReply, ConfigureResponder,
        },
        entities::{
            address::AddressTarget,
            agent_capability::{AgentBuiltinTool, AgentToolBinding},
        },
    };
    let (f, _, caller, responder) = Box::pin(sandbox_with_standins(true)).await;
    let responder = responder.unwrap();
    let caller_desk = f.create_desk(f.root, "Caller desk", true).await;
    let destination_desk = f.create_desk(f.root, "Destination desk", true).await;
    let (_, _, response) = f
        .publish_and_bind_seat(
            f.owner,
            f.root,
            destination_desk,
            destination(None),
            BindingRunAs::StandIn(responder),
            Some(crate::domain::workflow::MessageTrigger::Any),
        )
        .await;
    let state = super::super::super::binding_rows::read_binding(
        &mut f.pool().acquire().await.unwrap(),
        f.company,
        response,
    )
    .await
    .unwrap()
    .unwrap();
    f.persistence
        .configure_channel_reply(ConfigureChannelReply {
            company: f.company,
            target: AddressTarget::Desk(destination_desk),
            actor: f.actor(f.owner),
            expected: None,
            approval_policy: None,
            responder: Some(ConfigureResponder {
                binding: response,
                expected_binding_revision: state.revision,
                contract: literal("A local desk response"),
            }),
        })
        .await
        .unwrap();

    let assistant = AgentPersistence::create(
        &f.persistence,
        f.company.as_uuid(),
        AgentWrite {
            name: "Calling assistant".into(),
            slug: "calling-assistant".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Ask the configured desk".into()),
            tool_bindings: Some(vec![AgentToolBinding::builtin(
                AgentBuiltinTool::ChannelCall,
            )]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let scope = AgentPublicationScope {
        company: f.company,
        actor: f.actor(f.owner),
        agent: AgentId::new(assistant.id),
    };
    let preview = f.persistence.preview_agent(scope).await.unwrap();
    f.persistence
        .publish_agent(PublishAgent {
            scope,
            expected_draft_revision: preview.draft_revision,
            expected_active_revision: preview.active_revision,
            key: AgentPublicationKey::parse("publish-sandbox-caller").unwrap(),
        })
        .await
        .unwrap();
    let mut source: Value =
        serde_json::from_str(&registry::example("agent.run").unwrap().source).unwrap();
    source["steps"]["start"]["with"]["agent"] = json!({"literal": "calling-assistant"});
    let (_, _, root_binding) = f
        .publish_and_bind_seat(
            f.owner,
            f.root,
            caller_desk,
            source,
            BindingRunAs::StandIn(caller),
            None,
        )
        .await;
    let schedule = local_schedule(&f, caller_desk, root_binding).await;
    let run = fire_schedule(&f, schedule, "sandbox-ask-other-desk").await;
    let execution: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND step_id='start'",
    )
    .bind(f.company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.persistence
        .attach_model_script(
            SandboxController::Operator(f.actor(f.owner)),
            SandboxFixtureScope {
                company: f.company,
                run,
                execution: ExecutionId::new(execution),
                level: AccessLevel::PUBLIC,
            },
            json!({"turns":[
                {"kind":"tool_calls","calls":[{"tool":"channel__call","arguments":{
                    "channel_id":destination_desk,"content":{"body":"Please answer locally"}
                }}]},
                {"kind":"text","text":"\"The local desk answered\""}
            ]}),
        )
        .await
        .unwrap();
    assert_eq!(f.drive_run_until(run, &["succeeded"]).await, "succeeded");
    type LocalCallRecord = (Uuid, Uuid, Uuid, Uuid, bool, bool, bool, String);
    let records: Vec<LocalCallRecord> = sqlx::query_as(
        "SELECT root.actor_standin_principal_id, child.actor_standin_principal_id,
                call.run_as_standin_principal_id, receipt.operator_user_id,
                call.sandbox_control_id=root.origin_sandbox_control_id,
                call.sandbox_control_id=child.origin_sandbox_control_id,
                call.run_as_standin_membership_id=child.actor_standin_membership_id, child.state
           FROM workflow_channel_calls AS call JOIN workflow_runs AS child
             ON child.company_id=call.company_id AND child.id=call.child_run_id
           JOIN workflow_runs AS root ON root.company_id=call.company_id AND root.id=call.run_id
           JOIN sandbox_control_receipts AS receipt ON receipt.company_id=call.company_id AND receipt.id=call.sandbox_control_id
          WHERE call.company_id=$1 AND root.id=$2",
    ).bind(f.company.as_uuid()).bind(run.as_uuid()).fetch_all(f.pool()).await.unwrap();
    assert_eq!(
        records,
        [(
            caller.as_uuid(),
            responder.as_uuid(),
            responder.as_uuid(),
            f.owner,
            true,
            true,
            true,
            "succeeded".into()
        )]
    );
}

#[tokio::test]
async fn sandbox_model_wall_learning_review_uses_local_script_and_simulated_managers() {
    Box::pin(verify_local_learning_review()).await;
}

async fn verify_local_learning_review() {
    let (f, second, standin, reviewer) = Box::pin(sandbox_with_standins(true)).await;
    let reviewer = reviewer.unwrap();
    let department = f
        .create_dept("Support", "sandbox-learning-support", None)
        .await
        .id;
    sqlx::query("UPDATE departments SET learning_mode='review' WHERE company_id=$1 AND id=$2")
        .bind(f.company.as_uuid())
        .bind(department.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let desk = f.create_desk(department, "Shared evidence", false).await;
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(second)
        .execute(f.pool())
        .await
        .unwrap();
    let grants = sqlx::query(
        "INSERT INTO channel_principal_grants(company_id,channel_id,principal_id,capability,provenance)
         SELECT company_id,$2,id,'view','manager' FROM principals
          WHERE company_id=$1 AND (user_id=$3 OR id=ANY($4))",
    )
    .bind(f.company.as_uuid())
    .bind(desk)
    .bind(second)
    .bind([standin.as_uuid(), reviewer.as_uuid()])
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(grants.rows_affected(), 3);
    let source = json!({
        "format_version":1,"workflow_id":Uuid::nil(),"input_schema":{"type":"object"},
        "parameter_schema":{"type":"object"},"output_schema":{"type":"object"},
        "resources":[],"entry":"start","steps":{"start":{"type":"data.map","with":{
            "value":{"literal":{"ok":true}},"output_schema":{"literal":{"type":"object"}}
        },"routes":{"success":"$end"}}},"limits":{"max_steps":10,"max_context_bytes":65536}
    });
    let (_, _, source_binding) = f
        .publish_and_bind_seat(
            f.owner,
            department,
            desk,
            source,
            BindingRunAs::StandIn(standin),
            None,
        )
        .await;
    let source_schedule = local_schedule(&f, desk, source_binding).await;
    let source_run = fire_schedule(&f, source_schedule, "sandbox-learning-evidence").await;
    stamp_source_run(&f, source_run).await;
    assert_eq!(
        f.drive_run_until(source_run, &["succeeded"]).await,
        "succeeded"
    );
    let signal = f
        .insert_signal(
            department,
            desk,
            source_run,
            None,
            None,
            "New behavior evidence",
            AccessLevel::L3,
            "pending",
            None,
        )
        .await;
    sqlx::query("UPDATE learning_signals SET scope_hint='department' WHERE id=$1")
        .bind(signal)
        .execute(f.pool())
        .await
        .unwrap();
    let learning = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: department,
                },
                kind: LearningKind::Rule,
                text: "Level three source-backed rule".into(),
                label: None,
                access_level: AccessLevel::L3,
            },
        )
        .await
        .unwrap();
    let fold_source = f
        .learning
        .add_manual(
            f.owner,
            f.company,
            AddLearning {
                scope: LearningScope::Department {
                    department_id: department,
                },
                kind: LearningKind::Rule,
                text: "Retain the local audit trail".into(),
                label: None,
                access_level: AccessLevel::L3,
            },
        )
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO learning_sources(company_id,learning_id,signal_id,channel_id,kind,external,access_level,author,captured_at)
         SELECT company_id,$2,id,channel_id,kind,external,access_level,author,created_at
         FROM learning_signals WHERE id=$1",
    ).bind(signal).bind(learning.id.as_uuid()).execute(f.pool()).await.unwrap();
    for actor in [f.owner, second] {
        let overview = f
            .learning
            .department_overview(actor, f.company, department)
            .await
            .unwrap();
        let evidence = overview
            .active
            .iter()
            .find(|row| row.id == learning.id)
            .unwrap();
        assert!(
            matches!(evidence.sources.as_slice(), [LearningSourceView::Visible {signal_id, ..}] if *signal_id == signal)
        );
    }
    let change = json!({
        "op":"edit","target":learning.id.as_uuid(),"scope":{"kind":"department","department_id":department.as_uuid()},
        "kind":"rule","text":"Updated level three rule","level":3,
        "sources":[signal],"rationale":"Clarify the retained evidence"
    });
    let fold = json!({
        "scope":{"kind":"department","department_id":department.as_uuid()},
        "target":{"kind":"new","slug":"local-audit-skill","name":"Local audit","description":"Keep the local audit trail"},
        "instructions":"Retain the audit trail before applying the case.",
        "absorbs":[fold_source.id.as_uuid()],"rationale":"Consolidate the local practice"
    });
    let (schedule, provider) = prepare_learning_pass(&f, department, standin).await;
    let pass_desk = f.pass_desk(department).await;
    sqlx::query("INSERT INTO channel_principal_grants(company_id,channel_id,principal_id,capability,provenance)
        VALUES($1,$2,$3,'view','manager')")
        .bind(f.company.as_uuid()).bind(pass_desk).bind(reviewer.as_uuid())
        .execute(f.pool()).await.unwrap();
    let (pass, decision) = review_learning_proposal(
        &f,
        schedule,
        "sandbox-learning-review",
        &change,
        std::slice::from_ref(&fold),
    )
    .await;
    grant_pass_desk_view(&f, department, second, decision).await;
    assert_learning_review(
        &f,
        second,
        [standin, reviewer],
        source_run,
        signal,
        decision,
    )
    .await;
    approve_local_learning(
        &f,
        decision,
        reviewer,
        &change,
        &[fold],
        "accept-local-learning",
    )
    .await;
    assert_eq!(f.drive_run_until(pass, &["succeeded"]).await, "succeeded");
    let review_result = f.step_output(pass, "apply_review").await.unwrap();
    assert_eq!(review_result["applied"][0]["op"], "edit", "{review_result}");
    assert_eq!(
        review_result["applied_folds"].as_array().map(Vec::len),
        Some(1),
        "{review_result}"
    );
    let applied: (Uuid, Uuid, Uuid, String, String, Uuid) = sqlx::query_as(
        "SELECT run.actor_standin_principal_id,receipt.author_principal_id,
                event.actor_standin_principal_id,learning.created_by->>'actor_type',learning.text,receipt.operator_user_id
           FROM learnings AS learning
           JOIN workflow_decisions AS decision ON decision.company_id=learning.company_id AND decision.id=learning.decision_id
           JOIN workflow_runs AS run ON run.company_id=decision.company_id AND run.id=decision.run_id
           JOIN sandbox_control_receipts AS receipt ON receipt.company_id=decision.company_id AND receipt.id=decision.sandbox_control_id
           JOIN workflow_run_events AS event ON event.company_id=decision.company_id AND event.run_id=decision.run_id
             AND event.execution_id=decision.execution_id AND event.sandbox_control_id=receipt.id
             AND event.event_kind='decision_submitted'
          WHERE learning.company_id=$1 AND learning.replaces_id=$2 AND run.id=$3",
    ).bind(f.company.as_uuid()).bind(learning.id.as_uuid()).bind(pass.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(
        applied,
        (
            standin.as_uuid(),
            reviewer.as_uuid(),
            reviewer.as_uuid(),
            "system".into(),
            "Updated level three rule".into(),
            f.owner
        )
    );
    let folded: (String, i64, bool) = sqlx::query_as(
        "SELECT absorbed.state,
                (SELECT count(*) FROM skill_revisions WHERE company_id=skill.company_id AND skill_id=skill.id),
                revision.decision_id=$3 AND revision.created_by->>'actor_type'='system'
           FROM learnings AS absorbed JOIN skill_revisions AS revision
             ON revision.company_id=absorbed.company_id AND revision.id=absorbed.folded_into
           JOIN skills AS skill ON skill.company_id=revision.company_id AND skill.id=revision.skill_id
          WHERE absorbed.company_id=$1 AND absorbed.id=$2 AND skill.slug='local-audit-skill'",
    ).bind(f.company.as_uuid()).bind(fold_source.id.as_uuid()).bind(decision.0).fetch_one(f.pool()).await.unwrap();
    assert_eq!(folded, ("retired".into(), 1, true));

    sqlx::query("UPDATE departments SET learning_mode='auto' WHERE company_id=$1 AND id=$2")
        .bind(f.company.as_uuid())
        .bind(department.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let automatic_signal = f
        .insert_signal(
            department,
            desk,
            source_run,
            None,
            None,
            "Automatic local evidence",
            AccessLevel::L3,
            "pending",
            None,
        )
        .await;
    let automatic_change = json!({"op":"add","scope":{"kind":"department","department_id":department.as_uuid()},
        "kind":"rule","text":"Automatically applied local rule","level":3,"sources":[automatic_signal],"rationale":"Apply an eligible local change"});
    let automatic = scripted_learning_pass(
        &f,
        schedule,
        "sandbox-learning-auto",
        &automatic_change,
        &[],
    )
    .await;
    assert_eq!(
        f.drive_run_until(automatic, &["succeeded"]).await,
        "succeeded"
    );
    let automatic_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM learnings WHERE company_id=$1 AND pass_run_id=$2 AND decision_id IS NULL
          AND created_by->>'actor_type'='system' AND text='Automatically applied local rule'",
    ).bind(f.company.as_uuid()).bind(automatic.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(automatic_rows, 1);

    sqlx::query("UPDATE departments SET learning_mode='review' WHERE company_id=$1 AND id=$2")
        .bind(f.company.as_uuid())
        .bind(department.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let revoked_signal = f
        .insert_signal(
            department,
            desk,
            source_run,
            None,
            None,
            "Evidence awaiting a local reviewer",
            AccessLevel::L3,
            "pending",
            None,
        )
        .await;
    let revoked_change = json!({"op":"add","scope":{"kind":"department","department_id":department.as_uuid()},
        "kind":"rule","text":"A revoked reviewer cannot apply this","level":3,"sources":[revoked_signal],"rationale":"Test current reviewer authority"});
    let (revoked, denied_decision) = review_learning_proposal(
        &f,
        schedule,
        "sandbox-learning-revoked",
        &revoked_change,
        &[],
    )
    .await;
    approve_local_learning(
        &f,
        denied_decision,
        reviewer,
        &revoked_change,
        &[],
        "accept-before-revocation",
    )
    .await;
    let revoked_roles = sqlx::query("DELETE FROM department_roles WHERE company_id=$1 AND department_id=$2 AND principal_id=$3 AND role='admin'")
        .bind(f.company.as_uuid()).bind(f.root.as_uuid()).bind(reviewer.as_uuid()).execute(f.pool()).await.unwrap().rows_affected();
    assert_eq!(revoked_roles, 1);
    assert_eq!(f.drive_run_until(revoked, &["failed"]).await, "failed");
    let denied_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM learnings WHERE company_id=$1 AND pass_run_id=$2")
            .bind(f.company.as_uuid())
            .bind(revoked.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(denied_rows, 0);
    assert_eq!(provider.finish().await.unwrap(), 0);
}

async fn stamp_source_run(f: &FoldFixture, run: RunId) {
    use crate::adapters::persistence::workflow::knowledge::raise_content_level_on;
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE")
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    raise_content_level_on(&mut tx, f.company, run, AccessLevel::L3)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE")
        .bind(f.company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let error = raise_content_level_on(&mut tx, f.company, run, AccessLevel::L4)
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::Forbidden(message)
        if message.contains("sandbox access-level ceiling")));
    tx.rollback().await.unwrap();
}

async fn learning_sandbox() -> (FoldFixture, Uuid, PrincipalId) {
    let (fixture, admin, standin, _) = sandbox_with_standins(false).await;
    (fixture, admin, standin)
}

async fn sandbox_with_standins(
    extra: bool,
) -> (FoldFixture, Uuid, PrincipalId, Option<PrincipalId>) {
    let mut f = FoldFixture::new().await;
    let (second, principal) = f.add_member(AccessLevel::L3).await;
    f.departments
        .assign_role(
            f.owner,
            f.company.as_uuid(),
            f.root,
            DepartmentRoleAssignment {
                role: DepartmentRole::Admin,
                principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    let (company, _) = f
        .persistence
        .create_sandbox(&CreateSandbox {
            source: f.company,
            creator: f.owner,
            kind: SandboxKind::Interactive,
            label: "Learning sandbox".into(),
            ttl: chrono::Duration::minutes(20),
            ceiling: AccessLevel::L3,
        })
        .await
        .unwrap();
    let standin = f
        .persistence
        .create_standin(CompanyId::new(company.id), principal)
        .await
        .unwrap();
    let root = f.persistence.test_root_unit(company.id).await;
    let extra = if extra {
        let owner: Uuid =
            sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
                .bind(f.company.as_uuid())
                .bind(f.owner)
                .fetch_one(f.pool())
                .await
                .unwrap();
        Some(
            f.persistence
                .create_standin(CompanyId::new(company.id), PrincipalId::new(owner))
                .await
                .unwrap(),
        )
    } else {
        None
    };
    for seat in std::iter::once(standin).chain(extra) {
        sqlx::query("INSERT INTO department_members(company_id,department_id,principal_id,access_level) VALUES($1,$2,$3,3)")
            .bind(company.id).bind(root).bind(seat.as_uuid()).execute(f.pool()).await.unwrap();
        sqlx::query("INSERT INTO department_roles(company_id,department_id,principal_id,role) VALUES($1,$2,$3,'admin')")
            .bind(company.id).bind(root).bind(seat.as_uuid()).execute(f.pool()).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,sandbox_stub,models,default_for_unit)
         VALUES($1,$2,$3,true,ARRAY[$4],true)",
    ).bind(company.id).bind(root).bind(SCRIPTED_PROVIDER).bind(SCRIPTED_MODEL).execute(f.pool()).await.unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(company.id)
        .execute(f.pool())
        .await
        .unwrap();
    f.company = CompanyId::new(company.id);
    f.root = DepartmentId::new(root);
    let access = CompanyPersistence::company_access(&f.persistence, second, company.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(access.access_level, AccessLevel::L3);
    (f, second, standin, extra)
}

async fn local_schedule(f: &FoldFixture, desk: Uuid, binding: WorkflowBindingId) -> Uuid {
    SchedulePersistence::create(
        &f.persistence,
        f.actor(f.owner),
        f.company,
        desk,
        ScheduleWrite {
            name: "Fixture pass".into(),
            schedule_type: ScheduleType::Interval,
            interval_seconds: Some(3600),
            scheduled_at: None,
            timezone: ScheduleTimezone::utc(),
            binding_id: binding.as_uuid(),
            enabled: false,
        },
    )
    .await
    .unwrap()
    .id
}

async fn fire_schedule(f: &FoldFixture, schedule: Uuid, label: &str) -> RunId {
    let occurrence = f
        .engine
        .services()
        .fire_sandbox_schedule(
            SandboxController::Operator(f.actor(f.owner)),
            &SandboxScheduleFire {
                company: f.company,
                schedule,
                key: IdempotencyKey::parse(label).unwrap(),
            },
        )
        .await
        .unwrap();
    let run: Uuid =
        sqlx::query_scalar("SELECT run_id FROM schedule_runs WHERE company_id=$1 AND id=$2")
            .bind(f.company.as_uuid())
            .bind(occurrence)
            .fetch_one(f.pool())
            .await
            .unwrap();
    RunId::new(run)
}

async fn prepare_learning_pass(
    f: &FoldFixture,
    department: DepartmentId,
    standin: PrincipalId,
) -> (
    Uuid,
    crate::application::services::test_support::ScriptedLlm,
) {
    let analyst = AgentPersistence::create(
        &f.persistence,
        f.company.as_uuid(),
        AgentWrite {
            name: "Learning analyst".into(),
            slug: "learning-analyst".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Review the local examples".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let provider = scripted_llm(vec![]).await;
    register_scripted_agent_base_url(analyst.id, &provider.base_url);
    let scope = AgentPublicationScope {
        company: f.company,
        actor: f.actor(f.owner),
        agent: AgentId::new(analyst.id),
    };
    let preview = f.persistence.preview_agent(scope).await.unwrap();
    f.persistence
        .publish_agent(PublishAgent {
            scope,
            expected_draft_revision: preview.draft_revision,
            expected_active_revision: preview.active_revision,
            key: AgentPublicationKey::parse("sandbox-analyst").unwrap(),
        })
        .await
        .unwrap();
    let desk = f
        .create_desk(department, "Local learning pass", false)
        .await;
    sqlx::query("INSERT INTO channel_principal_grants(company_id,channel_id,principal_id,capability,provenance)
                 VALUES($1,$2,$3,'view','manager')")
        .bind(f.company.as_uuid()).bind(desk).bind(standin.as_uuid()).execute(f.pool()).await.unwrap();
    let source =
        serde_yaml::from_str(crate::application::workflow::templates::LEARNING_REVIEW_SOURCE)
            .unwrap();
    let (definition, version, binding) = f
        .publish_and_bind_seat(
            f.owner,
            department,
            desk,
            source,
            BindingRunAs::StandIn(standin),
            None,
        )
        .await;
    let schedule = local_schedule(f, desk, binding).await;
    sqlx::query(
        "UPDATE departments SET learning_pass_workflow_id=$3,learning_pass_version_id=$4,
             learning_pass_binding_id=$5,learning_pass_schedule_id=$6,learning_analyst_agent_id=$7
           WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(department.as_uuid())
    .bind(definition.as_uuid())
    .bind(version.as_uuid())
    .bind(binding.as_uuid())
    .bind(schedule)
    .bind(analyst.id)
    .execute(f.pool())
    .await
    .unwrap();
    let unscripted = fire_schedule(f, schedule, "sandbox-learning-no-model").await;
    let missing_model = reach_propose(f, unscripted).await;
    assert_eq!(f.drive_run_until(unscripted, &["failed"]).await, "failed");
    let failure: String = sqlx::query_scalar(
        "SELECT attempt.workflow_failure_code FROM task_attempts AS attempt JOIN background_tasks AS job
           ON job.id=attempt.task_id WHERE job.company_id=$1 AND job.workflow_execution_id=$2
           ORDER BY attempt.attempt_number DESC LIMIT 1",
    ).bind(f.company.as_uuid()).bind(missing_model.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(failure, "sandbox.model_not_configured");
    let unscripted_calls: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM model_usage_calls WHERE company_id=$1 AND run_id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(unscripted.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(unscripted_calls, 0);
    (schedule, provider)
}

async fn scripted_learning_pass(
    f: &FoldFixture,
    schedule: Uuid,
    label: &str,
    change: &Value,
    folds: &[Value],
) -> RunId {
    let pass = fire_schedule(f, schedule, label).await;
    let propose = reach_propose(f, pass).await;
    let proposal = json!({"choice":"propose_changes","data":{"changes":[change],"folds":folds,"handled":[],"notes":[]}});
    f.persistence
        .attach_model_script(
            SandboxController::Operator(f.actor(f.owner)),
            SandboxFixtureScope {
                company: f.company,
                run: pass,
                execution: propose,
                level: AccessLevel::L3,
            },
            json!({"turns":[{"kind":"text","text":proposal.to_string()}]}),
        )
        .await
        .unwrap();
    pass
}

async fn review_learning_proposal(
    f: &FoldFixture,
    schedule: Uuid,
    label: &str,
    change: &Value,
    folds: &[Value],
) -> (RunId, DecisionId) {
    let pass = scripted_learning_pass(f, schedule, label, change, folds).await;
    assert_eq!(f.drive_run_until(pass, &["waiting"]).await, "waiting");
    let usage: Vec<bool> = sqlx::query_scalar(
        "SELECT synthetic FROM model_usage_calls WHERE company_id=$1 AND run_id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(pass.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(usage, [true]);
    (
        pass,
        DecisionId(
            sqlx::query_scalar(
                "SELECT id FROM workflow_decisions WHERE company_id=$1 AND run_id=$2",
            )
            .bind(f.company.as_uuid())
            .bind(pass.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap(),
        ),
    )
}

async fn approve_local_learning(
    f: &FoldFixture,
    decision: DecisionId,
    reviewer: PrincipalId,
    change: &Value,
    folds: &[Value],
    command: &str,
) {
    let controller = f.actor(f.owner);
    let view = f
        .persistence
        .read_decision(f.company, controller, decision)
        .await
        .unwrap();
    let submit = || {
        f.persistence.submit_sandbox_decision(
            SandboxController::Operator(controller),
            SandboxDecision {
                company: f.company,
                decision,
                reviewer,
                key: DecisionCommandKey::parse(command).unwrap(),
                revision: view.revision,
                artifact: view.artifact_digest.clone(),
                choice: "approve".into(),
                feedback: String::new(),
                data: json!({"items":[change],"folds":folds}),
                content_level: AccessLevel::L3,
            },
        )
    };
    let accepted = submit().await.unwrap();
    assert!(accepted.successor.is_some());
    let repeated = submit().await.unwrap();
    assert_eq!(repeated.disposition, DecisionDisposition::Replayed);
    assert_eq!(accepted.successor, repeated.successor);
}

async fn reach_propose(f: &FoldFixture, pass: RunId) -> ExecutionId {
    let notices = f.decision_notices();
    let worker = WorkflowWorker {
        port: &f.persistence,
        handler: f.engine.handler(),
        notices: Some(&notices),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    for _ in 0..3 {
        let (step, execution, job): (String, Uuid, Uuid) = sqlx::query_as(
            "SELECT execution.step_id,execution.id,job.id FROM workflow_executions AS execution
               JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id
              WHERE execution.company_id=$1 AND execution.run_id=$2 AND execution.completed_at IS NULL
              ORDER BY execution.activation DESC LIMIT 1",
        ).bind(f.company.as_uuid()).bind(pass.as_uuid()).fetch_one(f.pool()).await.unwrap();
        let execution = ExecutionId::new(execution);
        if step == "propose" {
            return execution;
        }
        worker
            .process(
                PollCandidate {
                    work: PollWork::Job,
                    scope: ActivationRequest {
                        company: f.company,
                        run: pass,
                        execution,
                        job: WorkflowJobId(job),
                    },
                },
                &CancellationToken::new(),
            )
            .await
            .unwrap();
    }
    panic!("the real gather and branch steps should schedule a model execution")
}

async fn grant_pass_desk_view(
    f: &FoldFixture,
    department: DepartmentId,
    reader: Uuid,
    decision: DecisionId,
) {
    assert!(matches!(
        f.persistence
            .read_decision(f.company, f.actor(reader), decision)
            .await,
        Err(AppError::NotFound(_))
    ));
    let desk = f.pass_desk(department).await;
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(reader)
        .execute(&mut *tx)
        .await
        .unwrap();
    let grant = sqlx::query(
        "INSERT INTO channel_principal_grants (company_id,channel_id,principal_id,capability,provenance)
         SELECT company_id,$2,id,'view','manager' FROM principals
         WHERE company_id=$1 AND user_id=$3 AND kind='person'",
    )
    .bind(f.company.as_uuid())
    .bind(desk)
    .bind(reader)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(grant.rows_affected(), 1);
    tx.commit().await.unwrap();
}

async fn assert_learning_review(
    f: &FoldFixture,
    second: Uuid,
    standins: [PrincipalId; 2],
    run: RunId,
    signal: Uuid,
    decision: DecisionId,
) {
    let readers: Vec<(Uuid,bool)> = sqlx::query_as(
        "SELECT principal_id,sandbox_standin FROM workflow_decision_reviewers WHERE company_id=$1 AND decision_id=$2 ORDER BY principal_id",
    ).bind(f.company.as_uuid()).bind(decision.0).fetch_all(f.pool()).await.unwrap();
    let mut expected = standins.map(|seat| (seat.as_uuid(), true));
    expected.sort_unstable();
    assert_eq!(readers, expected);
    let events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM notification_events WHERE company_id=$1")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(events, 0);
    for reader in [f.owner, second] {
        let view = f
            .persistence
            .read_decision(f.company, f.actor(reader), decision)
            .await
            .unwrap();
        assert_eq!(view.proposal["items"][0]["sources"], json!([signal]));
        let review = f
            .engine
            .services()
            .learning_review(f.company, f.actor(reader), decision)
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(review.items[0].sources.as_slice(), [LearningReviewSource::Linked { href, .. }]
            if href.contains(&run.as_uuid().to_string()))
        );
    }
}
