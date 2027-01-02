//! The installer preserves an earlier live workflow-tool pin after its source name advances.
use super::*;
use crate::{
    adapters::persistence::{
        department::tests::blueprint_carried::indented,
        test_support::{insert_root_member, own_database},
    },
    application::{
        agent::{
            AgentAuthoringReads, AgentDraftPersistence, AgentParameterDigest, AgentPublicationKey,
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
const REVIEW_NAME: &str = "setup.review-parameters";
const CALLER: &str = "setup-tool-caller";
const OTHER: &str = "setup-tool-other";

struct PinnedSource {
    current: WorkflowToolRegistration,
    active: VersionId,
    policy_epoch: u64,
    reviewer: crate::entities::transport::PrincipalId,
}

fn tool_source(workflow: WorkflowId, marker: &str) -> String {
    json!({
        "format_version":1,"workflow_id":workflow.as_uuid(),"input_schema":{"type":"object"},"resources":[],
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
    verify_empty_workflow_tools(source, parent).await;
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
    let review = Box::pin(register_parameter_review(source, principal, &root, &seat)).await;
    let mut review_assignment =
        assignment(review.name, review.workflow, review.version, review.params);
    review_assignment.alias = AgentToolAlias::parse("run_review").unwrap();
    let after_publish = p.authoring_state(scope).await.unwrap();
    p.save_company_agent(SaveCompanyAgent {
        scope,
        expected_revision: after_publish.agent.draft_revision,
        write: agent_write(CALLER, "Workflow caller"),
        tools: Some(vec![
            assignment(
                current.name.clone(),
                current.workflow,
                current.version,
                current.params.clone(),
            ),
            review_assignment,
        ]),
    })
    .await
    .unwrap();
    let still_active = p.active_agent_revision(scope).await.unwrap().unwrap();
    assert_eq!(still_active.id, published.id);

    PinnedSource {
        current,
        active,
        policy_epoch,
        reviewer: principal,
    }
}

async fn register_parameter_review(
    source: &Source,
    reviewer: crate::entities::transport::PrincipalId,
    root: &str,
    seat: &str,
) -> WorkflowToolRegistration {
    let p = &source.service.blueprint.persistence;
    let engine = WorkflowEngine::for_tests(p.clone());
    let definitions = engine.services().definitions(vec![], vec![]);
    let workflow = WorkflowId::new(Uuid::new_v4());
    let target = DefinitionTarget {
        company: source.company,
        actor: source.actor,
        workflow,
    };
    let mut definition: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("decision.human")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["workflow_id"] = json!(workflow);
    definition["parameter_schema"] = json!({
        "type":"object", "properties":{"reviewers":true, "literal":{"type":"string"}},
        "required":["reviewers","literal"], "additionalProperties":false
    });
    definition["steps"]["start"]["with"]["reviewers"] = json!({"ref":"/params/reviewers"});
    let mut next = definition["steps"]["start"].clone();
    next["routes"]["choices"]["continue"] = json!("$end");
    next["with"]["reviewers"] = json!({"literal":[{"kind":"principal","id":reviewer.as_uuid()}]});
    definition["steps"]["start"]["routes"]["choices"]["continue"] = json!("next_review");
    definition["steps"]["next_review"] = next;
    definitions
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Typed reviewer parameters".into(),
                description: String::new(),
                source: definition.to_string(),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(1).unwrap(),
            version,
            key: IdempotencyKey::parse("setup-review-params-source").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    let registered = p
        .register_workflow_tool(
            source.company,
            source.actor,
            WorkflowToolWrite {
                name: TypeName::parse(REVIEW_NAME).unwrap(),
                workflow,
                version,
                params: json!({"reviewers":[{"kind":"principal","id":reviewer.as_uuid()}],
                           "literal":reviewer.as_uuid()}),
                expected: None,
            },
        )
        .await
        .unwrap();
    let params = registered.params.to_string();
    let yaml = format!(
        "format_version: 1\nunit:\n  slug: {root}\n  desks:\n    - slug: setup-typed-review\n      name: Typed review probe\n      access: public\n      bindings:\n        - procedure: {{id: {workflow}, parameters: {params}}}\n          run_as: {seat}\n"
    );
    reference_cost::apply_document(source, source.root, &yaml, "typed-review-binding-source").await;
    registered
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
    assert!(matches!(
        p.revoke_workflow_tool(
            clone.company,
            source.actor,
            clone_registration.name.clone(),
            clone_registration.revision,
        )
        .await,
        Err(AppError::CloneOnlySetup)
    ));
    let changed = sqlx::query(
        "UPDATE workflow_tool_registrations SET params=$3,revision=revision+1 WHERE company_id=$1 AND name=$2",
    ).bind(clone.company.as_uuid()).bind(clone_registration.name.as_str())
        .bind(json!({"variant":"other"})).execute(pool).await.unwrap_err();
    assert_workflow_write_refusal(changed);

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
    verify_attested_workflow_tools(&source, clone.company).await;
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
    for target in [clone.company, attempt.company] {
        let (local, params): (Uuid, Value) = sqlx::query_as(
            "SELECT seat.principal_id,registration.params
               FROM sandbox_standins AS seat
               JOIN workflow_tool_registrations AS registration ON registration.company_id=seat.company_id
              WHERE seat.company_id=$1 AND seat.source_principal_id=$2 AND registration.name=$3",
        ).bind(target.as_uuid()).bind(original.reviewer.as_uuid()).bind(REVIEW_NAME)
            .fetch_one(pool).await.unwrap();
        assert_ne!(local, original.reviewer.as_uuid());
        assert_eq!(params["reviewers"][0]["id"], json!(local));
        assert_eq!(params["literal"], json!(original.reviewer.as_uuid()));
        let (body, configured): (String, Value) = sqlx::query_as(
            "SELECT version.source,config.params FROM addresses AS desk
             JOIN workflow_bindings AS binding ON (binding.company_id,binding.channel_id)=(desk.company_id,desk.channel_id)
             JOIN workflow_binding_revisions AS config ON (config.company_id,config.binding_id,config.revision)=
                 (binding.company_id,binding.id,binding.configuration_revision)
             JOIN workflow_versions AS version ON (version.company_id,version.id)=(config.company_id,config.version_id)
             WHERE desk.company_id=$1 AND desk.slug='setup-typed-review'",
        ).bind(target.as_uuid()).fetch_one(pool).await.unwrap();
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            body["steps"]["next_review"]["with"]["reviewers"]["literal"][0]["id"],
            json!(local)
        );
        assert_eq!(configured, params);
    }
    assert_ne!(local_epoch, original.policy_epoch as i64);
    assert!(local_epoch > 0);
    run_child(p, company, eval, version).await;
}

async fn verify_empty_workflow_tools(source: &Source, parent: Uuid) {
    use crate::application::use_cases::company::CompanyPersistence;
    let p = &source.service.blueprint.persistence;
    let clone = source
        .service
        .clone_setup(source.command("empty-installed-workflow-tools"))
        .await
        .unwrap();
    let (workflow, version): (Uuid, Uuid) = sqlx::query_as(
        "SELECT version.workflow_id,version.id FROM workflow_versions AS version
         JOIN sandbox_setup_workflows AS mapping ON (mapping.company_id,mapping.workflow_id)=(version.company_id,version.workflow_id)
         WHERE version.company_id=$1 AND mapping.logical_workflow_id=$2",
    )
    .bind(clone.company.as_uuid())
    .bind(parent)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let name = TypeName::parse("setup.empty").unwrap();
    let install = WorkflowToolWrite {
        name: name.clone(),
        workflow: WorkflowId::new(workflow),
        version: VersionId::new(version),
        params: json!({}),
        expected: None,
    };
    assert!(matches!(
        p.register_workflow_tool(clone.company, source.actor, install)
            .await,
        Err(AppError::CloneOnlySetup)
    ));
    let raw = sqlx::query(
        "INSERT INTO workflow_tool_registrations(company_id,name,workflow_id,version_id,params)
         VALUES($1,$2,$3,$4,'{}')",
    )
    .bind(clone.company.as_uuid())
    .bind(name.as_str())
    .bind(workflow)
    .bind(version)
    .execute(p.pool())
    .await
    .unwrap_err();
    assert_workflow_write_refusal(raw);
    assert!(
        p.workflow_tools(clone.company, source.actor)
            .await
            .unwrap()
            .is_empty()
    );
    CompanyPersistence::delete(p, clone.company.as_uuid())
        .await
        .unwrap();
}

fn assert_workflow_write_refusal(error: sqlx::Error) {
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("sandbox_clone_only_setup"),
    );
}

async fn verify_attested_workflow_tools(source: &Source, company: CompanyId) {
    use crate::application::agent::AgentGrantIdentity;

    let p = &source.service.blueprint.persistence;
    let caller = agent_scope(p, company, source.actor, CALLER).await;
    let before = p.authoring_state(caller).await.unwrap();
    let active = p.active_agent_revision(caller).await.unwrap().unwrap();
    let binding = active.definition.tools[0].binding.id;
    assert!(matches!(
        p.revoke_agent_grant(caller, AgentGrantIdentity::Binding(binding))
            .await,
        Err(AppError::CloneOnlySetup)
    ));
    assert!(matches!(
        p.deactivate_agent(caller, Some(active.id)).await,
        Err(AppError::CloneOnlySetup)
    ));
    let extra = sqlx::query(
        "INSERT INTO agent_capability_bindings(id,company_id,agent_id,alias,kind,workflow_registration,workflow_id,version_id,params)
         SELECT $4,company_id,agent_id,'setup.other_aligned',kind,workflow_registration,workflow_id,version_id,params
           FROM agent_capability_bindings WHERE company_id=$1 AND agent_id=$2 AND id=$3",
    ).bind(company.as_uuid()).bind(caller.agent.as_uuid()).bind(binding.as_uuid())
        .bind(Uuid::new_v4()).execute(p.pool()).await.unwrap_err();
    assert_workflow_write_refusal(extra);

    let mut draft = p.pool().begin().await.unwrap();
    sqlx::query("DELETE FROM agent_draft_bindings WHERE company_id=$1 AND agent_id=$2")
        .bind(company.as_uuid())
        .bind(caller.agent.as_uuid())
        .execute(&mut *draft)
        .await
        .unwrap();
    assert_workflow_write_refusal(draft.commit().await.unwrap_err());

    let mut activation = p.pool().begin().await.unwrap();
    sqlx::query("DELETE FROM agent_active_revisions WHERE company_id=$1 AND agent_id=$2")
        .bind(company.as_uuid())
        .bind(caller.agent.as_uuid())
        .execute(&mut *activation)
        .await
        .unwrap();
    assert_workflow_write_refusal(activation.commit().await.unwrap_err());

    let mut write = agent_write(CALLER, "Workflow caller");
    write.system_prompt = Some("An ordinary editable prompt.".into());
    let saved = p
        .save_company_agent(SaveCompanyAgent {
            scope: caller,
            expected_revision: before.agent.draft_revision,
            write,
            tools: None,
        })
        .await
        .unwrap();
    assert_ne!(saved.draft_revision, before.agent.draft_revision);
    assert!(matches!(
        p.publish_agent(PublishAgent {
            scope: caller,
            expected_draft_revision: saved.draft_revision,
            expected_active_revision: Some(active.id),
            key: AgentPublicationKey::parse("sandbox-denied-changing-historical-pin").unwrap(),
        })
        .await,
        Err(AppError::CloneOnlySetup)
    ));
    let after = p.authoring_state(caller).await.unwrap();
    assert_eq!(after.active.unwrap().id, active.id);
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

#[test]
fn sandbox_clone_procedures_rebases_only_typed_reviewer_scalar_bytes() {
    use crate::application::workflow::registry::example;
    use crate::{
        adapters::workflow_source::WorkflowSourceDecoder,
        application::workflow::compiler::rebase_setup_reviewers,
    };
    use serde_json::{Value, json};

    let original = uuid::Uuid::from_u128(6);
    let local = uuid::Uuid::from_u128(17);
    let mut definition: Value =
        serde_json::from_str(&example("decision.human").unwrap().source).unwrap();
    definition["steps"]["start"]["with"]["proposal"]["literal"]["summary"] = json!(original);
    let source = serde_json::to_string_pretty(&definition).unwrap();
    definition["steps"]["start"]["with"]["reviewers"]["literal"][0]["id"] = json!(local);
    let mapped = rebase_setup_reviewers(&WorkflowSourceDecoder, &source, |id| {
        (id == original).then_some(local)
    })
    .unwrap();
    assert_eq!(mapped, serde_json::to_string_pretty(&definition).unwrap());
    assert_eq!(
        rebase_setup_reviewers(&WorkflowSourceDecoder, &mapped, |id| (id == local)
            .then_some(original))
        .unwrap(),
        source
    );
    let missing = rebase_setup_reviewers(&WorkflowSourceDecoder, &source, |_| None).unwrap_err();
    assert_eq!(missing.code, "setup.reviewer");
}

#[test]
fn sandbox_clone_procedures_rebases_whole_approval_params_and_typed_fallbacks() {
    use crate::{
        adapters::workflow_source::{WorkflowSourceDecoder, decode},
        application::workflow::{
            compiler::{rebase_setup_reviewers, setup_reviewer_parameter_paths},
            registry::{compile, example},
        },
    };

    let original = Uuid::from_u128(6);
    let local = Uuid::from_u128(17);
    let reviewer = json!({"kind":"principal","id":original});
    let approval = json!({"reviewers":[reviewer.clone()],"deadline":"2099-01-01T00:00:00Z"});
    let example = example("http.request").unwrap();
    let mut definition: Value = serde_json::from_str(&example.source).unwrap();
    definition["parameter_schema"] = json!({"type":"object"});
    // The full fallback is statically authored. The same source UUID also appears in the
    // ordinary request input, which the installer must not reinterpret as a reviewer.
    definition["steps"]["start"]["with"]["approval"] =
        json!({"default":{"ref":"/params","value":{"literal":approval.clone()}}});
    definition["steps"]["start"]["with"]["body"] = json!({"literal":original});
    let source = serde_json::to_string_pretty(&definition).unwrap();
    let compiled = compile(
        decode(&source).unwrap(),
        VersionId::new(Uuid::nil()),
        &example.facts,
        &example.dependencies,
    )
    .unwrap();
    let mut paths = setup_reviewer_parameter_paths(compiled.graph().definition());
    assert_eq!(
        paths,
        std::collections::BTreeSet::from(["/reviewers".to_owned()])
    );
    paths.insert("/reviewers/0/id".to_owned());
    let mut params = approval;
    params["literal"] = json!(original);
    super::super::responders::map_reviewers(&mut params, &paths, |id| {
        assert_eq!(id, original);
        Ok(local)
    })
    .unwrap();
    assert_eq!(params["reviewers"][0]["id"], json!(local));
    assert_eq!(params["literal"], json!(original));

    let replaced = rebase_setup_reviewers(&WorkflowSourceDecoder, &source, |id| {
        (id == original).then_some(local)
    })
    .unwrap();
    definition["steps"]["start"]["with"]["approval"]["default"]["value"]["literal"]["reviewers"]
        [0]["id"] = json!(local);
    assert_eq!(replaced, serde_json::to_string_pretty(&definition).unwrap());
}

#[tokio::test]
async fn sandbox_instantiate_agent_cohort_keeps_distinct_operations() {
    let Some(database) = crate::adapters::persistence::test_support::own_database().await else {
        return;
    };
    let pool = &database.pool;
    // Observe the sealed setup agent writes in a dedicated fixture outside the cost measurements.
    sqlx::raw_sql(
        "CREATE TABLE setup_agent_operations_test (company_id uuid, agent_id uuid, operation_id uuid NOT NULL);
         CREATE FUNCTION observe_setup_agent_operation_test() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             IF EXISTS(SELECT 1 FROM sandbox_companies WHERE company_id=NEW.company_id AND status='creating') THEN
                 INSERT INTO setup_agent_operations_test VALUES
                     (NEW.company_id, NEW.id, nullif(current_setting('openbot.administration_operation', true), '')::uuid);
             END IF;
             RETURN NEW;
         END $$;
         CREATE TRIGGER observe_setup_agent_operation_test AFTER INSERT ON agents
             FOR EACH ROW EXECUTE FUNCTION observe_setup_agent_operation_test();",
    )
    .execute(pool)
    .await
    .unwrap();
    let source = Source::create(pool).await;
    Box::pin(source_setup(pool, &source)).await;
    let root: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    const INDEPENDENT: [&str; 2] = ["setup-cohort-a", "setup-cohort-b"];
    let yaml = format!(
        "format_version: 1\nunit:\n  slug: {root}\n  agents:\n    - {{slug: {}, name: First independent agent, model: {{provider: {SCRIPTED_PROVIDER}, model: {SCRIPTED_MODEL}}}}}\n    - {{slug: {}, name: Second independent agent, model: {{provider: {SCRIPTED_PROVIDER}, model: {SCRIPTED_MODEL}}}}}\n",
        INDEPENDENT[0], INDEPENDENT[1]
    );
    reference_cost::apply_document(&source, source.root, &yaml, "agent-cohort-source").await;
    let sandbox = source
        .service
        .clone_setup(source.command("agent-cohort-clone"))
        .await
        .unwrap()
        .company;
    let digest = source
        .service
        .freeze(FreezeSandboxSetup {
            source: source.company,
            sandbox,
            actor: source.actor,
        })
        .await
        .unwrap();
    let mut read = pool.begin().await.unwrap();
    let capture = super::super::read_snapshot(&mut read, source.company, &digest, AccessLevel::MAX)
        .await
        .unwrap();
    read.rollback().await.unwrap();
    use super::super::workflow_graph::Vertex;
    let order = capture
        .document
        .workflow_graph
        .order(&capture.document.agents)
        .unwrap();
    assert!(order.windows(2).any(
        |step| matches!(step, [Vertex::ActiveAgent(first), Vertex::ActiveAgent(second)]
        if [first.as_str(), second.as_str()] == INDEPENDENT)
    ));
    assert!(
        order
            .iter()
            .any(|vertex| matches!(vertex, Vertex::Workflow(_)))
    );
    let attempt = source
        .service
        .instantiate(super::simple_attempt(&source, &digest, Uuid::new_v4()))
        .await
        .unwrap();
    let operations: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),count(DISTINCT observed.agent_id),count(DISTINCT observed.operation_id)
           FROM setup_agent_operations_test AS observed
           JOIN agent_active_revisions AS active ON (active.company_id,active.agent_id)=(observed.company_id,observed.agent_id)
          WHERE observed.company_id=$1",
    )
    .bind(attempt.company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        operations,
        (4, 4, 4),
        "each installed agent keeps its own administration operation"
    );
}
