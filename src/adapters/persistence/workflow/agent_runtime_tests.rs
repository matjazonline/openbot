//! Native `agent.run` end to end: real Rig protocol against a scripted provider, saved
//! tool calls through ActionService, checkpoint replay and current revocation.
use super::*;
use crate::adapters::{
    harness::rig::{WorkflowAgentRuntime, providers::ProviderRegistry},
    mcp::{HttpMcpClient, policy::EndpointPolicy},
    persistence::workflow::{
        agent_publication::AgentPublicationDirectory,
        tests::approval_test_support::{composer, notices},
    },
    workflow_agent::AgentActionTools,
    workflow_mcp::McpRuntime,
    workflow_message::MessageRuntime,
};
use crate::application::{
    use_cases::{
        agent::{AgentPersistence, AgentWrite},
        company::{CompanyModelConnectionWrite, CompanyPersistence},
    },
    workflow::{
        lifecycle::PublicationDependencies, publication::AgentReference,
        templates::CompanyWorkflowDraft, worker::WorkflowHandler,
    },
};
use crate::services::test_support::{
    LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, register_scripted_agent_base_url, scripted_llm,
};

const HTTP_OK: &str = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"ok\":true}";
#[path = "vault_gmail_journey.rs"]
mod vault_gmail;

/// A caller-supplied (forged) agent snapshot: the SQL owner must refuse it at publish.
struct ForgedAgents {
    http: http::HttpPublicationDirectory,
    agent: AgentReference,
}
#[async_trait]
impl PublicationDirectory for ForgedAgents {
    async fn capture(
        &self,
        actor: WorkflowActor,
        draft: &CompanyWorkflowDraft,
    ) -> AppResult<PublicationDependencies> {
        let mut captured = self.http.capture(actor, draft).await?;
        captured.snapshots.agents.push(self.agent.clone());
        Ok(captured)
    }
}

struct AgentSetup {
    fixture: Fixture,
    connection: HttpConnection,
    agent: Uuid,
    claim: ClaimedWorkflow,
    /// A configured memory composition for `agent_runtime` (phase 05); none by default.
    recall: Option<Arc<crate::application::workflow::memory_recall::MemoryRecall>>,
    /// The member person the step names as its reviewer, as (account, principal), when the
    /// setup asked for one.
    member: Option<(Uuid, Uuid)>,
}

/// What the run is associated with: the company (no unit of its own), or the agent's own
/// principal, whose placement gives the run its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunAssociation {
    Company,
    Agent,
    /// The agent placed in a new child unit of the root with this slug, the run's own unit.
    AgentIn(&'static str),
}

/// Who reviews the step's protected calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Approval {
    None,
    Owner,
    /// A verified member person with no admin role, created for the setup.
    Member,
}

fn http_directory(
    p: &PostgresPersistence,
    connection: &HttpConnection,
) -> http::HttpPublicationDirectory {
    http::HttpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![http::HttpPublicationSelection {
            connection: connection.id,
            slot: None,
            operation: TypeName::parse("registered.request").unwrap(),
        }],
    }
}

async fn agent_setup(origin: &str) -> AgentSetup {
    agent_setup_with(origin, None).await
}

async fn agent_setup_with(origin: &str, skill: Option<&str>) -> AgentSetup {
    agent_setup_full(origin, skill, false).await
}

async fn agent_setup_full(origin: &str, skill: Option<&str>, protected: bool) -> AgentSetup {
    agent_setup_source(origin, skill, protected, |_, _| {}).await
}

/// `skill` (its instructions) is created and linked to the agent before publication;
/// `protected` registers the tool as approval-required and gives the step an approval policy;
/// `customize` edits the source (given the owner actor id) before publication.
async fn agent_setup_source(
    origin: &str,
    skill: Option<&str>,
    protected: bool,
    customize: impl FnOnce(&mut Value, crate::domain::entities::transport::PrincipalId),
) -> AgentSetup {
    let approval = if protected {
        Approval::Owner
    } else {
        Approval::None
    };
    agent_setup_tools(
        origin,
        skill,
        approval,
        RunAssociation::Company,
        &["registered.request"],
        customize,
    )
    .await
}

