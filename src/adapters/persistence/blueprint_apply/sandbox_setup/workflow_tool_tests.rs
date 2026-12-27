//! The installer preserves an earlier live workflow-tool pin after its source name advances.
use super::*;
use crate::{
    adapters::persistence::{
        department::tests::blueprint_carried::indented,
        test_support::{insert_root_member, own_database},
    },
    application::{
        agent::{
            AgentDraftPersistence, AgentParameterDigest, AgentPublicationKey,
            AgentPublicationScope, AgentPublications, AgentToolAssignment, AgentToolChoice,
            PublishAgent, SaveCompanyAgent,
        },
        services::test_support::{SCRIPTED_MODEL, SCRIPTED_PROVIDER},
        workflow::{
            lifecycle::{DefinitionTarget, DraftContent, PublishDraft, SaveDraft},
            sandbox_control::{
                EvalAttemptControl, SandboxController, SandboxFixtureScope, SandboxFixtureStore,
                SandboxScheduleFire,
            },
            tools::{WorkflowToolRegistration, WorkflowToolWrite, WorkflowTools},
        },
    },
    domain::workflow::{DraftRevision, ExecutionId, RunId, TypeName, VersionId, WorkflowId},
    entities::{
        agent_capability::{AgentId, AgentToolAlias},
        company_member::CompanyAccessRole,
    },
    infra::workflow::WorkflowEngine,
    use_cases::agent::AgentWrite,
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const CHILD_NAME: &str = "setup.historical";
const CALLER: &str = "setup-tool-caller";
const OTHER: &str = "setup-tool-other";

struct PinnedSource {
    current: WorkflowToolRegistration,
    active: VersionId,
    policy_epoch: u64,
}

fn tool_source(workflow: WorkflowId, marker: &str) -> String {
    json!({
        "format_version":1,"workflow_id":workflow.as_uuid(),"input_schema":{"type":"object"},
        "parameter_schema":{"type":"object","properties":{"variant":{"type":"string"}},"required":["variant"]},
        "output_schema":{"type":"object"},"entry":"start","steps":{"start":{"type":"data.map","with":{
            "value":{"literal":{"marker":marker}},"output_schema":{"literal":{"type":"object"}}
        },"routes":{"success":"$end"}}},"limits":{"max_steps":10,"max_context_bytes":65536}
    }).to_string()
}

async fn source_setup(pool: &PgPool, source: &Source) -> PinnedSource {
    let p = &source.service.blueprint.persistence;
    let engine = WorkflowEngine::for_tests(p.clone());
    let definitions = engine.services().definitions(vec![], vec![]);
    let root: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    let user = Uuid::new_v4();
    let username = format!("workflow-tool-seat-{}", user.simple());
    sqlx::query("INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())")
        .bind(user)
        .bind(&username)
        .bind(format!("{username}@example.test"))
        .execute(pool)
        .await
        .unwrap();
    let principal = insert_root_member(
        pool,
        source.company,
        user,
        CompanyAccessRole::Admin,
        AccessLevel::MAX,
    )
    .await;
    let seat: String = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
    )
    .bind(source.company.as_uuid())
    .bind(principal.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit)
        VALUES($1,$2,$3,'workflow-tool-source-fixture',ARRAY[$4],true)")
        .bind(source.company.as_uuid()).bind(source.root.as_uuid()).bind(SCRIPTED_PROVIDER).bind(SCRIPTED_MODEL)
        .execute(pool).await.unwrap();
    let parent = Uuid::new_v4();
    let mut definition: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("agent.run")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["workflow_id"] = json!(parent);
    definition["steps"]["start"]["with"]["agent"] = json!({"literal":CALLER});
    let body = indented(&definition.to_string(), 8);
    let yaml = format!(
        "format_version: 1\nunit:\n  slug: {root}\n  agents:\n    - slug: {CALLER}\n      name: Workflow caller\n      model: {{provider: {SCRIPTED_PROVIDER}, model: {SCRIPTED_MODEL}}}\n    - slug: {OTHER}\n      name: Unrelated agent\n      model: {{provider: {SCRIPTED_PROVIDER}, model: {SCRIPTED_MODEL}}}\n  procedures:\n    - id: {parent}\n      title: Parent tool caller\n      source: |\n{body}  desks:\n    - slug: setup-workflow-calls\n      name: Local workflow calls\n      access: public\n      bindings:\n        - procedure: {{id: {parent}}}\n          run_as: {seat}\n          schedules: [{{name: workflow-tool-start, every: 3600, timezone: UTC}}]\n"
    );
    reference_cost::apply_document(source, source.root, &yaml, "workflow-tool-source").await;
    let workflow = WorkflowId::new(Uuid::new_v4());
    let target = DefinitionTarget {
        company: source.company,
        actor: source.actor,
        workflow,
    };
    let content = |marker| DraftContent {
        title: "Selected child".into(),
        description: String::new(),
        source: tool_source(workflow, marker),
    };
    definitions
        .save(SaveDraft {
            target,
            expected: None,
            content: content("historical"),
        })
        .await
        .unwrap();
    let active = VersionId::new(Uuid::new_v4());
    definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(1).unwrap(),
            version: active,
            key: IdempotencyKey::parse("workflow-tool-source-v1").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    let name = TypeName::parse(CHILD_NAME).unwrap();
    let mut expected = None;
    for variant in ["a", "b", "c"] {
        let registered = p
            .register_workflow_tool(
                source.company,
                source.actor,
                WorkflowToolWrite {
                    name: name.clone(),
                    workflow,
                    version: active,
                    params: json!({"variant":variant}),
                    expected,
                },
            )
            .await
            .unwrap();
        expected = Some(registered.revision);
    }
    let scope = agent_scope(p, source.company, source.actor, CALLER).await;
    let draft = p.preview_agent(scope).await.unwrap();
    let saved = p
        .save_company_agent(SaveCompanyAgent {
            scope,
            expected_revision: draft.draft_revision,
            write: agent_write(CALLER, "Workflow caller"),
            tools: Some(vec![assignment(
                name.clone(),
                workflow,
                active,
                json!({"variant":"c"}),
            )]),
        })
        .await
        .unwrap();
    let published = p
        .publish_agent(PublishAgent {
            scope,
            expected_draft_revision: saved.draft_revision,
            expected_active_revision: draft.active_revision,
            key: AgentPublicationKey::parse("workflow-tool-old-active").unwrap(),
        })
        .await
        .unwrap();
    let policy_epoch = published.definition.tools[0].policy.policy_revision;
    assert_eq!(policy_epoch, 3);
    definitions
        .save(SaveDraft {
            target,
            expected: Some(DraftRevision::new(1).unwrap()),
            content: content("current"),
        })
        .await
        .unwrap();
    let next = VersionId::new(Uuid::new_v4());
    definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(2).unwrap(),
            version: next,
            key: IdempotencyKey::parse("workflow-tool-source-v2").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    let current = p
        .register_workflow_tool(
            source.company,
            source.actor,
            WorkflowToolWrite {
                name,
                workflow,
                version: next,
                params: json!({"variant":"new"}),
                expected,
            },
        )
        .await
        .unwrap();
    assert_eq!(current.revision, 4);
    PinnedSource {
        current,
        active,
        policy_epoch,
    }
}

