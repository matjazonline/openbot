use super::*;

#[tokio::test]
async fn gmail_mcp_reply_g02_rerun_refuses_corrupt_original_with_plain_head() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    Box::pin(agent(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(draft_binding(
        &journey,
        &api,
        connection,
        &[journey.fixture.owner.id],
    ))
    .await;
    let original = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    let command = Box::pin(direct_command(&api, &binding)).await;
    let run = api.start(&binding, command, StatusCode::CREATED).await;
    let run_path = format!("/workflow-runs/{run}");
    let launched = api
        .request("GET", &run_path, json!(null), StatusCode::OK)
        .await;
    api.request(
        "POST",
        &format!("{run_path}/cancel"),
        json!({"expected_revision":launched["revision"],"command_key":"cancel-original"}),
        StatusCode::OK,
    )
    .await;
    Box::pin(rebind_plain(&api, &binding)).await;

    let pool = journey.env.persistence.pool();
    let version = parse_id(&original["version_id"]);
    sqlx::query(
        "UPDATE workflow_version_mcp_selections SET google_evidence=NULL
        WHERE company_id=$1 AND version_id=$2",
    )
    .bind(api.company)
    .bind(version)
    .execute(pool)
    .await
    .unwrap();
    let pane = workflows::run_page_for_tests(
        &journey.env.persistence,
        journey.fixture.owner.id,
        api.company,
        run,
        None,
    )
    .await
    .unwrap();
    assert!(
        !pane.contains(&format!("/ui/workflow-runs/{run}/rerun")),
        "{pane}"
    );
    let (status, html) = response_text(
        form(
            &api,
            &format!("/ui/workflow-runs/{run}/rerun?company_id={}", api.company),
            &[("command_key", "never-rerun-corrupt-gmail")],
        )
        .await,
    )
    .await;
    assert!(
        matches!(status, StatusCode::OK | StatusCode::CONFLICT),
        "{status}: {html}"
    );
    assert!(html.contains("require a fresh selection"), "{html}");
    let command = json!({"command_key":"forged-rerun","rerun_of":run,"input":{},
        "association":{"kind":"company"}});
    let refused = api
        .request(
            "POST",
            &format!("{binding}/runs"),
            command,
            StatusCode::CONFLICT,
        )
        .await;
    assert!(
        refused.to_string().contains("require a fresh selection"),
        "{refused}"
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_runs")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert!(journey.server.gmail_calls().is_empty());
}

#[tokio::test]
async fn gmail_mcp_reply_g02_rerun_refuses_read_original_with_draft_head() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    Box::pin(agent(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let read = api
        .command(&binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
        .await;
    let original = api.start(&binding, read, StatusCode::CREATED).await;
    Box::pin(drive_fixture(&journey, original)).await;
    execution(&journey, original).await;
    let rerun_url = format!(
        "/ui/workflow-runs/{original}/rerun?company_id={}",
        api.company
    );
    let response = form(&api, &rerun_url, &[("command_key", "unchanged-read")]).await;
    let selection_url = response
        .headers()
        .get("HX-Redirect")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(selection_url.contains(&format!("rerun_of={original}")));
    let (status, html) = response_text(get(&api, &selection_url).await).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    let command = html
        .split_once("name=\"command\" value=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    let command = command.replace("&quot;", "\"").replace("&amp;", "&");

    Box::pin(rebind_read_to_draft(&journey, &api, connection, &binding)).await;
    Box::pin(assert_ui_rerun_refused(&api, original, "changed-read")).await;
    let pane = workflows::run_page_for_tests(
        &journey.env.persistence,
        journey.fixture.owner.id,
        api.company,
        original,
        None,
    )
    .await
    .unwrap();
    assert!(
        !pane.contains(&format!("/ui/workflow-runs/{original}/rerun")),
        "{pane}"
    );
    assert!(
        !pane.contains("same rerun") && !pane.contains("Prepare another rerun"),
        "{pane}"
    );

    for response in [
        get(&api, &selection_url).await,
        form(
            &api,
            &selection_url,
            &[("command", &command), ("accept", "on"), ("thread_id", "T")],
        )
        .await,
    ] {
        assert!(!response.headers().contains_key("HX-Redirect"));
        let (status, html) = response_text(response).await;
        assert_eq!(status, StatusCode::CONFLICT, "{html}");
        assert!(html.contains("require a fresh selection"), "{html}");
    }
    let mut command = Box::pin(direct_command(&api, &binding)).await;
    command["rerun_of"] = json!(original);
    let refused = api
        .request(
            "POST",
            &format!("{binding}/runs"),
            command,
            StatusCode::CONFLICT,
        )
        .await;
    assert!(refused.to_string().contains("require a fresh selection"));
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_runs), (SELECT count(*) FROM workflow_decisions)",
    )
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(counts, (1, 0));
    assert_eq!(journey.server.gmail_calls().len(), 1);
    assert!(journey.server.gmail_drafts().is_empty());
}

fn plain_source(workflow: Uuid) -> serde_json::Value {
    json!({
        "format_version":1, "workflow_id":workflow,
        "input_schema":{"type":"object"}, "parameter_schema":{"type":"object"},
        "output_schema":true, "resources":[], "entry":"finish",
        "steps":{"finish":{"type":"data.map","with":{"value":{"literal":{"done":true}},
        "output_schema":{"literal":{"type":"object"}}},"routes":{"success":"$end"}}},
        "limits":{"max_steps":10,"max_context_bytes":65536}
    })
}

async fn rebind_plain(api: &Api, binding: &str) {
    Box::pin(replace_head(
        api,
        binding,
        plain_source(Uuid::nil()),
        vec![],
        json!({}),
        json!({}),
    ))
    .await;
}

async fn rebind_thread(api: &Api, connection: Uuid, binding: &str) {
    let source = serde_json::from_str::<serde_json::Value>(THREAD).unwrap()["source"].clone();
    Box::pin(replace_head(
        api,
        binding,
        source,
        vec![json!({"connection":connection,"slot":"mail","tool":"get_thread"})],
        json!({"mail":connection}),
        json!({}),
    ))
    .await;
}

async fn rebind_read_to_draft(journey: &Journey, api: &Api, connection: Uuid, binding: &str) {
    let source = serde_json::from_str::<serde_json::Value>(REPLY).unwrap()["source"].clone();
    let mcp = ["get_message", "create_draft"]
        .map(|tool| json!({"connection":connection,"slot":"mail","tool":tool}));
    let reviewer = principal(journey, journey.fixture.owner.id).await;
    Box::pin(replace_head(
        api,
        binding,
        source,
        mcp.to_vec(),
        json!({"mail":connection}),
        json!({"reviewers":[{"kind":"principal","id":reviewer}]}),
    ))
    .await;
}

async fn replace_head(
    api: &Api,
    binding: &str,
    source: serde_json::Value,
    mcp: Vec<serde_json::Value>,
    resources: serde_json::Value,
    params: serde_json::Value,
) {
    let original = api
        .request("GET", binding, json!(null), StatusCode::OK)
        .await;
    let workflow = parse_id(&original["workflow_id"]);
    let published = Box::pin(publish_for_rebind(api, workflow, source, mcp)).await;
    api.request(
        "PUT",
        binding,
        json!({
            "expected_state_revision":original["state_revision"],
            "association":{"kind":"company"},"version_id":published["version_id"],
            "params":params,"resources":resources
        }),
        StatusCode::OK,
    )
    .await;
    let head = api
        .request("GET", binding, json!(null), StatusCode::OK)
        .await;
    assert_eq!(head["active"], true);
    assert_eq!(head["workflow_id"], json!(workflow));
    assert_ne!(head["version_id"], original["version_id"]);
}

async fn publish_for_rebind(
    api: &Api,
    workflow: Uuid,
    mut source: serde_json::Value,
    mcp: Vec<serde_json::Value>,
) -> serde_json::Value {
    let definition = format!("/workflow-definitions/{workflow}");
    let draft = api
        .request("GET", &definition, json!(null), StatusCode::OK)
        .await;
    source["workflow_id"] = json!(workflow);
    let saved = api.request("PUT", &definition, json!({
        "expected_revision":draft["revision"],"title":"Republished fixture","source":source.to_string()
    }), StatusCode::OK).await;
    api.request(
        "POST",
        &format!("{definition}/publish"),
        json!({
            "expected_revision":saved["revision"],"command_key":Uuid::new_v4(),"mcp":mcp
        }),
        StatusCode::OK,
    )
    .await
}

#[tokio::test]
async fn gmail_mcp_selection_standalone_message_requires_the_optional_thread() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(api.publish(
        &standalone_get_message().to_string(),
        connection,
        &["get_message"],
        json!({}),
    ))
    .await;
    let db = journey.env.persistence.pool();
    for (input, response_thread, matches) in [
        (json!({"message_id":"B","thread_id":"T"}), "T", true),
        (json!({"message_id":"B","thread_id":"T"}), "U", false),
        (json!({"message_id":"B"}), "U", true),
    ] {
        journey.server.gmail_read_override(json!({
            "content":[], "isError":false,
            "structuredContent":{
                "id":"B","threadId":response_thread,"sender":"ben@example.test",
                "subject":"Selected","plaintextBody":"The Thursday request."
            }
        }));
        let command = api.command(&binding, json!({"kind":"direct"}), input).await;
        let run = api.start(&binding, command, StatusCode::CREATED).await;
        Box::pin(drive_fixture(&journey, run)).await;
        let facts: (String, i64, i64, Option<serde_json::Value>) = sqlx::query_as(
            "SELECT state,
                (SELECT count(*) FROM workflow_executions WHERE run_id=$1 AND step_id='project'),
                (SELECT count(*) FROM workflow_action_receipts WHERE run_id=$1),
                (SELECT committed_output FROM workflow_executions WHERE run_id=$1 AND step_id='project')
             FROM workflow_runs WHERE id=$1",
        ).bind(run).fetch_one(db).await.unwrap();
        let wanted = if matches {
            ("succeeded".to_owned(), 1, 1, Some(json!(response_thread)))
        } else {
            ("waiting".to_owned(), 0, 0, None)
        };
        assert_eq!(facts, wanted, "{}", run_failure(db, api.company, run).await);
        if !matches {
            let facts = run_failure(db, api.company, run).await;
            assert_eq!(facts["waiting"], "reconciliation", "{facts}");
        }
    }
    assert_eq!(journey.server.gmail_calls().len(), 3);
    assert!(journey.server.gmail_drafts().is_empty());
}

fn standalone_get_message() -> serde_json::Value {
    let fixture: serde_json::Value = serde_json::from_str(REPLY).unwrap();
    let mut read = fixture["source"]["steps"]["read"].clone();
    read["routes"] = json!({"success":"project"});
    json!({"source":{
        "format_version":1,
        "input_schema":{"type":"object","properties":{
            "message_id":{"type":"string"},"thread_id":{"type":"string"}
        },"required":["message_id"],"additionalProperties":false},
        "parameter_schema":{"type":"object"},
        "output_schema":{"type":"string"},
        "resources":[{"slot":"mail","kind":"mcp"}],
        "entry":"read",
        "steps":{"read":read, "project":{"type":"data.map","with":{
            "value":{"default":{"ref":"/steps/read/output/structuredContent/threadId","value":{"literal":""}}},
            "output_schema":{"literal":{"type":"string"}}
        },"routes":{"success":"$end"}}},
        "limits":{"max_steps":10,"max_context_bytes":65536}
    }})
}

use crate::application::workflow::{
    lifecycle::{PublicationDependencies, PublicationDirectory},
    templates::CompanyWorkflowDraft,
};

struct MutateAfterCapture<'a, D> {
    inner: D,
    journey: &'a Journey,
    agent: Uuid,
}