/// `agent_setup_source` with the agent granted `tools` (registered operations or built-ins).
async fn agent_setup_tools(
    origin: &str,
    skill: Option<&str>,
    approval: Approval,
    association: RunAssociation,
    tools: &[&str],
    customize: impl FnOnce(&mut Value, crate::domain::entities::transport::PrincipalId),
) -> AgentSetup {
    let protected = approval != Approval::None;
    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let connection = if protected {
        Box::pin(protected_connection(&fixture, origin)).await
    } else {
        Box::pin(configured(&fixture, origin, Entrance::Tool)).await
    };
    let p = &fixture.persistence;
    let company = fixture.target.company;
    let agent = AgentPersistence::create(
        p,
        company.as_uuid(),
        AgentWrite {
            name: "Assistant".into(),
            slug: "assistant".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Answer with the requested JSON string.".into()),
            tool_bindings: Some(
                crate::adapters::persistence::agent_binding_selection::resolve_bindings_on(
                    &mut p.pool().acquire().await.unwrap(),
                    company.as_uuid(),
                    None,
                    &tools
                        .iter()
                        .map(|tool| TypeName::parse(*tool).unwrap())
                        .collect::<Vec<_>>(),
                )
                .await
                .unwrap(),
            ),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    crate::adapters::persistence::test_support::register_native_agent_address(p, &agent).await;
    CompanyPersistence::replace_model_connections_for_user(
        p,
        fixture.target.actor.user_id(),
        company.as_uuid(),
        vec![CompanyModelConnectionWrite {
            provider: SCRIPTED_PROVIDER.into(),
            api_key: Some("scripted-key".into()),
            models: vec![SCRIPTED_MODEL.into()],
            is_default: true,
        }],
    )
    .await
    .unwrap();
    if let Some(instructions) = skill {
        let skill_id = Uuid::new_v4();
        let root_unit = p.test_root_unit(company.as_uuid()).await;
        crate::adapters::persistence::test_support::insert_raw_company_skill(
            p.pool(),
            skill_id,
            company.as_uuid(),
            root_unit,
            "support",
            "Support",
            "Support policy",
            instructions,
            json!([]),
            &["registered.request"],
        )
        .await;
        sqlx::query(
            "INSERT INTO agent_skills(company_id,agent_id,skill_id,position) VALUES($1,$2,$3,0)",
        )
        .bind(company.as_uuid())
        .bind(agent.id)
        .bind(skill_id)
        .execute(p.pool())
        .await
        .unwrap();
    }
    fixture.publish_agent(agent.id).await;
    let directory = AgentPublicationDirectory {
        persistence: p.clone(),
        inner: Preflight,
    };
    let definitions =
        DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let mut draft = fixture.save(None);
    let mut source: Value =
        serde_json::from_str(&registry::example("agent.run").unwrap().source).unwrap();
    let member = match approval {
        Approval::Member => Some(member_person(&fixture).await),
        _ => None,
    };
    if protected {
        let reviewer = match member {
            Some((_, principal)) => principal,
            None => fixture.principal(fixture.target.actor.user_id()).await,
        };
        source["steps"]["start"]["with"]["approval"] = json!({"literal":{
            "reviewers":[{"kind":"principal","id":reviewer}],
            "deadline":(chrono::Utc::now()+chrono::Duration::minutes(20)).to_rfc3339()}});
    }
    customize(
        &mut source,
        crate::domain::entities::transport::PrincipalId::new(
            fixture.principal(fixture.target.actor.user_id()).await,
        ),
    );
    draft.content.source = source.to_string();
    definitions.save(draft).await.unwrap();
    let publication = fixture.publish();
    definitions.publish(publication.clone()).await.unwrap();
    let (binding_association, run_association) = match association {
        RunAssociation::Company => (RelatedAssociation::Company, RelatedAssociation::Company),
        RunAssociation::Agent | RunAssociation::AgentIn(_) => {
            let principal: Uuid = sqlx::query_scalar("SELECT id FROM principals WHERE agent_id=$1")
                .bind(agent.id)
                .fetch_one(fixture.persistence.pool())
                .await
                .unwrap();
            if let RunAssociation::AgentIn(slug) = association {
                // Moved to a child unit of the root, which becomes the run's own unit (one home,
                // plan 11 02A).
                sqlx::query(
                    "DELETE FROM department_members WHERE company_id=$1 AND principal_id=$2",
                )
                .bind(fixture.target.company.as_uuid())
                .bind(principal)
                .execute(fixture.persistence.pool())
                .await
                .unwrap();
                sqlx::query(
                    "WITH unit AS (INSERT INTO departments (id, company_id, parent_id, slug, name, created_by) \
                       SELECT gen_random_uuid(), company_id, id, $3, $3, $4 FROM departments \
                       WHERE company_id=$1 AND is_root RETURNING company_id, id) \
                     INSERT INTO department_members (company_id, department_id, principal_id) \
                     SELECT company_id, id, $2 FROM unit",
                )
                .bind(fixture.target.company.as_uuid())
                .bind(principal)
                .bind(slug)
                .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Fixture"}))
                .execute(fixture.persistence.pool())
                .await
                .unwrap();
            } else {
                // Placed in the root, which becomes the run's own unit.
                sqlx::query(
                    "INSERT INTO department_members (company_id, department_id, principal_id, access_level) \
                     SELECT company_id, id, $2, 0 FROM departments WHERE company_id=$1 AND is_root \
                     ON CONFLICT DO NOTHING",
                )
                .bind(fixture.target.company.as_uuid())
                .bind(principal)
                .execute(fixture.persistence.pool())
                .await
                .unwrap();
            }
            let agent_principal = crate::domain::entities::transport::PrincipalId::new(principal);
            let binding_association = RelatedAssociation::Principal(agent_principal);
            // Plan 11 04F: a non-owner member reviews an agent's direct thread only when they
            // participate in that thread.
            let run_association = if let Some((_, member_principal)) = member {
                let thread = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO threads (id, company_id, principal_id, subject) \
                     VALUES ($1, $2, $3, 'Blueprint review')",
                )
                .bind(thread)
                .bind(fixture.target.company.as_uuid())
                .bind(principal)
                .execute(fixture.persistence.pool())
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO thread_principals (company_id, target_principal_id, thread_id, principal_id, role) \
                     VALUES ($1, $2, $3, $4, 'participant')",
                )
                .bind(fixture.target.company.as_uuid())
                .bind(principal)
                .bind(thread)
                .bind(member_principal)
                .execute(fixture.persistence.pool())
                .await
                .unwrap();
                RelatedAssociation::Thread {
                    target: crate::entities::address::AddressTarget::Principal(agent_principal),
                    thread_id: crate::application::workflow::RelatedThreadId::new(thread),
                }
            } else {
                binding_association
            };
            (binding_association, run_association)
        }
    };
    let target = Box::pin(bound(
        &fixture,
        &connection,
        publication.version,
        Entrance::Tool,
        binding_association,
    ))
    .await;
    let claim = Box::pin(claimed(&fixture, target, run_association)).await;
    AgentSetup {
        fixture,
        connection,
        agent: agent.id,
        claim,
        recall: None,
        member,
    }
}