async fn agent_scope(
    p: &PostgresPersistence,
    company: CompanyId,
    actor: WorkflowActor,
    slug: &str,
) -> AgentPublicationScope {
    let id: Uuid = sqlx::query_scalar("SELECT id FROM agents WHERE company_id=$1 AND slug=$2")
        .bind(company.as_uuid())
        .bind(slug)
        .fetch_one(p.pool())
        .await
        .unwrap();
    AgentPublicationScope {
        company,
        actor,
        agent: AgentId::new(id),
    }
}

fn agent_write(slug: &str, name: &str) -> AgentWrite {
    AgentWrite {
        slug: slug.into(),
        name: name.into(),
        provider: Some(SCRIPTED_PROVIDER.into()),
        model: Some(SCRIPTED_MODEL.into()),
        ..AgentWrite::default()
    }
}

fn assignment(
    name: TypeName,
    workflow: WorkflowId,
    version: VersionId,
    params: Value,
) -> AgentToolAssignment {
    AgentToolAssignment {
        binding: None,
        alias: AgentToolAlias::parse("run_child").unwrap(),
        choice: AgentToolChoice::Workflow {
            registration: name,
            workflow,
            version,
            params_digest: AgentParameterDigest::of(&params).unwrap(),
        },
    }
}

#[tokio::test]
async fn sandbox_clone_procedures_preserves_workflow_tool_history_and_protects_the_collection() {
    Box::pin(verify_history_and_readonly()).await;
}