#[async_trait::async_trait]
impl<D: PublicationDirectory> PublicationDirectory for MutateAfterCapture<'_, D> {
    async fn capture(
        &self,
        actor: WorkflowActor,
        draft: &CompanyWorkflowDraft,
    ) -> crate::app_error::AppResult<PublicationDependencies> {
        let captured = self.inner.capture(actor, draft).await?;
        assert!(!captured.snapshots.agents.is_empty());
        Box::pin(republish_agent_with(self.journey, self.agent, None)).await;
        Ok(captured)
    }
}

async fn republish_agent_with(journey: &Journey, id: Uuid, skill: Option<Uuid>) {
    use crate::{
        adapters::persistence::test_support::register_native_agent_address,
        application::agent::{
            AgentDraftPersistence, AgentToolAssignment, AgentToolChoice, SaveCompanyAgent,
        },
        entities::agent_capability::{AgentBuiltinTool, AgentToolAlias},
    };
    let scope = AgentPublicationScope {
        company: CompanyId::new(journey.fixture.company.id),
        actor: WorkflowActor::authenticated(journey.fixture.owner.id).unwrap(),
        agent: AgentId::new(id),
    };
    let persistence = journey.env.persistence.as_ref();
    let fixture = persistence.get_by_id(id).await.unwrap().unwrap();
    register_native_agent_address(persistence, &fixture).await;
    let tool = AgentBuiltinTool::MessageReply;
    let tools = if skill.is_none() {
        vec![AgentToolAssignment {
            binding: None,
            alias: AgentToolAlias::parse(tool.name()).unwrap(),
            choice: AgentToolChoice::Builtin { tool },
        }]
    } else {
        vec![]
    };
    persistence
        .save_company_agent(SaveCompanyAgent {
            scope,
            expected_revision: fixture.draft_revision,
            write: AgentWrite {
                name: fixture.name,
                slug: fixture.slug,
                provider: fixture.provider,
                model: fixture.model,
                system_prompt: fixture.system_prompt,
                skill_ids: skill.into_iter().collect(),
                ..Default::default()
            },
            tools: Some(tools),
        })
        .await
        .unwrap();
    let publications = journey.env.workflow.agent_publications();
    let preview = publications.preview_agent(scope).await.unwrap();
    let published = publications
        .publish_agent(PublishAgent {
            scope,
            expected_draft_revision: preview.draft_revision,
            expected_active_revision: preview.active_revision,
            key: AgentPublicationKey::parse("mutated-mail-preparer").unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(
        published.definition.tools.len(),
        usize::from(skill.is_none())
    );
    assert_eq!(
        published.definition.skills.len(),
        usize::from(skill.is_some())
    );
}

#[tokio::test]
async fn gmail_mcp_reply_publication_commit_rechecks_active_agent_after_capture() {
    use crate::{
        adapters::{
            persistence::workflow::{
                agent_publication::AgentPublicationDirectory,
                child_publication::ChildPublicationDirectory, mcp::McpPublicationSelection,
                tool_publication::ToolPublicationDirectory,
            },
            workflow_source::WorkflowSourceDecoder,
        },
        application::workflow::{
            LifecycleAuthorizer,
            lifecycle::{DefinitionService, DefinitionTarget, PublishDraft},
        },
        domain::workflow::{ResourceName, VersionId, WorkflowId},
    };
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let agent = Box::pin(agent(&journey)).await;
    let api = Api::new(&journey).await;
    let (definition, draft) = Box::pin(save_reply_definition(&api)).await;
    let company = CompanyId::new(api.company);
    let mut parts = definition.rsplit('/');
    let workflow = WorkflowId::new(parts.next().unwrap().parse().unwrap());
    let p = journey.env.persistence.as_ref().clone();
    let directory = ChildPublicationDirectory {
        persistence: p.clone(),
        inner: AgentPublicationDirectory {
            persistence: p.clone(),
            inner: ToolPublicationDirectory {
                persistence: p.clone(),
                http: vec![],
                mcp: ["get_message", "create_draft"]
                    .into_iter()
                    .map(|name| McpPublicationSelection {
                        connection,
                        slot: ResourceName::parse("mail").unwrap(),
                        tool: crate::domain::workflow::TypeName::parse(name).unwrap(),
                    })
                    .collect(),
            },
        },
    };
    let service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        MutateAfterCapture {
            inner: directory,
            journey: &journey,
            agent,
        },
    );
    let version = VersionId::new(Uuid::new_v4());
    let result = Box::pin(
        service.publish(PublishDraft {
            target: DefinitionTarget {
                company,
                actor: WorkflowActor::authenticated(journey.fixture.owner.id).unwrap(),
                workflow,
            },
            expected: crate::domain::workflow::DraftRevision::new(
                draft["revision"].as_u64().unwrap(),
            )
            .unwrap(),
            version,
            key: crate::application::workflow::IdempotencyKey::parse("mutated-publication")
                .unwrap(),
            practice_moves: vec![],
        }),
    )
    .await;
    use crate::{app_error::AppError, application::workflow::lifecycle::LifecycleError};
    let error = result.err().expect("publication must reject the new tools");
    assert!(
        matches!(&error, LifecycleError::Application(AppError::BadRequest(message))
                 if message.contains("tool-free agent without skills")),
        "{error:?}"
    );
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workflow_versions WHERE company_id=$1 AND id=$2")
            .bind(api.company)
            .bind(version.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(rows, 0);
    assert!(journey.server.gmail_calls().is_empty());
}

async fn save_reply_definition(api: &Api) -> (String, serde_json::Value) {
    let workflow = Uuid::new_v4();
    let mut source = serde_json::from_str::<serde_json::Value>(REPLY).unwrap()["source"].clone();
    source["workflow_id"] = json!(workflow);
    let definition = format!("/workflow-definitions/{workflow}");
    let saved = api
        .request(
            "PUT",
            &definition,
            json!({
                "title":"Tool-free reply","source":source.to_string()
            }),
            StatusCode::OK,
        )
        .await;
    (definition, saved)
}

#[tokio::test]
async fn gmail_mcp_reply_binding_activation_rechecks_active_agent_skills() {
    use crate::use_cases::skill::{SkillManagementPersistence, SkillWrite};
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let agent = Box::pin(agent(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(draft_binding(
        &journey,
        &api,
        connection,
        &[journey.fixture.owner.id],
    ))
    .await;
    let active = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    let inactive = api
        .request(
            "POST",
            &format!("{binding}/deactivate"),
            json!({
                "expected_state_revision":active["state_revision"]
            }),
            StatusCode::OK,
        )
        .await;
    let p = journey.env.persistence.as_ref();
    let skill = p
        .create_company(
            journey.fixture.owner.id,
            api.company,
            p.test_root_unit(api.company).await,
            SkillWrite {
                slug: "reply-skill".into(),
                name: "Reply skill".into(),
                description: "Synthetic skill".into(),
                instructions: "Use a short reply.".into(),
                access_level: None,
                files: None,
                required_tools: None,
                created_by: None,
            },
        )
        .await
        .unwrap();
    Box::pin(republish_agent_with(&journey, agent, Some(skill.id))).await;
    let denied = api
        .request(
            "POST",
            &format!("{binding}/activate"),
            json!({
                "expected_state_revision":inactive["state_revision"]
            }),
            StatusCode::BAD_REQUEST,
        )
        .await;
    assert!(
        denied
            .to_string()
            .contains("tool-free agent without skills"),
        "{denied}"
    );
    let after = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    assert_eq!(after["state_revision"], inactive["state_revision"]);
    assert_eq!(after["active"], false);
    assert!(journey.server.gmail_calls().is_empty());
}

#[path = "ui_integrations_gmail_rerun_classification_tests.rs"]
mod rerun_classification_tests;