/// A verified company member person with no admin role: (account, principal).
async fn member_person(fixture: &Fixture) -> (Uuid, Uuid) {
    let pool = fixture.persistence.pool();
    let company = fixture.target.company;
    let user = Uuid::new_v4();
    let email = format!("{}@example.test", user.simple());
    sqlx::query(
        "INSERT INTO users (id, username, email, password_hash) VALUES ($1, $2, $3, 'test')",
    )
    .bind(user)
    .bind(user.simple().to_string())
    .bind(&email)
    .execute(pool)
    .await
    .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        pool,
        company,
        user,
        crate::entities::company_member::CompanyAccessRole::Member,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    let mut connection = pool.acquire().await.unwrap();
    let principal = crate::adapters::persistence::participant::create_person_principal_on(
        &mut connection,
        company.as_uuid(),
        user,
        "Member",
        &email,
    )
    .await
    .unwrap();
    (user, principal.as_uuid())
}

fn agent_runtime(
    setup: &AgentSetup,
) -> WorkflowAgentRuntime<PostgresPersistence, AgentActionTools> {
    let p = &setup.fixture.persistence;
    let http = HttpRuntime::with_approvals(
        p.clone(),
        HttpDestinationPolicy::new([setup.connection.origin.as_str().to_owned()]).unwrap(),
        lease(),
        Some(notices(p)),
    );
    let mcp = McpRuntime::new(
        p.clone(),
        Arc::new(HttpMcpClient::new(EndpointPolicy::default())),
        lease(),
    );
    let message = MessageRuntime::new(p.clone(), composer(p), "agents.test".into(), lease());
    let mut runtime = WorkflowAgentRuntime::new(
        ProviderRegistry::standard().unwrap(),
        p.clone(),
        AgentActionTools::new(Arc::new(http), Arc::new(mcp), Arc::new(message))
            .with_workflow_tools(Arc::new(p.clone())),
        Some(notices(p)),
        lease(),
    );
    if let Some(recall) = &setup.recall {
        runtime.set_recall(recall.clone());
    }
    runtime
}