async fn verify_history_and_readonly() {
    let Some(database) = own_database().await else {
        return;
    };
    let pool = &database.pool;
    let source = Source::create(pool).await;
    let original = Box::pin(source_setup(pool, &source)).await;
    let clone = source
        .service
        .clone_setup(source.command("workflow-tool-history"))
        .await
        .unwrap();
    let p = &source.service.blueprint.persistence;
    let clone_registration = p
        .workflow_tools(clone.company, source.actor)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.name == original.current.name)
        .unwrap();
    assert_eq!(clone_registration.params, original.current.params);
    let extra = WorkflowToolWrite {
        name: TypeName::parse("setup.additional").unwrap(),
        workflow: clone_registration.workflow,
        version: clone_registration.version,
        params: clone_registration.params.clone(),
        expected: None,
    };
    assert!(matches!(
        p.register_workflow_tool(clone.company, source.actor, extra.clone())
            .await,
        Err(AppError::CloneOnlySetup)
    ));
    let raw=sqlx::query("INSERT INTO workflow_tool_registrations(company_id,name,workflow_id,version_id,params) VALUES($1,$2,$3,$4,$5)")
        .bind(clone.company.as_uuid()).bind(extra.name.as_str()).bind(extra.workflow.as_uuid())
        .bind(extra.version.as_uuid()).bind(extra.params).execute(pool).await.unwrap_err();
    assert_eq!(
        raw.as_database_error().and_then(|error| error.constraint()),
        Some("sandbox_clone_only_setup")
    );
    let unrelated = agent_scope(p, clone.company, source.actor, OTHER).await;
    let before = p.preview_agent(unrelated).await.unwrap();
    assert!(matches!(
        p.save_company_agent(SaveCompanyAgent {
            scope: unrelated,
            expected_revision: before.draft_revision,
            write: agent_write(OTHER, "Changed draft"),
            tools: Some(vec![assignment(
                clone_registration.name.clone(),
                clone_registration.workflow,
                clone_registration.version,
                clone_registration.params.clone()
            )]),
        })
        .await,
        Err(AppError::CloneOnlySetup)
    ));
    let after = p.preview_agent(unrelated).await.unwrap();
    assert_eq!(before.draft_revision, after.draft_revision);
    assert_eq!(before.active_revision, after.active_revision);
    assert!(after.definition.tools.is_empty());
    let digest = source
        .service
        .freeze(FreezeSandboxSetup {
            source: source.company,
            sandbox: clone.company,
            actor: source.actor,
        })
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: eval,
            snapshot_digest: digest.clone(),
            label: "Historical workflow tool".into(),
            ttl: chrono::Duration::minutes(10),
        })
        .await
        .unwrap();
    let issuer = EvalAttemptControl::for_fixture(attempt.company, eval);
    assert_eq!(
        super::captured_attempt_digest(&source, attempt.company, &issuer)
            .await
            .unwrap(),
        digest
    );
    let company = attempt.company;
    let (version,local_epoch,logical_version):(Uuid,i64,Uuid)=sqlx::query_as(
        "SELECT binding.version_id,(tool->'policy'->>'policy_revision')::bigint,mapping.logical_version_id
         FROM agent_active_revisions AS active JOIN agent_revisions AS revision ON (revision.company_id,revision.id)=(active.company_id,active.revision_id)
         JOIN agent_revision_bindings AS member ON (member.company_id,member.revision_id)=(active.company_id,active.revision_id)
         JOIN agent_capability_bindings AS binding ON (binding.company_id,binding.id)=(member.company_id,member.binding_id)
         JOIN sandbox_setup_workflow_versions AS mapping ON (mapping.company_id,mapping.version_id)=(binding.company_id,binding.version_id),
         LATERAL jsonb_array_elements(revision.content::jsonb->'tools') AS tool
         WHERE active.company_id=$1 AND binding.workflow_registration=$2 AND tool->'binding'->>'id'=binding.id::text",
    ).bind(company.as_uuid()).bind(CHILD_NAME).fetch_one(pool).await.unwrap();
    assert_eq!(logical_version, original.active.as_uuid());
    assert_ne!(version, logical_version);
    assert_ne!(local_epoch, original.policy_epoch as i64);
    assert!(local_epoch > 0);
    run_child(p, company, eval, version).await;
}

