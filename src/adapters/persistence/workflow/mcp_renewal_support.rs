//! Genuine MCP execution authority sharing a private account with HTTP fixtures.
use super::*;
use crate::{
    adapters::persistence::{
        integration_bindings::PostgresIntegrationBindings, integrations::PostgresVault,
    },
    application::{
        integrations::{AuthorizedInvocation, ExecutionContext, VerifiedOwner},
        use_cases::integration_binding::*,
    },
    domain::integrations::{AppId, ConnectedAccount, DispatchId},
};
pub(in crate::adapters::persistence::workflow) struct Proof {
    pub invocation: AuthorizedInvocation,
    pub context: ExecutionContext,
    pub request: ActionDispatchRequest,
}
async fn attach_account(
    setup: &McpSetup,
    vault: &PostgresVault,
    account: &ConnectedAccount,
    app: AppId,
) {
    let host = PostgresIntegrationBindings {
        persistence: setup.fixture.persistence.clone(),
        vault: vault.clone(),
    };
    let proposal = host
        .propose(
            setup.actor().user_id(),
            ProposeBinding {
                company: setup.company().as_uuid(),
                connection: setup.connection.id,
                kind: BindingKind::Mcp,
                app,
                expected_revision: setup.connection.revision,
            },
        )
        .await
        .unwrap();
    host.confirm(
        VerifiedOwner::from_verified_client(account.owner.clone()),
        proposal.id,
        account.id,
        account.authorization_revision,
    )
    .await
    .unwrap();
}
pub(in crate::adapters::persistence::workflow::tests) async fn configured_setup(
    original: &Fixture,
    vault: &PostgresVault,
    account: &ConnectedAccount,
    app: AppId,
) -> McpSetup {
    configured_setup_for(original, vault, account, app, FixtureTool::Lookup).await
}

#[derive(Clone, Copy)]
enum FixtureTool {
    Lookup,
    SearchThreads,
    CalendarList,
}
impl FixtureTool {
    fn name(self) -> &'static str {
        match self {
            Self::Lookup => TOOL,
            Self::SearchThreads => "search_threads",
            Self::CalendarList => "list_events",
        }
    }

    fn definition(self, workflow: WorkflowId) -> Value {
        let mut definition = source();
        definition["workflow_id"] = json!(workflow.as_uuid());
        if matches!(self, Self::SearchThreads) {
            definition["input_schema"] = json!({
                "type":"object","properties":{"query":{"type":"string","maxLength":256}},
                "required":["query"],"additionalProperties":false
            });
            let step = &mut definition["steps"]["lookup"]["with"];
            step["tool"]["literal"] = json!(self.name());
            step["arguments"]["object"] = json!({
                "query": {"ref": "/input/query"},
                "pageSize": {"literal": 10},
                "includeTrash":{"literal":false},
                "view":{"literal":"THREAD_VIEW_MINIMAL"}
            });
        }
        if matches!(self, Self::CalendarList) {
            definition["input_schema"] = json!({
                "type":"object","properties":{"arguments":calendar_list_schema()},
                "required":["arguments"],"additionalProperties":false
            });
            definition["resources"][0]["slot"] = json!("calendar");
            definition["steps"] = json!({
                "lookup":{"type":"mcp.call","with":{
                    "connection":{"literal":"calendar"},"tool":{"literal":self.name()},
                    "arguments":{"ref":"/input/arguments"}
                },"routes":{"success":"$end"}}
            });
        }
        definition
    }

    async fn configure(self, fixture: &Fixture, endpoint: &str) -> (CompanyMcpConnection, Uuid) {
        if matches!(self, Self::Lookup) {
            return configured(fixture, endpoint).await;
        }
        let (write, operation) = self.catalog(fixture, endpoint);
        configured_operation(fixture, write, operation).await
    }
    fn catalog(self, fixture: &Fixture, endpoint: &str) -> (McpConnectionWrite, McpOperation) {
        let name = self.name();
        let mut write = connection_write(endpoint);
        let mut operation = operation(fixture.target.company);
        let input = if matches!(self, Self::CalendarList) {
            calendar_list_schema()
        } else {
            json!({"type":"object","properties":{
            "query":{"type":"string","minLength":1,"maxLength":256},
            "pageSize":{"const":10},"includeTrash":{"const":false},"view":{"const":"THREAD_VIEW_MINIMAL"}
        },"required":["query","pageSize","includeTrash","view"],"additionalProperties":false})
        };
        operation.tool.contract.name = TypeName::parse(name).unwrap();
        operation.tool.contract.input_schema = input.clone();
        operation.tool.policy.capability = TypeName::parse(format!("mcp.{name}")).unwrap();
        write.discovered_tools[0].name = name.to_owned().try_into().unwrap();
        write.discovered_tools[0].description = "Search mailbox threads".into();
        write.discovered_tools[0].input_schema = input;
        if matches!(self, Self::SearchThreads) {
            let mut output = operation.tool.contract.output_schema.clone();
            output["properties"]["threads"] = json!({"type":"array","items":{"type":"object"}});
            operation.tool.contract.output_schema = output.clone();
            write.discovered_tools[0].output_schema = Some(output);
        }
        write.tool_grants = vec![name.to_owned().try_into().unwrap()];
        (write, operation)
    }
}