async fn usage_rows(p: &PostgresPersistence, run: RunId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM model_usage_calls WHERE run_id=$1")
        .bind(run.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn workflow_agent_run_saves_tool_call_dispatches_once_and_replays_final_output() {
    let (origin, server) = server(HTTP_OK).await;
    let setup = Box::pin(agent_setup(&origin)).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            "registered__request",
            json!({"method":"POST","path":"/messages","body":{"message":"hello"}}),
        ),
        LlmTurn::text("\"done\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let runtime = agent_runtime(&setup);
    let kind = WorkflowStepKind("agent.run".into());
    let outcome = Box::pin(runtime.execute(&kind, &setup.claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("done"));
    let request = server.await.unwrap();
    assert!(request.starts_with("POST /messages"), "{request}");
    let requests = llm.observed();
    assert_eq!(requests.len(), 2);
    assert!(
        requests[0]["messages"]
            .to_string()
            .contains("untrusted input"),
        "context is delimited as data"
    );
    let p = &setup.fixture.persistence;
    let run = setup.claim.fence.scope.run;
    assert_eq!(usage_rows(p, run).await, 2);
    // Replay of the same attempt returns the saved output; no provider or effect call.
    let replay = Box::pin(runtime.execute(&kind, &setup.claim)).await;
    assert_eq!(replay.completed_result().unwrap(), json!("done"));
    assert_eq!(usage_rows(p, run).await, 2);
    assert_eq!(llm.finish().await.unwrap(), 2);
    let dispatches: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_action_dispatches")
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(dispatches, 1);
}

#[tokio::test]
async fn workflow_agent_run_refuses_revoked_model_connection_before_provider_entry() {
    let setup = Box::pin(agent_setup("http://127.0.0.1:1")).await;
    let llm = scripted_llm(vec![]).await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let p = &setup.fixture.persistence;
    sqlx::query("UPDATE company_model_connections SET models='{other-model}' WHERE company_id=$1")
        .bind(setup.fixture.target.company.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    let outcome = Box::pin(
        agent_runtime(&setup).execute(&WorkflowStepKind("agent.run".into()), &setup.claim),
    )
    .await;
    let failure = outcome.completed_result().unwrap_err();
    assert_eq!(failure.failure.code().as_str(), "agent.rejected");
    assert_eq!(usage_rows(p, setup.claim.fence.scope.run).await, 0);
    assert_eq!(llm.finish().await.unwrap(), 0);
}

#[tokio::test]
async fn workflow_agent_publication_refuses_forged_snapshot_and_keeps_frozen_version() {
    let (origin, server) = server(HTTP_OK).await;
    let setup = Box::pin(agent_setup(&origin)).await;
    let p = &setup.fixture.persistence;
    // A caller-supplied snapshot granting an extra tool never becomes a grant.
    let mut forged = setup_agent_snapshot(&setup).await;
    forged.agent_id = crate::entities::agent_capability::AgentId::new(Uuid::new_v4());
    let definitions = DefinitionService::new(
        Preflight,
        p.clone(),
        WorkflowSourceDecoder,
        ForgedAgents {
            http: http_directory(p, &setup.connection),
            agent: forged,
        },
    );
    let mut request = setup.fixture.publish();
    request.expected = DraftRevision::new(1).unwrap();
    request.key = IdempotencyKey::parse("forged-agent").unwrap();
    assert!(definitions.publish(request).await.is_err());
    // Editing the agent after publication neither blocks nor changes the frozen version.
    sqlx::query("UPDATE agents SET system_prompt='Edited later' WHERE id=$1")
        .bind(setup.agent)
        .execute(p.pool())
        .await
        .unwrap();
    crate::adapters::persistence::agent_capability::assign_test_tool_names(
        p,
        setup.agent,
        &["registered.request", "message.send"],
    )
    .await
    .unwrap();

    let mut llm = scripted_llm(vec![LlmTurn::text("\"frozen\"")]).await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(
        agent_runtime(&setup).execute(&WorkflowStepKind("agent.run".into()), &setup.claim),
    )
    .await;
    assert_eq!(outcome.completed_result().unwrap(), json!("frozen"));
    let requests = llm.observed();
    assert!(
        requests[0]["messages"]
            .to_string()
            .contains("Answer with the requested JSON string.")
    );
    assert!(!requests[0]["messages"].to_string().contains("Edited later"));
    assert!(!requests[0]["tools"].to_string().contains("message__send"));
    assert_eq!(llm.finish().await.unwrap(), 1);
    drop(server);
}

#[tokio::test]
async fn workflow_agent_run_refuses_removed_tool_grant_before_provider_entry() {
    let setup = Box::pin(agent_setup("http://127.0.0.1:1")).await;
    let llm = scripted_llm(vec![]).await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let p = &setup.fixture.persistence;
    sqlx::query("DELETE FROM agent_draft_bindings WHERE agent_id=$1")
        .bind(setup.agent)
        .execute(p.pool())
        .await
        .unwrap();
    setup.fixture.publish_agent(setup.agent).await;
    let outcome = Box::pin(
        agent_runtime(&setup).execute(&WorkflowStepKind("agent.run".into()), &setup.claim),
    )
    .await;
    assert_eq!(
        outcome
            .completed_result()
            .unwrap_err()
            .failure
            .code()
            .as_str(),
        "agent.rejected"
    );
    assert_eq!(usage_rows(p, setup.claim.fence.scope.run).await, 0);
    assert_eq!(llm.finish().await.unwrap(), 0);
}

/// The snapshot the production capture derives for the fixture agent.
async fn setup_agent_snapshot(setup: &AgentSetup) -> AgentReference {
    let bundle_json: Vec<u8> =
        sqlx::query_scalar("SELECT bundle FROM workflow_versions WHERE company_id=$1 LIMIT 1")
            .bind(setup.fixture.target.company.as_uuid())
            .fetch_one(setup.fixture.persistence.pool())
            .await
            .unwrap();
    let bundle = crate::application::workflow::publication::restore_bundle(
        &bundle_json,
        &WorkflowSourceDecoder,
    )
    .unwrap();
    bundle.snapshots().agents[0].clone()
}

/// 06-D5 F011/F014: unrelated saves keep workflow grants and required tools; Some replaces.
#[tokio::test]
async fn workflow_agent_capability_writers_preserve_unsupplied_lists() {
    use crate::application::use_cases::skill::{
        SkillManagementPersistence as SkillPersistence, SkillWrite,
    };
    let setup = Box::pin(agent_setup("http://127.0.0.1:1")).await;
    let p = &setup.fixture.persistence;
    let company = setup.fixture.target.company.as_uuid();
    let stored = |id: Uuid| async move {
        sqlx::query_scalar::<_, Vec<String>>("SELECT ARRAY(SELECT alias FROM agent_draft_bindings WHERE agent_id=agents.id ORDER BY position) FROM agents WHERE id=$1")
            .bind(id)
            .fetch_one(p.pool())
            .await
            .unwrap()
    };
    let unrelated = AgentWrite {
        name: "Assistant renamed".into(),
        slug: "assistant".into(),
        provider: Some(SCRIPTED_PROVIDER.into()),
        model: Some(SCRIPTED_MODEL.into()),
        ..Default::default()
    };
    AgentPersistence::update(p, setup.agent, unrelated.clone())
        .await
        .unwrap();
    assert_eq!(
        stored(setup.agent).await,
        vec!["registered.request".to_string()]
    );
    let mut cleared = unrelated;
    cleared.tool_bindings = Some(vec![]);
    AgentPersistence::update(p, setup.agent, cleared)
        .await
        .unwrap();
    assert!(stored(setup.agent).await.is_empty());
    let write = |required: Option<Vec<TypeName>>| SkillWrite {
        access_level: None,
        files: None,
        slug: "support".into(),
        name: "Support".into(),
        description: "Support policy".into(),
        instructions: "Be precise.".into(),
        required_tools: required,
        created_by: None,
    };
    let skill = SkillPersistence::create_company(
        p,
        setup.fixture.target.actor.user_id(),
        company,
        p.test_root_unit(company).await,
        write(Some(vec![TypeName::parse("registered.request").unwrap()])),
    )
    .await
    .unwrap();
    let actor = setup.fixture.target.actor.user_id();
    SkillPersistence::update_company(
        p,
        actor,
        company,
        skill.id,
        skill.current_revision_id,
        write(None),
    )
    .await
    .unwrap();
    let required: Vec<String> = sqlx::query_scalar(
        "SELECT rev.required_tools FROM skills AS s \
         JOIN skill_revisions AS rev ON rev.skill_id=s.id AND rev.id=s.current_revision_id \
         WHERE s.id=$1",
    )
    .bind(skill.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(required, vec!["registered.request".to_string()]);
}

/// 06-D5 F014: the SQL shape check accepts exactly the Rust `TypeName` grammar.
#[tokio::test]
async fn workflow_agent_capability_sql_shape_matches_type_names() {
    let setup = Box::pin(agent_setup("http://127.0.0.1:1")).await;
    let pool = setup.fixture.persistence.pool();
    let long = format!("a{}", "b".repeat(127));
    let too_long = format!("a{}", "b".repeat(128));
    for name in [
        "a",
        "a.b",
        "_x-1.y_2",
        "crm.lookup",
        "1a",
        "a..b",
        "a.",
        ".a",
        "a b",
        "a.-b",
        "ä",
        "",
        long.as_str(),
        too_long.as_str(),
    ] {
        let sql: bool =
            sqlx::query_scalar("SELECT public.valid_workflow_type_names(ARRAY[$1::text])")
                .bind(name)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(sql, TypeName::parse(name).is_ok(), "{name:?}");
    }
    let duplicate: bool =
        sqlx::query_scalar("SELECT public.valid_workflow_type_names(ARRAY['a','a'])")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(!duplicate);
    let many: Vec<String> = (0..33).map(|i| format!("t{i}")).collect();
    let bounded: bool = sqlx::query_scalar("SELECT public.valid_workflow_type_names($1)")
        .bind(&many)
        .fetch_one(pool)
        .await
        .unwrap();
    assert!(!bounded);
}

/// 06-D5 F014: a revocation committed while admission waits on the agent row is observed;
/// the provider is never entered.
#[tokio::test]
async fn workflow_agent_run_competing_revocation_refuses_admission() {
    let setup = Box::pin(agent_setup("http://127.0.0.1:1")).await;
    let llm = scripted_llm(vec![]).await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let p = &setup.fixture.persistence;
    let mut revoke = p.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM agents WHERE id=$1 FOR UPDATE")
        .bind(setup.agent)
        .execute(&mut *revoke)
        .await
        .unwrap();
    sqlx::query("UPDATE agent_binding_grants SET revoked_at=clock_timestamp() WHERE agent_id=$1 AND revoked_at IS NULL")
        .bind(setup.agent)
        .execute(&mut *revoke)
        .await
        .unwrap();
    let runtime = agent_runtime(&setup);
    let kind = WorkflowStepKind("agent.run".into());
    let run = runtime.execute(&kind, &setup.claim);
    let commit = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        revoke.commit().await.unwrap();
    };
    let (outcome, ()) = tokio::join!(Box::pin(run), commit);
    assert_eq!(
        outcome
            .completed_result()
            .unwrap_err()
            .failure
            .code()
            .as_str(),
        "agent.rejected"
    );
    assert_eq!(usage_rows(p, setup.claim.fence.scope.run).await, 0);
    assert_eq!(llm.finish().await.unwrap(), 0);
}

/// 06-D5 F014: capture refuses agents a workflow cannot run.
#[tokio::test]
async fn autonomous_agent_workflow_reference_checks_eligibility_while_admission_checks_readiness() {
    let (origin, _server) = server(HTTP_OK).await;
    let setup = Box::pin(agent_setup(&origin)).await;
    let p = &setup.fixture.persistence;
    let publish = |key: &'static str| {
        let fixture = &setup.fixture;
        async move {
            let definitions = DefinitionService::new(
                Preflight,
                p.clone(),
                WorkflowSourceDecoder,
                AgentPublicationDirectory {
                    persistence: p.clone(),
                    inner: Preflight,
                },
            );
            let mut request = fixture.publish();
            request.expected = DraftRevision::new(1).unwrap();
            request.key = IdempotencyKey::parse(key).unwrap();
            definitions.publish(request).await
        }
    };
    for (key, change) in [
        (
            "no-model",
            "UPDATE agents SET provider=NULL,model=NULL WHERE id=$1",
        ),
        (
            "unregistered",
            "WITH agent AS (UPDATE agents SET provider='openai',model='gpt-4o-mini' WHERE id=$1 RETURNING company_id) UPDATE workflow_http_operations SET revoked_at=clock_timestamp() WHERE company_id IN (SELECT company_id FROM agent)",
        ),
    ] {
        sqlx::query(change)
            .bind(setup.agent)
            .execute(p.pool())
            .await
            .unwrap();
        assert!(
            publish(key).await.is_ok(),
            "a published identity remains eligible: {key}"
        );
        let service = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight);
        let admitted = service
            .admit(autonomous_admission::request(&setup, key, Uuid::new_v4()).await)
            .await;
        assert_eq!(
            admitted.is_ok(),
            key == "no-model",
            "only live selected sources control new admission: {key}"
        );
    }
}

/// 06-F017: a slot-bound step HTTP selection is not an agent tool. Granting the same
/// operation to the agent refuses publication with an actionable error instead of
/// preparing the grant as an MCP slot.
#[tokio::test]
async fn autonomous_agent_workflow_reference_step_http_slot_does_not_change_agent_binding() {
    let (origin, _server) = server(HTTP_OK).await;
    let setup = Box::pin(agent_setup(&origin)).await;
    let p = &setup.fixture.persistence;
    let definitions = DefinitionService::new(
        Preflight,
        p.clone(),
        WorkflowSourceDecoder,
        AgentPublicationDirectory {
            persistence: p.clone(),
            inner: http::HttpPublicationDirectory {
                persistence: p.clone(),
                selections: vec![http::HttpPublicationSelection {
                    connection: setup.connection.id,
                    slot: Some(ResourceName::parse("service").unwrap()),
                    operation: TypeName::parse("registered.request").unwrap(),
                }],
            },
        },
    );
    let mut source: Value =
        serde_json::from_str(&registry::example("agent.run").unwrap().source).unwrap();
    source["resources"] = json!([{"slot":"service","kind":"http"}]);
    let mut draft = setup.fixture.save(Some(DraftRevision::new(1).unwrap()));
    draft.content.source = source.to_string();
    definitions.save(draft).await.unwrap();
    let mut request = setup.fixture.publish();
    request.expected = DraftRevision::new(2).unwrap();
    request.key = IdempotencyKey::parse("slot-bound-grant").unwrap();
    let bundle = definitions.publish(request).await.unwrap();
    assert_eq!(bundle.snapshots().agents[0].agent_id.as_uuid(), setup.agent);
    assert_eq!(
        bundle.snapshots().tools[0]
            .contract
            .connection
            .as_ref()
            .unwrap()
            .as_str(),
        "service"
    );
    let selected = crate::application::agent::AgentPublications::active_agent_revision(
        p,
        crate::application::agent::AgentPublicationScope {
            company: setup.fixture.target.company,
            actor: setup.fixture.target.actor,
            agent: crate::entities::agent_capability::AgentId::new(setup.agent),
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        matches!(selected.definition.tools[0].binding.source,crate::entities::agent_capability::AgentBindingSource::Http { connection, .. } if connection == setup.connection.id)
    );
}

/// 06-D5: unlinking a frozen skill revokes it before the next model admission.
#[tokio::test]
async fn workflow_agent_run_refuses_unlinked_skill_before_provider_entry() {
    let prompt = "Use the registered request for facts.";
    let setup = Box::pin(agent_setup_with("http://127.0.0.1:1", Some(prompt))).await;
    let llm = scripted_llm(vec![]).await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let p = &setup.fixture.persistence;
    sqlx::query("DELETE FROM agent_skills WHERE agent_id=$1")
        .bind(setup.agent)
        .execute(p.pool())
        .await
        .unwrap();
    setup.fixture.publish_agent(setup.agent).await;
    let outcome = Box::pin(
        agent_runtime(&setup).execute(&WorkflowStepKind("agent.run".into()), &setup.claim),
    )
    .await;
    assert_eq!(
        outcome
            .completed_result()
            .unwrap_err()
            .failure
            .code()
            .as_str(),
        "agent.rejected"
    );
    assert_eq!(llm.finish().await.unwrap(), 0);
}

/// 06-D5 F014: an agent edit committed while publish waits on the agent row fails publish.
#[tokio::test]
async fn autonomous_agent_workflow_reference_competing_draft_edit_preserves_reference() {
    let (origin, _server) = server(HTTP_OK).await;
    let setup = Box::pin(agent_setup(&origin)).await;
    let p = &setup.fixture.persistence;
    let definitions = DefinitionService::new(
        Preflight,
        p.clone(),
        WorkflowSourceDecoder,
        AgentPublicationDirectory {
            persistence: p.clone(),
            inner: http_directory(p, &setup.connection),
        },
    );
    let mut request = setup.fixture.publish();
    request.expected = DraftRevision::new(1).unwrap();
    request.key = IdempotencyKey::parse("racing-edit").unwrap();
    // Capture reads the current agent; the edit then holds the row until publish waits on it.
    let mut edit = p.pool().begin().await.unwrap();
    let publish = async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        definitions.publish(request).await
    };
    let commit = async {
        sqlx::query("UPDATE agents SET system_prompt='Edited concurrently' WHERE id=$1")
            .bind(setup.agent)
            .execute(&mut *edit)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        edit.commit().await.unwrap();
    };
    let (published, ()) = tokio::join!(Box::pin(publish), commit);
    assert!(
        published.is_ok(),
        "ordinary draft edits preserve the published agent identity reference"
    );
}

async fn protected_connection(fixture: &Fixture, origin: &str) -> HttpConnection {
    let p = &fixture.persistence;
    let (company, actor) = (fixture.target.company, fixture.target.actor);
    let connection = p
        .create_http(
            company,
            actor,
            None,
            HttpConnectionWrite {
                slug: crate::entities::value_objects::HttpConnectionSlug::from(format!(
                    "protected-{}",
                    &Uuid::new_v4().simple().to_string()[..12]
                )),
                origin: HttpOrigin::parse(origin).unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let connection = p
        .replace_http_secret(
            company,
            actor,
            connection.id,
            connection.revision,
            Some(SecretString::from("fixture-http-secret")),
        )
        .await
        .unwrap();
    let mut op = operation(company, "registered.request");
    op.approval_required = true;
    p.register_http_operation(company, actor, connection.id, connection.revision, op)
        .await
        .unwrap()
}

/// Approves the one open decision of the execution (decision views carry no command key reuse).
async fn approve_open(setup: &AgentSetup, key: &str) {
    use crate::application::workflow::decisions::{
        DecisionCommandKey, DecisionId, SubmitDecision, WorkflowDecisions,
    };
    let p = &setup.fixture.persistence;
    let scope = setup.claim.fence.scope;
    let id: Uuid = sqlx::query_scalar(
        "SELECT decision.id FROM workflow_decisions AS decision JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id WHERE decision.company_id=$1 AND decision.execution_id=$2 AND wait.state='waiting'",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let actor = setup.fixture.target.actor;
    let view = p
        .read_decision(scope.company, actor, DecisionId(id))
        .await
        .unwrap();
    p.submit_decision(SubmitDecision {
        company: scope.company,
        actor,
        decision: view.decision,
        command_key: DecisionCommandKey::parse(key).unwrap(),
        expected_revision: view.revision,
        expected_artifact: view.artifact_digest,
        choice: "approve".into(),
        feedback: String::new(),
        data: json!({}),
        teach: None,
    })
    .await
    .unwrap();
}

async fn reclaim(setup: &AgentSetup) -> ClaimedWorkflow {
    setup
        .fixture
        .persistence
        .claim_io(
            setup.claim.fence.scope,
            WorkflowWorkerId(Uuid::new_v4()),
            lease(),
        )
        .await
        .unwrap()
        .expect("the continued agent job is claimable")
}

/// Serves `count` sequential HTTP requests, each answered with `HTTP_OK`.
async fn servers(count: usize) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut seen = Vec::new();
        for _ in 0..count {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0; 8192];
            let read = socket.read(&mut bytes).await.unwrap();
            socket.write_all(HTTP_OK.as_bytes()).await.unwrap();
            seen.push(String::from_utf8(bytes[..read].to_vec()).unwrap());
        }
        seen
    });
    (origin, task)
}

#[path = "agent_driver_tests.rs"]
mod driver;

#[path = "blueprint_tool_runtime_tests.rs"]
mod blueprint_tools;

#[path = "agent_recovery_tests.rs"]
mod recovery;

#[path = "agent_model_step_tests.rs"]
mod model_steps;

#[path = "learning_model_step_tests.rs"]
mod learning_model_step;

#[path = "layer_skill_model_step_tests.rs"]
mod layer_skill_model_step;

#[path = "memory_park_race_tests.rs"]
mod memory_park_race;

#[path = "knowledge_search_tests.rs"]
mod knowledge_search;

#[tokio::test]
async fn knowledge_run_level_model_continues_after_refused_http_tool_without_egress() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let setup = Box::pin(agent_setup(&origin)).await;
    let p = &setup.fixture.persistence;
    let scope = setup.claim.fence.scope;
    let mut tx = p.pool().begin().await.unwrap();
    crate::adapters::persistence::workflow::knowledge::raise_content_level_on(
        &mut tx,
        scope.company,
        scope.run,
        crate::entities::access_level::AccessLevel::L5,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut llm=scripted_llm(vec![LlmTurn::tool_call("registered__request",json!({"method":"POST","path":"/messages","body":{"message":"withheld private content"}})),LlmTurn::text("\"continued safely\"")]).await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let result = Box::pin(
        agent_runtime(&setup).execute(&WorkflowStepKind("agent.run".into()), &setup.claim),
    )
    .await;
    assert_eq!(
        result.completed_result().unwrap(),
        json!("continued safely")
    );
    let requests = llm.observed();
    assert_eq!(requests.len(), 2);
    assert!(
        requests[1]["messages"]
            .to_string()
            .contains(crate::app_error::KNOWLEDGE_AUDIENCE_BELOW_CONTENT)
    );
    assert_eq!(llm.finish().await.unwrap(), 2);
    assert!(
        tokio::time::timeout(Duration::from_millis(40), listener.accept())
            .await
            .is_err()
    );
    assert_eq!(
        action_counts(&setup.fixture).await,
        ActionCounts {
            dispatches: 0,
            entries: 0,
            receipts: 0
        }
    );
}

#[path = "autonomous_agent_admission_tests.rs"]
mod autonomous_admission;

#[path = "autonomous_agent_provisioning_tests.rs"]
mod autonomous_provisioning;

#[path = "autonomous_agent_graph_tests.rs"]
mod autonomous_graph;

#[path = "autonomous_agent_origin_schema_tests.rs"]
mod origin_schema;

#[path = "autonomous_agent_view_tests.rs"]
mod autonomous_views;

#[path = "agent_history_identity_tests.rs"]
mod history_identity;

#[path = "agent_history_storage_tests.rs"]
mod history_storage;