async fn run_child(p: &PostgresPersistence, company: CompanyId, eval: Uuid, version: Uuid) {
    let engine = WorkflowEngine::for_tests(p.clone());
    let issuer = EvalAttemptControl::for_fixture(company, eval);
    let schedule: Uuid = sqlx::query_scalar(
        "SELECT id FROM channel_schedules WHERE company_id=$1 AND name='workflow-tool-start'",
    )
    .bind(company.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let occurrence = engine
        .services()
        .fire_sandbox_schedule(
            SandboxController::Attempt(&issuer),
            &SandboxScheduleFire {
                company,
                schedule,
                key: IdempotencyKey::parse("run-pinned-workflow-tool").unwrap(),
            },
        )
        .await
        .unwrap();
    let (run,execution):(Uuid,Uuid)=sqlx::query_as("SELECT occurrence.run_id,execution.id FROM schedule_runs AS occurrence
        JOIN workflow_executions AS execution ON (execution.company_id,execution.run_id)=(occurrence.company_id,occurrence.run_id)
        WHERE occurrence.company_id=$1 AND occurrence.id=$2")
        .bind(company.as_uuid()).bind(occurrence).fetch_one(p.pool()).await.unwrap();
    p.attach_model_script(
        SandboxController::Attempt(&issuer),
        SandboxFixtureScope {
            company,
            run: RunId::new(run),
            execution: ExecutionId::new(execution),
            level: AccessLevel::PUBLIC,
        },
        json!({"turns":[
            {"kind":"tool_calls","calls":[{"tool":"run_child","arguments":{}}]},
            {"kind":"text","text":"\"Historical child completed\""},
        ]}),
    )
    .await
    .unwrap();
    let stop = CancellationToken::new();
    let workers = engine.spawn(&stop);
    let result = tokio::time::timeout(std::time::Duration::from_secs(12), async {
        loop {
            let state: String =
                sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
                    .bind(company.as_uuid())
                    .bind(run)
                    .fetch_one(p.pool())
                    .await
                    .unwrap();
            if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                break state;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    stop.cancel();
    for (_, worker) in workers {
        worker.await.unwrap();
    }
    assert_eq!(result.unwrap(), "succeeded");
    let child: (Uuid, String) = sqlx::query_as(
        "SELECT version_id,state FROM workflow_runs WHERE company_id=$1 AND parent_run_id=$2",
    )
    .bind(company.as_uuid())
    .bind(run)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(child, (version, "succeeded".into()));
}