async fn configured_setup_for(
    original: &Fixture,
    vault: &PostgresVault,
    account: &ConnectedAccount,
    app: AppId,
    tool: FixtureTool,
) -> McpSetup {
    let fixture = Fixture {
        _db: original._db.clone(),
        persistence: original.persistence.clone(),
        target: DefinitionTarget {
            workflow: WorkflowId::new(Uuid::new_v4()),
            ..original.target
        },
    };
    let server = mcp_server(Call::Json).await;
    let entry = vault.registry.get(&app).unwrap();
    let endpoint = entry
        .app
        .destinations
        .first()
        .map_or("https://mcp.example.test/rpc", |destination| {
            destination.as_str()
        });
    let google = crate::application::integrations::manifests::is_google_mcp(endpoint);
    let tool = if endpoint == crate::application::integrations::manifests::CALENDAR_MCP_ENDPOINT {
        FixtureTool::CalendarList
    } else if google {
        FixtureTool::SearchThreads
    } else {
        tool
    };
    let (connection, operation) = if google {
        Box::pin(configure_google(
            &fixture,
            vault,
            account,
            app.clone(),
            tool,
            endpoint,
        ))
        .await
    } else {
        Box::pin(tool.configure(&fixture, endpoint)).await
    };
    let definition = tool.definition(fixture.target.workflow);
    let version = Box::pin(publish_unique(
        &fixture,
        connection.id,
        definition,
        tool.name(),
    ))
    .await;
    let target = Box::pin(bound_slot(
        &fixture,
        connection.id,
        version,
        tool_slot(tool.name()),
    ))
    .await;
    let client = guarded_client(&server.url);
    let setup = McpSetup {
        fixture,
        server,
        connection,
        operation,
        version,
        target,
        client,
    };
    if !google {
        attach_account(&setup, vault, account, app).await;
    }
    setup
}

async fn configure_google(
    fixture: &Fixture,
    vault: &PostgresVault,
    account: &ConnectedAccount,
    app: AppId,
    tool: FixtureTool,
    endpoint: &str,
) -> (CompanyMcpConnection, Uuid) {
    use crate::adapters::{
        http::session::SessionAuthority, persistence::integrations::connect_tests::verified,
    };
    use crate::application::{
        integrations::screening::disclosure_digest,
        workflow::mcp::{GoogleCatalogReview, GoogleToolReview},
    };
    use crate::domain::integrations::AppPolicyDigest;
    let p = &fixture.persistence;
    let company = fixture.target.company;
    let actor = fixture.target.actor;
    let unit = p.test_root_unit(company.as_uuid()).await;
    let (mut write, _) = tool.catalog(fixture, endpoint);
    let tools = std::mem::take(&mut write.discovered_tools);
    write.tool_grants.clear();
    write.enabled = false;
    write.auth = McpAuth::None;
    let pending = p
        .create_google_mcp_connection(actor.user_id(), company.as_uuid(), unit, app.clone(), write)
        .await
        .unwrap();
    let host = PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    };
    let sessions = SessionAuthority::new(
        &crate::infra::config::AppConfig::for_test(),
        Arc::new(p.clone()),
    );
    let cookie = sessions.cookie_for_test(actor.user_id()).await;
    let owner = verified(sessions.verify(cookie.value()).await.unwrap().unwrap());
    // Renewal fixtures start with a synthetic expired credential. Setup's outbound
    // discovery is represented by its scripted result so setup cannot consume that refresh.
    let digest = disclosure_digest();
    sqlx::query("UPDATE integration_accounts SET screening_acceptance=$2 WHERE id=$1")
        .bind(account.id.as_uuid())
        .bind(&digest)
        .execute(p.pool())
        .await
        .unwrap();
    let accepted = Some(AppPolicyDigest::parse(digest).unwrap());
    let propose = |revision| {
        host.propose(
            actor.user_id(),
            ProposeBinding {
                company: company.as_uuid(),
                connection: pending.id,
                kind: BindingKind::Mcp,
                app: app.clone(),
                expected_revision: revision,
            },
        )
    };
    let discover = propose(pending.revision).await.unwrap();
    host.confirm_screened(
        owner.clone(),
        discover.id,
        account.id,
        account.authorization_revision,
        accepted.clone(),
    )
    .await
    .unwrap();
    let revision: i64 = sqlx::query_scalar(
        "UPDATE company_mcp_connections SET google_setup_phase='discovered',discovery_json=$3,revision=revision+1
         WHERE company_id=$1 AND id=$2 RETURNING revision",
    ).bind(company.as_uuid()).bind(pending.id).bind(json!(tools)).fetch_one(p.pool()).await.unwrap();
    p.review_google_catalog(
        company,
        actor,
        GoogleCatalogReview {
            connection: pending.id,
            catalog_revision: revision,
            tools: vec![GoogleToolReview {
                name: tool.name().to_owned().try_into().unwrap(),
                expected_version: None,
                approval_required: false,
            }],
            sheet_grants: Vec::new(),
        },
    )
    .await
    .unwrap();
    let activate = propose(revision + 1).await.unwrap();
    host.confirm_screened(
        owner,
        activate.id,
        account.id,
        account.authorization_revision,
        accepted,
    )
    .await
    .unwrap();
    let operation = sqlx::query_scalar(
        "SELECT version FROM workflow_mcp_operations WHERE company_id=$1 AND connection_id=$2 AND name=$3",
    ).bind(company.as_uuid()).bind(pending.id).bind(tool.name()).fetch_one(p.pool()).await.unwrap();
    (
        connection_on(p, company.as_uuid(), pending.id).await,
        operation,
    )
}

