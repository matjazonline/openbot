//! A local Streamable HTTP MCP server that records every request, plus the real
//! publish → bind → admit → claim path for `mcp.call`.
use super::*;
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::entities::mcp::McpToolName;
use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Notify;

pub(in crate::adapters::persistence::workflow) const TOKEN: &str = "fixture-mcp-secret";
pub(in crate::adapters::persistence::workflow) const TOOL: &str = "lookup_customer";

pub(super) fn input_schema() -> Value {
    json!({"type":"object","properties":{"customer_id":{"type":"string","maxLength":64}},"required":["customer_id"],"additionalProperties":false})
}
pub(super) fn output_schema() -> Value {
    json!({"type":"object","properties":{"name":{"type":"string"},"tier":{"type":"integer"}},"required":["name"],"additionalProperties":false})
}
pub(super) fn listed_tools() -> Value {
    json!([{"name":TOOL,"description":"Find a customer","inputSchema":input_schema(),"outputSchema":output_schema(),"annotations":{"readOnlyHint":true,"idempotentHint":true}}])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Call {
    Json,
    Sse,
    ToolError,
    Link,
    BadStructured,
    Oversize,
    Echo,
    Hang,
    Fail,
    Expired,
}

#[derive(Default)]
struct AppliedWrites {
    results: std::collections::HashMap<String, Value>,
    unkeyed: usize,
}

impl AppliedWrites {
    fn apply(&mut self, key: Option<String>, result: Value) -> Value {
        if let Some(key) = key {
            self.results.entry(key).or_insert(result).clone()
        } else {
            self.unkeyed += 1;
            result
        }
    }

    fn count(&self) -> usize {
        self.results.len() + self.unkeyed
    }
}

pub(super) struct ServerState {
    applied_writes: Mutex<Option<AppliedWrites>>,
    base: Mutex<String>,
    log: Mutex<Vec<String>>,
    auth: Mutex<Vec<String>>,
    arguments: Mutex<Vec<Value>>,
    idempotency_keys: Mutex<Vec<Option<String>>>,
    names: Mutex<Vec<String>>,
    tools: Mutex<Value>,
    result: Mutex<Option<Value>>,
    tool_results: Mutex<std::collections::HashMap<McpToolName, Value>>,
    tool_scripts: Mutex<std::collections::HashMap<McpToolName, std::collections::VecDeque<Value>>>,
    tool_modes: Mutex<std::collections::HashMap<McpToolName, Call>>,
    tool_mode_scripts:
        Mutex<std::collections::HashMap<McpToolName, std::collections::VecDeque<Call>>>,
    call: Mutex<Call>,
    fail_initialize: AtomicBool,
    refusals: Mutex<std::collections::BTreeMap<&'static str, StatusCode>>,
    hang_list: AtomicBool,
    pub(super) arrived: Notify,
    pub(super) release: Notify,
}
pub(crate) struct McpServer {
    pub(crate) url: String,
    pub(super) state: Arc<ServerState>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for McpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl McpServer {
    pub(super) fn log(&self) -> Vec<String> {
        self.state.log.lock().unwrap().clone()
    }
    pub(crate) fn count(&self, entry: &str) -> usize {
        self.log().iter().filter(|line| *line == entry).count()
    }
    pub(crate) fn calls(&self) -> usize {
        self.count("POST tools/call")
    }
    pub(crate) fn arguments(&self) -> Vec<Value> {
        self.state.arguments.lock().unwrap().clone()
    }
    /// The `_meta` idempotency key of each `tools/call`, in arrival order.
    pub(crate) fn idempotency_keys(&self) -> Vec<Option<String>> {
        self.state.idempotency_keys.lock().unwrap().clone()
    }
    pub(in crate::adapters::persistence::workflow::tests) fn deduplicate_writes(&self) {
        *self.state.applied_writes.lock().unwrap() = Some(AppliedWrites::default());
    }
    pub(in crate::adapters::persistence::workflow::tests) fn applied_effects(&self) -> usize {
        self.state
            .applied_writes
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .count()
    }
    pub(super) fn call_names(&self) -> Vec<String> {
        self.state.names.lock().unwrap().clone()
    }
    pub(crate) fn auth(&self) -> Vec<String> {
        self.state.auth.lock().unwrap().clone()
    }
    pub(super) fn set_call(&self, call: Call) {
        *self.state.call.lock().unwrap() = call;
    }
    pub(crate) fn release_call(&self) {
        self.state.release.notify_one();
    }
    pub(crate) fn set_tools(&self, tools: Value) {
        *self.state.tools.lock().unwrap() = tools;
    }
    pub(crate) fn set_result(&self, result: Value) {
        *self.state.result.lock().unwrap() = Some(result);
    }
    pub(super) fn set_tool_result(&self, tool: McpToolName, result: Value) {
        self.state.tool_results.lock().unwrap().insert(tool, result);
    }
    pub(super) fn script_tool(&self, tool: McpToolName, results: Vec<Value>) {
        assert!(results.len() <= 16, "bounded fixture responses");
        self.state
            .tool_scripts
            .lock()
            .unwrap()
            .insert(tool, results.into());
    }
    pub(super) fn tool_mode(&self, tool: McpToolName, mode: Call) {
        self.state.tool_modes.lock().unwrap().insert(tool, mode);
    }
    pub(super) fn script_modes(&self, tool: McpToolName, modes: Vec<Call>) {
        assert!(modes.len() <= 16, "bounded fixture modes");
        self.state
            .tool_mode_scripts
            .lock()
            .unwrap()
            .insert(tool, modes.into());
    }
    pub(super) fn fail_initialize(&self, fail: bool) {
        self.state.fail_initialize.store(fail, Ordering::SeqCst);
    }
    pub(super) fn refuse(&self, method: &'static str, status: StatusCode) {
        self.state.refusals.lock().unwrap().insert(method, status);
    }
    pub(super) fn hang_list(&self, hang: bool) {
        self.state.hang_list.store(hang, Ordering::SeqCst);
    }
    /// Waits (bounded) until the log contains `entry`.
    pub(super) async fn observed(&self, entry: &str) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.count(entry) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{entry} not observed: {:?}", self.log()));
    }
}

pub(crate) async fn mcp_server(call: Call) -> McpServer {
    let state = Arc::new(ServerState {
        applied_writes: Mutex::new(None),
        base: Mutex::new(String::new()),
        log: Mutex::default(),
        auth: Mutex::default(),
        arguments: Mutex::default(),
        idempotency_keys: Mutex::default(),
        names: Mutex::default(),
        tools: Mutex::new(listed_tools()),
        result: Mutex::default(),
        tool_results: Mutex::default(),
        tool_scripts: Mutex::default(),
        tool_modes: Mutex::default(),
        tool_mode_scripts: Mutex::default(),
        call: Mutex::new(call),
        fail_initialize: AtomicBool::new(false),
        refusals: Mutex::default(),
        hang_list: AtomicBool::new(false),
        arrived: Notify::new(),
        release: Notify::new(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    *state.base.lock().unwrap() = url.clone();
    let router = Router::new()
        .route("/", post(rpc).delete(end_session))
        .route("/linked", get(linked))
        .with_state(state.clone());
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    McpServer { url, state, task }
}

fn record(state: &ServerState, entry: String) {
    state.log.lock().unwrap().push(entry);
}
async fn end_session(State(state): State<Arc<ServerState>>) -> StatusCode {
    record(&state, "DELETE".into());
    StatusCode::OK
}
async fn linked(State(state): State<Arc<ServerState>>) -> StatusCode {
    record(&state, "GET /linked".into());
    StatusCode::OK
}
async fn rpc(State(state): State<Arc<ServerState>>, headers: HeaderMap, body: Bytes) -> Response {
    let message: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let method = message["method"].as_str().unwrap_or_default().to_owned();
    record(&state, format!("POST {method}"));
    if let Some(value) = headers.get(header::AUTHORIZATION) {
        state
            .auth
            .lock()
            .unwrap()
            .push(value.to_str().unwrap_or_default().into());
    }
    let Some(id) = message.get("id").cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    if let Some(status) = state.refusals.lock().unwrap().get(method.as_str()).copied() {
        return (status, "fixture-mcp-secret remote-private-diagnostic").into_response();
    }
    let result = match method.as_str() {
        "initialize" => {
            if state.fail_initialize.load(Ordering::SeqCst) {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let mut response = Json(json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}})).into_response();
            response.headers_mut().insert(
                "mcp-session-id",
                HeaderValue::from_static("fixture-session"),
            );
            return response;
        }
        "tools/list" => {
            if state.hang_list.load(Ordering::SeqCst) {
                state.arrived.notify_one();
                state.release.notified().await;
            }
            json!({"tools": state.tools.lock().unwrap().clone()})
        }
        "tools/call" => return call(&state, id, &message).await,
        _ => json!({}),
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

async fn call(state: &ServerState, id: Value, message: &Value) -> Response {
    let name: McpToolName = message["params"]["name"]
        .as_str()
        .unwrap()
        .to_owned()
        .try_into()
        .unwrap();
    state
        .names
        .lock()
        .unwrap()
        .push(message["params"]["name"].as_str().unwrap().to_owned());
    state
        .arguments
        .lock()
        .unwrap()
        .push(message["params"]["arguments"].clone());
    let key = message["params"]["_meta"]
        [crate::application::services::mcp_client::MCP_IDEMPOTENCY_META_KEY]
        .as_str()
        .map(str::to_owned);
    state.idempotency_keys.lock().unwrap().push(key.clone());
    let structured = json!({"name":"Ada","tier":3});
    let mode = state
        .tool_mode_scripts
        .lock()
        .unwrap()
        .get_mut(&name)
        .and_then(std::collections::VecDeque::pop_front)
        .or_else(|| state.tool_modes.lock().unwrap().get(&name).copied())
        .unwrap_or_else(|| *state.call.lock().unwrap());
    let result = match mode {
        Call::Json | Call::Sse => {
            json!({"content":[{"type":"text","text":"Ada"}],"structuredContent":structured,"isError":false,"_meta":{"trace":"remote"}})
        }
        Call::ToolError => {
            json!({"content":[{"type":"text","text":"customer locked"}],"structuredContent":{"unexpected":true},"isError":true})
        }
        Call::Link => {
            let uri = format!("{}linked", state.base.lock().unwrap());
            json!({"content":[{"type":"resource_link","uri":uri,"name":"profile"}],"structuredContent":structured})
        }
        Call::BadStructured => json!({"content":[],"structuredContent":{"name":5},"isError":false}),
        Call::Oversize => {
            let block = json!({"type":"text","text":"x".repeat(15_000)});
            json!({"content":vec![block; 6],"structuredContent":structured,"isError":false})
        }
        Call::Echo => {
            json!({"content":[{"type":"text","text":format!("token {TOKEN}")}],"structuredContent":{"name":TOKEN},"isError":false})
        }
        Call::Hang => {
            json!({"content":[],"structuredContent":structured,"isError":false})
        }
        Call::Fail => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Call::Expired => return StatusCode::NOT_FOUND.into_response(),
    };
    let scripted = state
        .tool_scripts
        .lock()
        .unwrap()
        .get_mut(&name)
        .and_then(std::collections::VecDeque::pop_front);
    let result = scripted
        .or_else(|| state.tool_results.lock().unwrap().get(&name).cloned())
        .or_else(|| state.result.lock().unwrap().clone())
        .unwrap_or(result);
    let result = {
        let mut applied = state.applied_writes.lock().unwrap();
        match applied.as_mut() {
            Some(applied) if result["isError"] != Value::Bool(true) => applied.apply(key, result),
            _ => result,
        }
    };
    if mode == Call::Hang {
        state.arrived.notify_one();
        state.release.notified().await;
    }
    let body = json!({"jsonrpc":"2.0","id":id,"result":result});
    if mode == Call::Sse {
        return (
            [(header::CONTENT_TYPE, "text/event-stream")],
            format!("event: message\ndata: {body}\n\n"),
        )
            .into_response();
    }
    Json(body).into_response()
}

pub(super) fn lease() -> LeasePolicy {
    LeasePolicy::new(Duration::from_secs(30)).unwrap()
}
pub(super) fn operation(company: CompanyId) -> McpOperation {
    operation_with(company, ActionEffect::Read)
}
pub(super) fn operation_with(company: CompanyId, effect: ActionEffect) -> McpOperation {
    McpOperation {
        tool: ToolSnapshot {
            workflow: None,
            company_id: company,
            contract: registry::ToolContract {
                name: TypeName::parse(TOOL).unwrap(),
                connection: None,
                input_schema: input_schema(),
                output_schema: output_schema(),
            },
            policy: ApprovedActionPolicy {
                capability: TypeName::parse("mcp.lookup_customer").unwrap(),
                policy_revision: 1,
                effect,
                recovery: ActionRecovery::Reconcile,
            },
        },
        approval_required: false,
    }
}
fn reviewed() -> Vec<McpDiscoveredTool> {
    vec![McpDiscoveredTool {
        name: TOOL.to_string().try_into().unwrap(),
        description: "Find a customer".into(),
        input_schema: input_schema(),
        output_schema: Some(output_schema()),
    }]
}
pub(super) fn connection_write(endpoint: &str) -> McpConnectionWrite {
    McpConnectionWrite {
        slug: "customers".into(),
        endpoint: endpoint.to_string().try_into().unwrap(),
        enabled: true,
        auth: McpAuth::Bearer,
        discovered_tools: reviewed(),
        tool_grants: vec![TOOL.to_string().try_into().unwrap()],
    }
}

pub(in crate::adapters::persistence::workflow::tests) struct McpSetup {
    pub(in crate::adapters::persistence::workflow::tests) fixture: Fixture,
    pub(super) server: McpServer,
    pub(super) connection: CompanyMcpConnection,
    pub(super) operation: Uuid,
    pub(super) version: VersionId,
    pub(super) target: BindingTarget,
    pub(super) client: Arc<HttpMcpClient>,
}
impl McpSetup {
    pub(super) fn runtime(&self) -> McpRuntime {
        McpRuntime::new(
            self.fixture.persistence.clone(),
            self.client.clone(),
            lease(),
        )
    }
    pub(super) fn company(&self) -> CompanyId {
        self.fixture.target.company
    }
    pub(super) fn actor(&self) -> WorkflowActor {
        self.fixture.target.actor
    }
    pub(in crate::adapters::persistence::workflow::tests) async fn current(
        &self,
    ) -> CompanyMcpConnection {
        connection_on(
            &self.fixture.persistence,
            self.company().as_uuid(),
            self.connection.id,
        )
        .await
    }
}
/// One live connection, read the way the catalog is.
pub(super) async fn connection_on(
    p: &PostgresPersistence,
    company: Uuid,
    id: Uuid,
) -> CompanyMcpConnection {
    McpPersistence::list_mcp_connections(p, company, &p.test_all_units(company).await)
        .await
        .unwrap()
        .into_iter()
        .find(|connection| connection.id == id)
        .expect("the connection is live")
}
pub(crate) fn guarded_client(url: &str) -> Arc<HttpMcpClient> {
    Arc::new(HttpMcpClient::new(
        EndpointPolicy::new([url.to_owned()]).unwrap(),
    ))
}

pub(in crate::adapters::persistence::workflow::tests) async fn mcp_setup(call: Call) -> McpSetup {
    Box::pin(mcp_setup_with(call, ActionEffect::Read)).await
}
pub(super) async fn mcp_setup_with(call: Call, effect: ActionEffect) -> McpSetup {
    let server = mcp_server(call).await;
    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let (connection, operation) = Box::pin(configured_with(&fixture, &server.url, effect)).await;
    let version = Box::pin(published(&fixture, connection.id)).await;
    let target = Box::pin(bound(&fixture, connection.id, version)).await;
    let client = guarded_client(&server.url);
    McpSetup {
        fixture,
        server,
        connection,
        operation,
        version,
        target,
        client,
    }
}

pub(in crate::adapters::persistence::workflow) async fn configured(
    fixture: &Fixture,
    url: &str,
) -> (CompanyMcpConnection, Uuid) {
    Box::pin(configured_with(fixture, url, ActionEffect::Read)).await
}
pub(in crate::adapters::persistence::workflow) async fn configured_with(
    fixture: &Fixture,
    url: &str,
    effect: ActionEffect,
) -> (CompanyMcpConnection, Uuid) {
    configured_operation(
        fixture,
        connection_write(url),
        operation_with(fixture.target.company, effect),
    )
    .await
}

async fn configured_operation(
    fixture: &Fixture,
    write: McpConnectionWrite,
    operation: McpOperation,
) -> (CompanyMcpConnection, Uuid) {
    let p = &fixture.persistence;
    let company = fixture.target.company;
    let connection = p
        .create_mcp_connection(
            company.as_uuid(),
            p.test_root_unit(company.as_uuid()).await,
            write,
        )
        .await
        .unwrap();
    p.replace_mcp_token(
        company.as_uuid(),
        p.test_root_unit(company.as_uuid()).await,
        connection.id,
        connection.revision,
        Some(SecretString::from(TOKEN)),
    )
    .await
    .unwrap();
    let connection = connection_on(p, company.as_uuid(), connection.id).await;
    let version = p
        .register_mcp_operation(
            company,
            fixture.target.actor,
            McpOperationWrite {
                connection: connection.id,
                catalog_revision: connection.revision,
                expected_version: None,
                operation,
            },
        )
        .await
        .unwrap();
    (connection, version)
}

pub(in crate::adapters::persistence::workflow::tests) fn source() -> Value {
    json!({
        "format_version":1,
        "workflow_id":"00000000-0000-0000-0000-000000000001",
        "input_schema":{"type":"object","properties":{"customer_id":{"type":"string","maxLength":64}},"required":["customer_id"],"additionalProperties":false},
        "parameter_schema":true,
        "output_schema":true,
        "resources":[{"slot":"service","kind":"mcp"}],
        "entry":"lookup",
        "steps":{
            "lookup":{"type":"mcp.call","with":{
                "connection":{"literal":"service"},
                "tool":{"literal":TOOL},
                "arguments":{"object":{"customer_id":{"ref":"/input/customer_id"}}}
            },"routes":{"success":"result"}},
            "result":{"type":"data.map","with":{
                "value":{"default":{"ref":"/steps/lookup/output/structuredContent","value":{"literal":{"name":"none"}}}},
                "output_schema":{"literal":output_schema()}
            },"routes":{"success":"$end"}}
        },
        "limits":{"max_steps":10,"max_context_bytes":65536}
    })
}

pub(super) fn published(
    fixture: &Fixture,
    connection: Uuid,
) -> impl std::future::Future<Output = VersionId> {
    published_source(fixture, connection, source())
}

pub(super) async fn published_source(
    fixture: &Fixture,
    connection: Uuid,
    source: Value,
) -> VersionId {
    let p = &fixture.persistence;
    let directory = mcp::McpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![mcp::McpPublicationSelection {
            connection,
            slot: ResourceName::parse("service").unwrap(),
            tool: TypeName::parse(TOOL).unwrap(),
        }],
    };
    let definitions =
        DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let mut draft = fixture.save(None);
    draft.content.source = source.to_string();
    definitions.save(draft).await.unwrap();
    let publication = fixture.publish();
    definitions.publish(publication.clone()).await.unwrap();
    publication.version
}

pub(super) async fn bound(
    fixture: &Fixture,
    connection: Uuid,
    version: VersionId,
) -> BindingTarget {
    bound_slot(fixture, connection, version, "service").await
}

pub(super) async fn bound_slot(
    fixture: &Fixture,
    connection: Uuid,
    version: VersionId,
    slot: &str,
) -> BindingTarget {
    let p = &fixture.persistence;
    let target = BindingTarget {
        company: fixture.target.company,
        actor: fixture.target.actor,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    let bindings = BindingService::new(Preflight, p.clone(), p.clone(), p.clone());
    let state = bindings
        .configure(ConfigureBinding {
            escalation: None,
            target,
            expected: None,
            association: RelatedAssociation::Company,
            version,
            params: json!({}),
            resources: BTreeMap::from([(
                ResourceName::parse(slot).unwrap(),
                RuntimeResourceId::new(connection),
            )]),
            run_as: None,
            message_trigger: None,
        })
        .await
        .unwrap();
    bindings
        .activate(SetBindingActivity {
            target,
            expected: state.revision,
        })
        .await
        .unwrap();
    target
}

/// Admits one run and returns the activation scope of its first (mcp.call) job.
pub(super) async fn admitted(setup: &McpSetup, key: &str) -> ActivationRequest {
    admitted_with(setup, key, json!({"customer_id":"c-42"}), None).await
}
/// A manual start, as the run page's start and rerun controls admit one.
pub(super) async fn admitted_with(
    setup: &McpSetup,
    key: &str,
    input: Value,
    rerun_of: Option<RunId>,
) -> ActivationRequest {
    let p = &setup.fixture.persistence;
    let company = setup.company();
    let evidence = p
        .google_binding_evidence(company, setup.actor(), setup.target.binding)
        .await
        .unwrap();
    let mut revision = None;
    let selection = evidence.map(|evidence| {
        use crate::application::workflow::google_selection::GoogleSelection;
        use crate::domain::integrations::AppPolicyDigest;
        revision = BindingRevision::new(evidence.revision);
        let accepted_policy_digest =
            AppPolicyDigest::parse(evidence.screening_policy_digest).unwrap();
        if evidence
            .operations
            .iter()
            .any(|operation| operation == "search_threads")
        {
            GoogleSelection::Search {
                accepted_policy_digest,
                binding_digest: evidence.digest,
            }
        } else {
            GoogleSelection::Direct {
                accepted_policy_digest,
                binding_digest: evidence.digest,
            }
        }
    });
    let admission = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight)
        .admit(AdmitWorkflowRequest {
            selection,
            history_session: None,
            company_id: company,
            actor: setup.actor(),
            association: RelatedAssociation::Company,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: setup.target.binding,
            idempotency_key: IdempotencyKey::parse(key).unwrap(),
            input,
            rerun_of,
            delivery_policy: crate::application::workflow::DeliveryPolicy::Deliver,
            expected_binding_revision: revision,
            admission_claim: None,
        })
        .await
        .unwrap();
    let AdmissionResult::Created(run) = admission else {
        panic!("{admission:?}")
    };
    job_scope(p, company, run, "lookup").await
}
pub(in crate::adapters::persistence::workflow::tests) async fn job_scope(
    p: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    step: &str,
) -> ActivationRequest {
    let (execution, job): (Uuid, Uuid) = sqlx::query_as("SELECT execution.id,job.id FROM workflow_executions AS execution JOIN background_tasks AS job ON job.workflow_execution_id=execution.id WHERE execution.run_id=$1 AND execution.step_id=$2")
        .bind(run.as_uuid()).bind(step).fetch_one(p.pool()).await.unwrap();
    ActivationRequest {
        company,
        run,
        execution: ExecutionId::new(execution),
        job: WorkflowJobId(job),
    }
}
pub(super) async fn claim(p: &PostgresPersistence, scope: ActivationRequest) -> ClaimedWorkflow {
    p.claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .unwrap()
}
pub(super) async fn claimed(setup: &McpSetup) -> ClaimedWorkflow {
    let scope = admitted(setup, "mcp-run").await;
    claim(&setup.fixture.persistence, scope).await
}
pub(in crate::adapters::persistence::workflow::tests) async fn integration_claim(
    setup: &McpSetup,
) -> ClaimedWorkflow {
    let scope = Box::pin(admitted(setup, "mcp-run")).await;
    let p = &setup.fixture.persistence;
    let claim = p
        .claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap();
    if let Some(claim) = claim {
        return claim;
    }
    let state:Value=sqlx::query_scalar("SELECT jsonb_build_object('run',run.state,'job',job.status,'failures',job.retry_count,'ordinal',job.attempt_ordinal,'error',COALESCE(to_jsonb(job)->'last_error',to_jsonb(job)->'error',to_jsonb(job)->'last_error_message'),'activated',execution.activated_at,'events',(SELECT jsonb_agg(event_kind) FROM workflow_run_events WHERE run_id=run.id)) FROM workflow_runs AS run JOIN workflow_executions AS execution ON execution.run_id=run.id JOIN background_tasks AS job ON job.workflow_execution_id=execution.id WHERE run.id=$1")
        .bind(scope.run.as_uuid()).fetch_one(p.pool()).await.unwrap();
    panic!("integration claim missing: {state}");
}
/// Makes a retried job due now (the test does not wait out the backoff) and claims it.
pub(super) async fn reclaim(p: &PostgresPersistence, scope: ActivationRequest) -> ClaimedWorkflow {
    sqlx::query("UPDATE background_tasks SET run_at=clock_timestamp() WHERE id=$1")
        .bind(scope.job.0)
        .execute(p.pool())
        .await
        .unwrap();
    claim(p, scope).await
}
pub(super) fn kind() -> WorkflowStepKind {
    WorkflowStepKind("mcp.call".into())
}
pub(super) fn tool_call(model: &str) -> McpToolCall {
    McpToolCall {
        target: crate::application::workflow::mcp::McpToolTarget::Workflow {
            slot: ResourceName::parse("service").unwrap(),
        },
        tool: TypeName::parse(TOOL).unwrap(),
        arguments: json!({"customer_id":"c-42"}),
        call: ModelToolCallId::parse(model).unwrap(),
    }
}

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub(super) struct ActionCounts {
    pub(super) dispatches: i64,
    pub(super) entries: i64,
    pub(super) receipts: i64,
}
pub(super) async fn action_counts(p: &PostgresPersistence) -> ActionCounts {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_action_dispatches) AS dispatches,
                (SELECT count(*) FROM workflow_action_remote_entries) AS entries,
                (SELECT count(*) FROM workflow_action_receipts) AS receipts",
    )
    .fetch_one(p.pool())
    .await
    .unwrap()
}
pub(super) fn counts(dispatches: i64, entries: i64, receipts: i64) -> ActionCounts {
    ActionCounts {
        dispatches,
        entries,
        receipts,
    }
}

#[path = "mcp_renewal_support.rs"]
pub(in crate::adapters::persistence::workflow) mod renewal;