pub(in crate::adapters::persistence::workflow) async fn prepare(
    original: &Fixture,
    vault: &PostgresVault,
    account: &ConnectedAccount,
    app: AppId,
) -> Proof {
    let setup = Box::pin(configured_setup(original, vault, account, app)).await;
    let claim = if setup.connection.endpoint.as_str()
        == crate::application::integrations::manifests::GMAIL_MCP_ENDPOINT
    {
        let scope = admitted_with(
            &setup,
            "mcp-renewal",
            json!({"query":"from:fixture@example.test"}),
            None,
        )
        .await;
        claim(&setup.fixture.persistence, scope).await
    } else if setup.connection.endpoint.as_str()
        == crate::application::integrations::manifests::CALENDAR_MCP_ENDPOINT
    {
        let scope = admitted_with(
            &setup,
            "calendar-mcp-renewal",
            json!({
                "arguments":{"startTime":"2027-01-12T09:00:00","endTime":"2027-01-12T12:00:00",
                    "timeZone":"Europe/Berlin","pageSize":10}
            }),
            None,
        )
        .await;
        claim(&setup.fixture.persistence, scope).await
    } else {
        claimed(&setup).await
    };
    prepare_claim(&setup, &claim).await
}

pub(in crate::adapters::persistence::workflow::tests) async fn search_setup(
    fixture: &Fixture,
    vault: &PostgresVault,
    account: &ConnectedAccount,
    app: AppId,
) -> McpSetup {
    configured_setup_for(fixture, vault, account, app, FixtureTool::SearchThreads).await
}

pub(in crate::adapters::persistence::workflow::tests) async fn prepare_search(
    setup: &McpSetup,
    key: &str,
    query: &str,
) -> Proof {
    let scope = admitted_with(setup, key, json!({"query":query}), None).await;
    let claimed = claim(&setup.fixture.persistence, scope).await;
    prepare_claim(setup, &claimed).await
}

async fn prepare_claim(setup: &McpSetup, claim: &ClaimedWorkflow) -> Proof {
    let p = &setup.fixture.persistence;
    let request = p.mcp_step_request(claim, &kind()).await.unwrap();
    let intent = ActionService::new(p.clone())
        .prepare_step(request)
        .await
        .unwrap();
    let request = ActionDispatchRequest {
        subject: intent.approval_subject(),
        fence: claim.fence,
        lease: lease(),
    };
    let (invocation, context) = p
        .prepare_integration_invocation(
            request.clone(),
            DispatchId::new(Uuid::new_v4()),
            chrono::Utc::now() + chrono::Duration::seconds(20),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(setup.server.calls(), 0);
    Proof {
        invocation,
        context,
        request,
    }
}

fn tool_slot(name: &str) -> &'static str {
    if name == "list_events" {
        "calendar"
    } else {
        "service"
    }
}

fn calendar_list_schema() -> Value {
    json!({"type":"object","properties":{"startTime":{"type":"string"},
        "endTime":{"type":"string"},"pageSize":{"const":10},"timeZone":{"type":"string"}},
        "required":["startTime","endTime","pageSize","timeZone"],"additionalProperties":false})
}

async fn publish_unique(
    fixture: &Fixture,
    connection: Uuid,
    definition: Value,
    tool: &str,
) -> VersionId {
    let p = &fixture.persistence;
    let directory = mcp::McpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![mcp::McpPublicationSelection {
            connection,
            slot: ResourceName::parse(tool_slot(tool)).unwrap(),
            tool: TypeName::parse(tool).unwrap(),
        }],
    };
    let service = DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let mut draft = fixture.save(None);
    draft.content.source = definition.to_string();
    service.save(draft).await.unwrap();
    let mut command = fixture.publish();
    command.key = IdempotencyKey::parse(format!(
        "renewal-mcp-{}",
        fixture.target.workflow.as_uuid().simple()
    ))
    .unwrap();
    service.publish(command.clone()).await.unwrap();
    command.version
}

#[path = "mcp_gateway_tests.rs"]
mod gateway_tests;

pub(in crate::adapters::persistence::workflow::tests) use gateway_tests::execution_support::UnreachableProvider;
