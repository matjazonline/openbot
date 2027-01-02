//! Phase 02 DB-backed focused checks (`blueprint_carried_operations_`,
//! `blueprint_binding_resources_`): publish-time HTTP/MCP operation selections,
//! normalized selection persistence (`ON DELETE SET NULL`), runtime slot bindings,
//! multi-desk slot reuse against real local HTTP & MCP test servers, export round-trip,
//! slug rename, soft-deleted MCP omission, and competing connection move races.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::blueprint_apply::{apply_as, blueprints, operations, planned_apply, team};
use super::blueprint_carried::indented;
use super::blueprint_export::export as export_yaml;
use super::*;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::workflow::http::{
    HttpPublicationDirectory, HttpPublicationSelection,
};
use crate::adapters::persistence::workflow::mcp::McpPublicationSelection;
use crate::adapters::persistence::workflow::native_mcp_remote_fixture::{
    Call as McpCall, guarded_client as mcp_guarded_client, mcp_server,
};
use crate::adapters::persistence::workflow::tool_publication::ToolPublicationDirectory;
use crate::adapters::workflow_http::{HttpDestinationPolicy, HttpRuntime};
use crate::adapters::workflow_mcp::McpRuntime;
use crate::adapters::workflow_source::WorkflowSourceDecoder;
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::blueprint::document::{GrantSource, Omission};
use crate::application::blueprint::operation::RefusalCode;
use crate::application::blueprint::{Encoding, parse::parse};
use crate::application::ports::blueprint::ApplyRefusal;
use crate::application::use_cases::agent::SpamScanning;
use crate::application::use_cases::mcp::{
    McpConnectionWrite, McpCredentialPersistence, McpPersistence,
};
use crate::application::workflow::activation::{ActivationRequest, WorkflowJobId};
use crate::application::workflow::http::{
    HttpConnection, HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin,
};
use crate::application::workflow::lease::{LeasePolicy, WorkflowWorkerId};
use crate::application::workflow::lifecycle::{
    DefinitionService, DefinitionTarget, DraftContent, PublishDraft, SaveDraft,
};
use crate::application::workflow::mcp::{McpOperation, McpOperationWrite, McpOperations};
use crate::application::workflow::polling::{PollCandidate, PollPolicy, PollWork};
use crate::application::workflow::publication::ToolSnapshot;
use crate::application::workflow::registry::ToolContract;
use crate::application::workflow::worker::{WorkflowHandler, WorkflowWorker};
use crate::application::workflow::{
    AdmissionResult, AdmitWorkflowRequest, IdempotencyKey, LifecycleAuthorizer, RelatedAssociation,
    WorkflowService,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::{
    CompanyId, DraftRevision, ExecutionId, ResourceName, RunId, TriggerId, TriggerRef,
    TriggerSource, TypeName, VersionId, WorkflowBindingId, WorkflowId,
};
use crate::entities::mcp::{CompanyMcpConnection, McpAuth, McpDiscoveredTool};
use crate::entities::value_objects::HttpConnectionSlug;

const MCP_TOOL: &str = "lookup_customer";

fn with_cipher(f: &mut Departments) {
    f.persistence = PostgresPersistence::with_credential_cipher(
        f.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
}

fn lease() -> LeasePolicy {
    LeasePolicy::new(Duration::from_secs(30)).unwrap()
}

struct RecordingHttpServer {
    origin: String,
    hits: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for RecordingHttpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_http_server(body: &'static str) -> RecordingHttpServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            let mut buf = vec![0u8; 8192];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    RecordingHttpServer { origin, hits, task }
}

fn http_request_op(company: CompanyId) -> HttpOperation {
    HttpOperation {
        tool: ToolSnapshot {
            workflow: None,
            company_id: company,
            contract: ToolContract {
                name: TypeName::parse("http.request").unwrap(),
                connection: None,
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "method": {"type": "string"},
                        "path": {"type": "string"},
                        "headers": {"type": "object"},
                        "body": true
                    },
                    "required": ["method", "path"],
                    "additionalProperties": false
                }),
                output_schema: crate::application::workflow::registry::http_result_schema(json!(
                    true
                )),
            },
            policy: ApprovedActionPolicy {
                capability: TypeName::parse("http.request").unwrap(),
                policy_revision: 1,
                effect: ActionEffect::Write,
                recovery: ActionRecovery::Reconcile,
            },
        },
        approval_required: false,
    }
}

async fn setup_http_connection(
    f: &Departments,
    unit: DepartmentId,
    slug: &str,
    origin: &str,
) -> HttpConnection {
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let conn = f
        .persistence
        .create_http(
            company,
            actor,
            Some(unit),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::from(slug),
                origin: HttpOrigin::parse(origin).unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let conn = f
        .persistence
        .replace_http_secret(
            company,
            actor,
            conn.id,
            conn.revision,
            Some(SecretString::from("test-bearer-token")),
        )
        .await
        .unwrap();
    f.persistence
        .register_http_operation(
            company,
            actor,
            conn.id,
            conn.revision,
            http_request_op(company),
        )
        .await
        .unwrap()
}

fn mcp_input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"customer_id": {"type": "string", "maxLength": 64}},
        "required": ["customer_id"],
        "additionalProperties": false
    })
}

fn mcp_output_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"name": {"type": "string"}, "tier": {"type": "integer"}},
        "required": ["name"],
        "additionalProperties": false
    })
}

async fn setup_mcp_connection(
    f: &Departments,
    unit: DepartmentId,
    slug: &str,
    endpoint: &str,
) -> CompanyMcpConnection {
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let discovered = McpDiscoveredTool {
        name: MCP_TOOL.to_string().try_into().unwrap(),
        description: "Find a customer".into(),
        input_schema: mcp_input_schema(),
        output_schema: Some(mcp_output_schema()),
    };
    let conn = f
        .persistence
        .create_mcp_connection(
            f.company,
            unit.as_uuid(),
            McpConnectionWrite {
                slug: slug.into(),
                endpoint: endpoint.to_string().try_into().unwrap(),
                enabled: true,
                auth: McpAuth::Bearer,
                discovered_tools: vec![discovered.clone()],
                tool_grants: vec![MCP_TOOL.to_string().try_into().unwrap()],
            },
        )
        .await
        .unwrap();
    let rev = f
        .persistence
        .replace_mcp_token(
            f.company,
            unit.as_uuid(),
            conn.id,
            conn.revision,
            Some(SecretString::from("fixture-mcp-secret")),
        )
        .await
        .unwrap();
    let op = McpOperation::review(company, &discovered, ActionEffect::Read, false, 1).unwrap();
    f.persistence
        .register_mcp_operation(
            company,
            actor,
            McpOperationWrite {
                connection: conn.id,
                catalog_revision: rev,
                expected_version: None,
                operation: op,
            },
        )
        .await
        .unwrap();
    f.persistence
        .list_mcp_connections(f.company, &[unit.as_uuid()])
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == conn.id)
        .unwrap()
}

fn slotted_http_procedure(workflow: Uuid, slot: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: {workflow}
input_schema:
  type: object
  properties:
    message: {{type: string}}
    source_message: {{type: string, maxLength: 128}}
    subject: {{type: string, maxLength: 998}}
    sender: {{type: string, maxLength: 320}}
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: {{type: object}}
resources:
  - slot: {slot}
    kind: http
entry: call
steps:
  call:
    type: http.request
    with:
      connection: {{literal: {slot}}}
      method: {{literal: POST}}
      path: {{literal: /charge}}
      body: {{literal: {{ok: true}}}}
    routes: {{success: $end}}
limits: {{max_steps: 10, max_context_bytes: 65536}}
"#
    )
}

fn slotted_mcp_procedure(workflow: Uuid, slot: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: {workflow}
input_schema:
  type: object
  properties:
    message: {{type: string}}
    source_message: {{type: string, maxLength: 128}}
    subject: {{type: string, maxLength: 998}}
    sender: {{type: string, maxLength: 320}}
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: {{type: object}}
resources:
  - slot: {slot}
    kind: mcp
entry: lookup
steps:
  lookup:
    type: mcp.call
    with:
      connection: {{literal: {slot}}}
      tool: {{literal: {MCP_TOOL}}}
      arguments: {{literal: {{customer_id: cust-1}}}}
    routes: {{success: $end}}
limits: {{max_steps: 10, max_context_bytes: 65536}}
"#
    )
}

fn combined_http_mcp_procedure(workflow: Uuid) -> String {
    format!(
        r#"format_version: 1
workflow_id: {workflow}
input_schema:
  type: object
  properties:
    message: {{type: string}}
    source_message: {{type: string, maxLength: 128}}
    subject: {{type: string, maxLength: 998}}
    sender: {{type: string, maxLength: 320}}
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: {{type: object}}
resources:
  - slot: billing
    kind: http
  - slot: crm
    kind: mcp
entry: lookup
steps:
  lookup:
    type: mcp.call
    with:
      connection: {{literal: crm}}
      tool: {{literal: {MCP_TOOL}}}
      arguments: {{literal: {{customer_id: cust-1}}}}
    routes: {{success: charge}}
  charge:
    type: http.request
    with:
      connection: {{literal: billing}}
      method: {{literal: POST}}
      path: {{literal: /charge}}
      body: {{literal: {{ok: true}}}}
    routes: {{success: $end}}
limits: {{max_steps: 10, max_context_bytes: 65536}}
"#
    )
}

async fn desk_binding_and_channel(f: &Departments, slug: &str) -> (Uuid, Uuid) {
    sqlx::query_as(
        "SELECT binding.id, binding.channel_id \
         FROM workflow_bindings AS binding \
         JOIN addresses AS address \
           ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
          AND address.target_kind = 'desk' \
         WHERE binding.company_id = $1 AND address.slug = $2",
    )
    .bind(f.company)
    .bind(slug)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

async fn admit_and_run<H: WorkflowHandler + Sync>(
    f: &Departments,
    handler: &H,
    desk_slug: &str,
    step: &str,
    input: Value,
    key: &str,
) {
    let (binding, channel) = desk_binding_and_channel(f, desk_slug).await;
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let p = &f.persistence;
    let admission = WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
    )
    .admit(AdmitWorkflowRequest {
        selection: None,
        history_session: None,
        company_id: company,
        actor,
        association: RelatedAssociation::Channel(
            crate::application::workflow::RelatedChannelId::new(channel),
        ),
        trigger: TriggerRef::new(
            company,
            TriggerId::new(Uuid::new_v4()),
            TriggerSource::Manual,
        )
        .unwrap(),
        correlation_id: CorrelationId::new(),
        binding_id: WorkflowBindingId::new(binding),
        idempotency_key: IdempotencyKey::parse(key).unwrap(),
        input,
        rerun_of: None,
        delivery_policy: crate::application::workflow::DeliveryPolicy::Deliver,
        expected_binding_revision: None,
        admission_claim: None,
    })
    .await
    .unwrap();
    let AdmissionResult::Created(run) = admission else {
        panic!("expected Created, got {admission:?}");
    };
    let (execution, job): (Uuid, Uuid) = sqlx::query_as(
        "SELECT execution.id, job.id \
         FROM workflow_executions AS execution \
         JOIN background_tasks AS job ON job.workflow_execution_id = execution.id \
         WHERE execution.run_id = $1 AND execution.step_id = $2",
    )
    .bind(run.as_uuid())
    .bind(step)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let scope = ActivationRequest {
        company,
        run: RunId::new(run.as_uuid()),
        execution: ExecutionId::new(execution),
        job: WorkflowJobId(job),
    };
    let worker = WorkflowWorker {
        port: p,
        handler,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: lease(),
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = tokio_util::sync::CancellationToken::new();
    worker
        .process(
            PollCandidate {
                scope,
                work: PollWork::Job,
            },
            &shutdown,
        )
        .await
        .unwrap();
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(f.company)
            .bind(run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(state, "succeeded", "run on desk `{desk_slug}` must succeed");
}

/// 02B-1: Carried HTTP and MCP procedures compile, publish, and execute real `http.request` and
/// `mcp.call` steps against local test servers; unchanged re-plan yields 0 operations.
#[tokio::test]
async fn blueprint_carried_operations_compile_publish_execute_http_and_mcp() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (_, unit) = team(&f).await;

    let http_srv = start_http_server(r#"{"charged":"eu"}"#).await;
    let mcp_srv = mcp_server(McpCall::Json).await;
    setup_http_connection(&f, unit, "stripe-eu", &http_srv.origin).await;
    setup_mcp_connection(&f, unit, "hubspot", &mcp_srv.url).await;

    let http_proc_id = Uuid::new_v4();
    let mcp_proc_id = Uuid::new_v4();
    let doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n\
         \x20   - id: {http_proc_id}\n\
         \x20     title: Charge Card\n\
         \x20     source: |\n{http_src}\
         \x20     operations:\n\
         \x20       - slot: billing\n\
         \x20         http: {{connection: stripe-eu, operation: http.request}}\n\
         \x20   - id: {mcp_proc_id}\n\
         \x20     title: Lookup Customer\n\
         \x20     source: |\n{mcp_src}\
         \x20     operations:\n\
         \x20       - slot: crm\n\
         \x20         mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n\
         \x20 desks:\n\
         \x20   - slug: billing-desk\n\
         \x20     name: Billing\n\
         \x20     bindings:\n\
         \x20       - procedure: {{id: {http_proc_id}}}\n\
         \x20         resources:\n\
         \x20           billing: {{http: stripe-eu}}\n\
         \x20   - slug: crm-desk\n\
         \x20     name: CRM\n\
         \x20     bindings:\n\
         \x20       - procedure: {{id: {mcp_proc_id}}}\n\
         \x20         resources:\n\
         \x20           crm: {{mcp: hubspot}}\n",
        http_src = indented(&slotted_http_procedure(http_proc_id, "billing"), 8),
        mcp_src = indented(&slotted_mcp_procedure(mcp_proc_id, "crm"), 8),
    );

    let preview = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, unit, doc.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    let all_callouts: Vec<String> = preview
        .operations
        .iter()
        .flat_map(|op| {
            op["callouts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
        })
        .collect();
    assert!(
        all_callouts
            .iter()
            .any(|c| c.contains("stripe-eu") && c.contains("http.request")),
        "missing HTTP operation callout: {all_callouts:?}"
    );
    assert!(
        all_callouts
            .iter()
            .any(|c| c.contains("hubspot") && c.contains(MCP_TOOL)),
        "missing MCP operation callout: {all_callouts:?}"
    );
    assert!(
        all_callouts
            .iter()
            .any(|c| c.contains("Binds resource slot `billing`")),
        "missing billing slot callout: {all_callouts:?}"
    );

    let applied = planned_apply(&f, f.owner, unit, &doc, "carried-ops-1")
        .await
        .unwrap()
        .unwrap();
    assert!(!applied.operations.is_empty());

    // Unchanged re-plan yields 0 operations.
    assert_eq!(operations(&f, unit, &doc).await, 0);

    // Real HTTP execution against local HTTP test server.
    let http_rt = HttpRuntime::new(
        f.persistence.clone(),
        HttpDestinationPolicy::new([http_srv.origin.clone()]).unwrap(),
        lease(),
    );
    admit_and_run(
        &f,
        &http_rt,
        "billing-desk",
        "call",
        json!({"message": "charge", "source_message": "m-1"}),
        "http-exec-1",
    )
    .await;
    assert_eq!(http_srv.hits.load(Ordering::SeqCst), 1);

    // Real MCP execution against local MCP test server.
    let mcp_rt = McpRuntime::new(
        f.persistence.clone(),
        mcp_guarded_client(&mcp_srv.url),
        lease(),
    );
    admit_and_run(
        &f,
        &mcp_rt,
        "crm-desk",
        "lookup",
        json!({"message": "lookup", "source_message": "m-2"}),
        "mcp-exec-1",
    )
    .await;
    assert_eq!(mcp_srv.calls(), 1);
}

/// 02B-2: Unknown slug, revoked operation, disabled/unready connection, or out-of-unit connection
/// refuses `plan` with `.operations[<i>]` field path and writes 0 rows.
#[tokio::test]
async fn blueprint_carried_operations_refusals_report_paths_and_write_nothing() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root, unit) = team(&f).await;
    let sibling = f.create("Sibling", Some(root)).await.id;
    let srv = start_http_server(r#"{"ok":true}"#).await;

    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();

    // 1. Sibling (out-of-unit) HTTP connection.
    setup_http_connection(&f, sibling, "sibling-api", &srv.origin).await;
    // 2. Disabled HTTP connection in team.
    let disabled = setup_http_connection(&f, unit, "disabled-api", &srv.origin).await;
    f.persistence
        .set_http_enabled(company, actor, disabled.id, disabled.revision, false)
        .await
        .unwrap();
    // 3. Unready (owned-bearer without secret) HTTP connection in team.
    let unready = f
        .persistence
        .create_http(
            company,
            actor,
            Some(unit),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::from("unready-api"),
                origin: HttpOrigin::parse(&srv.origin).unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    f.persistence
        .register_http_operation(
            company,
            actor,
            unready.id,
            unready.revision,
            http_request_op(company),
        )
        .await
        .unwrap();
    // 4. Revoked operation on ready connection in team.
    let revoked = setup_http_connection(&f, unit, "revoked-api", &srv.origin).await;
    f.persistence
        .revoke_http_operation(
            company,
            actor,
            revoked.id,
            revoked.revision,
            TypeName::parse("http.request").unwrap(),
        )
        .await
        .unwrap();

    let id = Uuid::new_v4();
    for slug in [
        "missing-slug",
        "sibling-api",
        "disabled-api",
        "unready-api",
        "revoked-api",
    ] {
        let doc = format!(
            "format_version: 1\nunit:\n  slug: team\n  procedures:\n\
             \x20   - id: {id}\n\
             \x20     title: Charge\n\
             \x20     source: |\n{src}\
             \x20     operations:\n\
             \x20       - slot: billing\n\
             \x20         http: {{connection: {slug}, operation: http.request}}\n",
            src = indented(&slotted_http_procedure(id, "billing"), 8),
        );
        let preview = blueprints(&f, SpamScanning::Available)
            .preview(f.owner, f.company, unit, doc.as_bytes(), Encoding::Yaml)
            .await
            .unwrap();
        assert!(
            !preview.refusals.is_empty(),
            "slug `{slug}` must refuse plan"
        );
        assert!(
            preview.refusals.iter().any(|r| {
                r.code == RefusalCode::Invalid
                    && r.path
                        .starts_with(&format!("unit.procedures[{id}].operations[0]"))
            }),
            "slug `{slug}` expected operations[0] refusal path, got: {:?}",
            preview.refusals
        );
    }

    let def_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(def_count, 0);
}

/// 02B-3: SQL `DELETE` of a captured HTTP connection sets `connection_id = NULL` while retaining
/// `company_id` & `workflow_versions`; editor publish (`DefinitionService::publish`) saves both
/// HTTP and MCP selection rows; idempotent replay writes zero additional rows; under-lock drift
/// between capture and `publish_on` returns `AppError::Conflict`.
#[tokio::test]
async fn blueprint_carried_operations_schema_delete_editor_publish_replay_and_drift() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root, _) = team(&f).await;

    let http_srv = start_http_server(r#"{"ok":true}"#).await;
    let mcp_srv = mcp_server(McpCall::Json).await;
    let http_conn = setup_http_connection(&f, root, "stripe-eu", &http_srv.origin).await;
    let mcp_conn = setup_mcp_connection(&f, root, "hubspot", &mcp_srv.url).await;

    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let workflow = WorkflowId::new(Uuid::new_v4());
    let p = &f.persistence;

    let service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        ToolPublicationDirectory {
            persistence: p.clone(),
            http: vec![HttpPublicationSelection {
                connection: http_conn.id,
                slot: Some(ResourceName::parse("billing").unwrap()),
                operation: TypeName::parse("http.request").unwrap(),
            }],
            mcp: vec![McpPublicationSelection {
                connection: mcp_conn.id,
                slot: ResourceName::parse("crm").unwrap(),
                tool: TypeName::parse(MCP_TOOL).unwrap(),
            }],
        },
    );
    let target = DefinitionTarget {
        company,
        actor,
        workflow,
    };
    service
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Combined".into(),
                description: String::new(),
                source: combined_http_mcp_procedure(workflow.as_uuid()),
            },
        })
        .await
        .unwrap();

    let version = VersionId::new(Uuid::new_v4());
    let key = IdempotencyKey::parse(format!("editor-pub:{}", version.as_uuid())).unwrap();
    let publish_req = PublishDraft {
        target,
        expected: DraftRevision::new(1).unwrap(),
        version,
        key: key.clone(),
        practice_moves: Vec::new(),
    };
    service.publish(publish_req.clone()).await.unwrap();

    // Verify both selection rows were saved.
    let http_rows: Vec<(Option<String>, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT slot_name, connection_id, operation_name FROM workflow_version_http_selections \
         WHERE company_id = $1 AND version_id = $2",
    )
    .bind(f.company)
    .bind(version.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(
        http_rows,
        vec![(
            Some("billing".to_owned()),
            Some(http_conn.id),
            "http.request".to_owned()
        )]
    );
    let mcp_rows: Vec<(String, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT slot_name, connection_id, tool_name FROM workflow_version_mcp_selections \
         WHERE company_id = $1 AND version_id = $2",
    )
    .bind(f.company)
    .bind(version.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(
        mcp_rows,
        vec![("crm".to_owned(), Some(mcp_conn.id), MCP_TOOL.to_owned())]
    );

    // Idempotent replay writes zero additional rows.
    service.publish(publish_req).await.unwrap();
    let http_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_version_http_selections WHERE company_id = $1 AND version_id = $2",
    )
    .bind(f.company)
    .bind(version.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let mcp_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_version_mcp_selections WHERE company_id = $1 AND version_id = $2",
    )
    .bind(f.company)
    .bind(version.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!((http_count, mcp_count), (1, 1));

    // Under-lock drift check: disable HTTP connection between capture and `publish_on` -> Conflict.
    let workflow2 = WorkflowId::new(Uuid::new_v4());
    let target2 = DefinitionTarget {
        company,
        actor,
        workflow: workflow2,
    };
    let drift_http = setup_http_connection(&f, root, "drift-api", &http_srv.origin).await;
    let drift_service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        HttpPublicationDirectory {
            persistence: p.clone(),
            selections: vec![HttpPublicationSelection {
                connection: drift_http.id,
                slot: Some(ResourceName::parse("billing").unwrap()),
                operation: TypeName::parse("http.request").unwrap(),
            }],
        },
    );
    drift_service
        .save(SaveDraft {
            target: target2,
            expected: None,
            content: DraftContent {
                title: "Drift".into(),
                description: String::new(),
                source: slotted_http_procedure(workflow2.as_uuid(), "billing"),
            },
        })
        .await
        .unwrap();

    struct DisableAfterCapture {
        inner: HttpPublicationDirectory,
        persistence: PostgresPersistence,
        company: CompanyId,
        actor: WorkflowActor,
        connection: Uuid,
        revision: i64,
    }
    #[async_trait::async_trait]
    impl crate::application::workflow::lifecycle::PublicationDirectory for DisableAfterCapture {
        async fn capture(
            &self,
            actor: WorkflowActor,
            draft: &crate::application::workflow::templates::CompanyWorkflowDraft,
        ) -> AppResult<crate::application::workflow::lifecycle::PublicationDependencies> {
            let captured = self.inner.capture(actor, draft).await?;
            self.persistence
                .set_http_enabled(
                    self.company,
                    self.actor,
                    self.connection,
                    self.revision,
                    false,
                )
                .await?;
            Ok(captured)
        }
    }
    let racing_service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        DisableAfterCapture {
            inner: HttpPublicationDirectory {
                persistence: p.clone(),
                selections: vec![HttpPublicationSelection {
                    connection: drift_http.id,
                    slot: Some(ResourceName::parse("billing").unwrap()),
                    operation: TypeName::parse("http.request").unwrap(),
                }],
            },
            persistence: p.clone(),
            company,
            actor,
            connection: drift_http.id,
            revision: drift_http.revision,
        },
    );
    let drift_version = VersionId::new(Uuid::new_v4());
    let drift_result = racing_service
        .publish(PublishDraft {
            target: target2,
            expected: DraftRevision::new(1).unwrap(),
            version: drift_version,
            key: IdempotencyKey::parse(format!("drift:{}", drift_version.as_uuid())).unwrap(),
            practice_moves: Vec::new(),
        })
        .await;
    assert!(
        matches!(
            drift_result,
            Err(
                crate::application::workflow::lifecycle::LifecycleError::Application(
                    AppError::Conflict(_)
                )
            )
        ),
        "expected Conflict on post-capture disable drift"
    );
    let drift_versions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_versions WHERE company_id = $1 AND workflow_id = $2",
    )
    .bind(f.company)
    .bind(workflow2.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(drift_versions, 0);

    // Direct SQL DELETE of the captured HTTP connection succeeds and sets connection_id = NULL,
    // retaining company_id and workflow_versions.
    sqlx::query("DELETE FROM workflow_http_connections WHERE company_id = $1 AND id = $2")
        .bind(f.company)
        .bind(http_conn.id)
        .execute(f.pool())
        .await
        .unwrap();
    let after_delete: (Uuid, Option<Uuid>, String) = sqlx::query_as(
        "SELECT company_id, connection_id, operation_name FROM workflow_version_http_selections \
         WHERE company_id = $1 AND version_id = $2",
    )
    .bind(f.company)
    .bind(version.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(after_delete, (f.company, None, "http.request".to_owned()));
    let version_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_versions WHERE company_id = $1 AND id = $2)",
    )
    .bind(f.company)
    .bind(version.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(version_exists);
}

/// 02C-1 & 02C-2: One carried procedure bound to two desks (`billing-eu` -> `stripe-eu`,
/// `billing-us` -> `stripe-us`) executes against respective servers with 0 cross hits;
/// re-pointing updates cleanly; kind mismatch / missing slot / extra slot / out-of-unit refused.
#[tokio::test]
async fn blueprint_binding_resources_multi_desk_reuse_repoint_and_refusals() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root, unit) = team(&f).await;
    let sibling = f.create("Sibling", Some(root)).await.id;

    let eu_srv = start_http_server(r#"{"region":"eu"}"#).await;
    let us_srv = start_http_server(r#"{"region":"us"}"#).await;
    let mcp_srv = mcp_server(McpCall::Json).await;

    setup_http_connection(&f, unit, "stripe-eu", &eu_srv.origin).await;
    setup_http_connection(&f, unit, "stripe-us", &us_srv.origin).await;
    setup_http_connection(&f, sibling, "sibling-stripe", &eu_srv.origin).await;
    setup_mcp_connection(&f, unit, "hubspot", &mcp_srv.url).await;

    let proc_id = Uuid::new_v4();
    let proc_yaml = indented(&slotted_http_procedure(proc_id, "billing"), 8);
    let make_doc = |eu_conn: &str, us_conn: &str| {
        format!(
            "format_version: 1\nunit:\n  slug: team\n  procedures:\n\
             \x20   - id: {proc_id}\n\
             \x20     title: Charge Billing\n\
             \x20     source: |\n{proc_yaml}\
             \x20     operations:\n\
             \x20       - slot: billing\n\
             \x20         http: {{connection: stripe-eu, operation: http.request}}\n\
             \x20 desks:\n\
             \x20   - slug: billing-eu\n\
             \x20     name: Billing EU\n\
             \x20     bindings:\n\
             \x20       - procedure: {{id: {proc_id}}}\n\
             \x20         resources:\n\
             \x20           billing: {{http: {eu_conn}}}\n\
             \x20   - slug: billing-us\n\
             \x20     name: Billing US\n\
             \x20     bindings:\n\
             \x20       - procedure: {{id: {proc_id}}}\n\
             \x20         resources:\n\
             \x20           billing: {{http: {us_conn}}}\n"
        )
    };

    let initial = make_doc("stripe-eu", "stripe-us");
    planned_apply(&f, f.owner, unit, &initial, "multi-desk-1")
        .await
        .unwrap()
        .unwrap();

    let http_rt = HttpRuntime::new(
        f.persistence.clone(),
        HttpDestinationPolicy::new([eu_srv.origin.clone(), us_srv.origin.clone()]).unwrap(),
        lease(),
    );
    admit_and_run(
        &f,
        &http_rt,
        "billing-eu",
        "call",
        json!({"message": "eu", "source_message": "m-eu"}),
        "run-eu-1",
    )
    .await;
    assert_eq!(eu_srv.hits.load(Ordering::SeqCst), 1);
    assert_eq!(us_srv.hits.load(Ordering::SeqCst), 0);

    admit_and_run(
        &f,
        &http_rt,
        "billing-us",
        "call",
        json!({"message": "us", "source_message": "m-us"}),
        "run-us-1",
    )
    .await;
    assert_eq!(eu_srv.hits.load(Ordering::SeqCst), 1);
    assert_eq!(us_srv.hits.load(Ordering::SeqCst), 1);

    // Re-point billing-eu -> stripe-us cleanly via blueprint update.
    let repointed = make_doc("stripe-us", "stripe-us");
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            unit,
            repointed.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(preview.operations.len(), 1);
    assert_eq!(preview.operations[0]["op"], "update_binding");
    planned_apply(&f, f.owner, unit, &repointed, "multi-desk-repoint")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(operations(&f, unit, &repointed).await, 0);

    admit_and_run(
        &f,
        &http_rt,
        "billing-eu",
        "call",
        json!({"message": "eu2", "source_message": "m-eu2"}),
        "run-eu-2",
    )
    .await;
    assert_eq!(eu_srv.hits.load(Ordering::SeqCst), 1);
    assert_eq!(us_srv.hits.load(Ordering::SeqCst), 2);

    // Refusals: kind mismatch, missing required slot, extra unknown slot, out-of-unit connection.
    let refusal_cases = [
        (
            "kind_mismatch",
            format!(
                "format_version: 1\nunit:\n  slug: team\n  desks:\n\
                 \x20   - slug: bad-desk\n      name: Bad\n      bindings:\n\
                 \x20       - procedure: {{id: {proc_id}}}\n\
                 \x20         resources:\n\
                 \x20           billing: {{mcp: hubspot}}\n"
            ),
            RefusalCode::Invalid,
        ),
        (
            "missing_slot",
            format!(
                "format_version: 1\nunit:\n  slug: team\n  desks:\n\
                 \x20   - slug: bad-desk\n      name: Bad\n      bindings:\n\
                 \x20       - procedure: {{id: {proc_id}}}\n"
            ),
            RefusalCode::BindingResources,
        ),
        (
            "extra_slot",
            format!(
                "format_version: 1\nunit:\n  slug: team\n  desks:\n\
                 \x20   - slug: bad-desk\n      name: Bad\n      bindings:\n\
                 \x20       - procedure: {{id: {proc_id}}}\n\
                 \x20         resources:\n\
                 \x20           billing: {{http: stripe-eu}}\n\
                 \x20           extra: {{http: stripe-us}}\n"
            ),
            RefusalCode::Invalid,
        ),
        (
            "outside_unit",
            format!(
                "format_version: 1\nunit:\n  slug: team\n  desks:\n\
                 \x20   - slug: bad-desk\n      name: Bad\n      bindings:\n\
                 \x20       - procedure: {{id: {proc_id}}}\n\
                 \x20         resources:\n\
                 \x20           billing: {{http: sibling-stripe}}\n"
            ),
            RefusalCode::Invalid,
        ),
    ];
    for (label, doc, expected_code) in refusal_cases {
        let preview = blueprints(&f, SpamScanning::Available)
            .preview(f.owner, f.company, unit, doc.as_bytes(), Encoding::Yaml)
            .await
            .unwrap();
        assert!(
            preview.refusals.iter().any(|r| r.code == expected_code),
            "case `{label}` expected {expected_code:?}, got: {:?}",
            preview.refusals
        );
    }
}

/// 02C-3: Export -> re-plan yields 0 ops before and after renaming HTTP connection slug;
/// editor-published procedure exports `operations` and re-plans to 0 ops; soft-deleted MCP
/// connection whose slug is reused by a new connection emits `Omission::ProcedureOperation` and
/// never names the new connection.
#[tokio::test]
async fn blueprint_binding_resources_export_roundtrip_slug_rename_and_soft_delete_mcp() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root, unit) = team(&f).await;

    let http_srv = start_http_server(r#"{"ok":true}"#).await;
    let mcp_srv = mcp_server(McpCall::Json).await;
    let http_conn = setup_http_connection(&f, root, "stripe-eu", &http_srv.origin).await;
    let mcp_conn = setup_mcp_connection(&f, root, "hubspot", &mcp_srv.url).await;

    // Editor-published procedure with both HTTP and MCP selections (owner creates in `root`).
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let proc_id = Uuid::new_v4();
    let workflow = WorkflowId::new(proc_id);
    let p = &f.persistence;
    let service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        ToolPublicationDirectory {
            persistence: p.clone(),
            http: vec![HttpPublicationSelection {
                connection: http_conn.id,
                slot: Some(ResourceName::parse("billing").unwrap()),
                operation: TypeName::parse("http.request").unwrap(),
            }],
            mcp: vec![McpPublicationSelection {
                connection: mcp_conn.id,
                slot: ResourceName::parse("crm").unwrap(),
                tool: TypeName::parse(MCP_TOOL).unwrap(),
            }],
        },
    );
    let target = DefinitionTarget {
        company,
        actor,
        workflow,
    };
    service
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Editor Combined".into(),
                description: String::new(),
                source: combined_http_mcp_procedure(proc_id),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    service
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(1).unwrap(),
            version,
            key: IdempotencyKey::parse(format!("editor-export:{}", version.as_uuid())).unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();

    // Bind the editor-published procedure on a desk in `team` via blueprint (`team` reaches `root`).
    let bind_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  desks:\n\
         \x20   - slug: ops-desk\n      name: Ops\n      bindings:\n\
         \x20       - procedure: {{id: {proc_id}}}\n\
         \x20         resources:\n\
         \x20           billing: {{http: stripe-eu}}\n\
         \x20           crm: {{mcp: hubspot}}\n"
    );
    planned_apply(&f, f.owner, unit, &bind_doc, "bind-editor-proc")
        .await
        .unwrap()
        .unwrap();

    // Export `root` -> includes both operations on the editor-published procedure AND resources on
    // `team`'s desk, and re-plan yields 0 ops!
    let exported1 = export_yaml(&f, f.owner, root, Encoding::Yaml)
        .await
        .unwrap();
    let yaml1 = String::from_utf8(exported1).unwrap();
    let parsed1 = parse(yaml1.as_bytes(), Encoding::Yaml).unwrap();
    let exported_proc = parsed1
        .unit
        .procedures
        .iter()
        .find(|p| p.id == proc_id)
        .expect("editor procedure exported");
    assert_eq!(exported_proc.operations.as_ref().unwrap().len(), 2);
    assert!(
        !parsed1
            .omitted
            .iter()
            .any(|o| matches!(o, Omission::BindingResources { .. })),
        "portable HTTP/MCP resources must not emit Omission::BindingResources: {:?}",
        parsed1.omitted
    );
    assert_eq!(operations(&f, root, &yaml1).await, 0);

    // Rename HTTP connection slug (`stripe-eu` -> `stripe-emea`): export projects the new slug
    // and re-plan STILL yields 0 ops!
    f.persistence
        .rename_http_slug(
            company,
            actor,
            http_conn.id,
            http_conn.revision,
            HttpConnectionSlug::from("stripe-emea"),
        )
        .await
        .unwrap();
    let exported2 = export_yaml(&f, f.owner, root, Encoding::Yaml)
        .await
        .unwrap();
    let yaml2 = String::from_utf8(exported2).unwrap();
    assert!(yaml2.contains("stripe-emea"), "{yaml2}");
    assert!(!yaml2.contains("stripe-eu"), "{yaml2}");
    assert_eq!(operations(&f, root, &yaml2).await, 0);

    // Soft-delete the MCP connection and create a brand-new MCP connection reusing `hubspot`:
    // export MUST omit the procedure and emit `Omission::ProcedureOperation`, NEVER naming the
    // new connection!
    f.persistence
        .delete_mcp_connection(f.company, root.as_uuid(), mcp_conn.id, mcp_conn.revision)
        .await
        .unwrap();
    let mcp_srv2 = mcp_server(McpCall::Json).await;
    setup_mcp_connection(&f, root, "hubspot", &mcp_srv2.url).await;

    let exported3 = export_yaml(&f, f.owner, root, Encoding::Yaml)
        .await
        .unwrap();
    let yaml3 = String::from_utf8(exported3.clone()).unwrap();
    let parsed3 = parse(&exported3, Encoding::Yaml).unwrap();
    assert!(
        !parsed3.unit.procedures.iter().any(|p| p.id == proc_id),
        "procedure with soft-deleted MCP connection must be omitted"
    );
    assert!(
        parsed3.omitted.iter().any(|o| matches!(
            o,
            Omission::ProcedureOperation { procedure, slot, operation }
                if *procedure == proc_id
                    && slot.as_ref().map(|s| s.as_str()) == Some("crm")
                    && operation.as_str() == MCP_TOOL
        )),
        "expected Omission::ProcedureOperation, got: {:?}",
        parsed3.omitted
    );
    // Mixed live (`billing`) + opaque/soft-deleted (`crm`) binding omits `resources` whole
    // (`None`), emits `Omission::BindingResources`, and re-plans cleanly with 0 refusals
    // (BIP-P02-B1-R1-F1).
    let team_spec = parsed3
        .unit
        .units
        .iter()
        .find(|child| child.slug.as_str() == "team")
        .expect("team child unit exported");
    let ops_desk = team_spec
        .desks
        .iter()
        .find(|desk| desk.slug.as_ref().is_some_and(|s| s.as_str() == "ops-desk"))
        .expect("ops-desk exported");
    let exported_binding = ops_desk
        .bindings
        .as_ref()
        .and_then(|bindings| bindings.first())
        .expect("ops-desk binding exported");
    assert_eq!(
        exported_binding.resources, None,
        "mixed live + opaque binding must omit resources whole"
    );
    assert!(
        parsed3.omitted.iter().any(
            |o| matches!(o, Omission::BindingResources { desk, .. } if desk.as_str() == "ops-desk")
        ),
        "expected Omission::BindingResources for mixed live + opaque binding: {:?}",
        parsed3.omitted
    );
    let replan3 = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, root, yaml3.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert!(
        replan3.refusals.is_empty(),
        "re-planning exported mixed-opaque binding must have zero refusals: {:?}",
        replan3.refusals
    );
    assert!(replan3.operations.is_empty(), "{:?}", replan3.operations);
}

/// 02C-2 competing race: (1) deterministic post-preview move-out-of-unit followed by apply is
/// refused atomically with zero partial writes; (2) concurrent competing claimants
/// (`tokio::sync::Barrier` + `tokio::join!`) racing `move_http` against `apply_as` complete
/// without deadlock and maintain atomic invariants (either apply loses with `(0, 0)` writes, or
/// apply wins atomically).
#[tokio::test]
async fn blueprint_binding_resources_competing_move_out_of_unit_refused_atomically() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root, unit) = team(&f).await;
    let sibling = f.create("Sibling", Some(root)).await.id;

    let srv = start_http_server(r#"{"ok":true}"#).await;
    let conn = setup_http_connection(&f, unit, "stripe-eu", &srv.origin).await;

    let proc_id = Uuid::new_v4();
    let doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n\
         \x20   - id: {proc_id}\n\
         \x20     title: Charge\n\
         \x20     source: |\n{src}\
         \x20     operations:\n\
         \x20       - slot: billing\n\
         \x20         http: {{connection: stripe-eu, operation: http.request}}\n\
         \x20 desks:\n\
         \x20   - slug: race-desk\n\
         \x20     name: Race Desk\n\
         \x20     bindings:\n\
         \x20       - procedure: {{id: {proc_id}}}\n\
         \x20         resources:\n\
         \x20           billing: {{http: stripe-eu}}\n",
        src = indented(&slotted_http_procedure(proc_id, "billing"), 8),
    );

    // Part 1: Deterministic post-preview move before apply -> refused with zero partial writes.
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, unit, doc.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    let plan_digest = preview.plan_digest.unwrap();

    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    f.persistence
        .move_http(CompanyId::new(f.company), actor, conn.id, sibling)
        .await
        .unwrap();

    let refusal = apply_as(&f, f.owner, unit, &doc, &plan_digest, "race-move-1")
        .await
        .unwrap()
        .expect_err("apply must refuse after competing move out of unit");
    assert!(
        matches!(
            refusal,
            ApplyRefusal::Refused(_) | ApplyRefusal::Stale { .. } | ApplyRefusal::Operation { .. }
        ),
        "{refusal:?}"
    );

    let counts_for = |proc_id: Uuid, desk_slug: &str| {
        let pool = f.pool().clone();
        let company = f.company;
        let desk_slug = desk_slug.to_owned();
        async move {
            let proc_count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM workflow_definitions WHERE company_id = $1 AND id = $2",
            )
            .bind(company)
            .bind(proc_id)
            .fetch_one(&pool)
            .await
            .unwrap();
            let desk_count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM addresses WHERE company_id = $1 AND slug = $2",
            )
            .bind(company)
            .bind(&desk_slug)
            .fetch_one(&pool)
            .await
            .unwrap();
            (proc_count, desk_count)
        }
    };
    assert_eq!(counts_for(proc_id, "race-desk").await, (0, 0));

    // Part 2: Concurrent competing claimants racing `move_http` and `apply_as` simultaneously
    // behind a `tokio::sync::Barrier` (BIP-P02-B1-R1-F2).
    let conn2 = setup_http_connection(&f, unit, "stripe-race", &srv.origin).await;
    let proc2_id = Uuid::new_v4();
    let doc2 = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n\
         \x20   - id: {proc2_id}\n\
         \x20     title: Charge Race\n\
         \x20     source: |\n{src}\
         \x20     operations:\n\
         \x20       - slot: billing\n\
         \x20         http: {{connection: stripe-race, operation: http.request}}\n\
         \x20 desks:\n\
         \x20   - slug: race-desk-2\n\
         \x20     name: Race Desk 2\n\
         \x20     bindings:\n\
         \x20       - procedure: {{id: {proc2_id}}}\n\
         \x20         resources:\n\
         \x20           billing: {{http: stripe-race}}\n",
        src = indented(&slotted_http_procedure(proc2_id, "billing"), 8),
    );
    let preview2 = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, unit, doc2.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert!(preview2.refusals.is_empty(), "{:?}", preview2.refusals);
    let digest2 = preview2.plan_digest.unwrap();

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let b_move = barrier.clone();
    let b_apply = barrier.clone();
    let p_move = f.persistence.clone();
    let company_id = CompanyId::new(f.company);
    let (move_res, apply_res) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(
            async {
                b_move.wait().await;
                p_move.move_http(company_id, actor, conn2.id, sibling).await
            },
            async {
                b_apply.wait().await;
                apply_as(&f, f.owner, unit, &doc2, &digest2, "race-move-concurrent").await
            }
        )
    })
    .await
    .expect("concurrent move_http and apply_as must not deadlock");

    let (proc2_count, desk2_count) = counts_for(proc2_id, "race-desk-2").await;
    let final_unit: Uuid = sqlx::query_scalar(
        "SELECT unit_id FROM workflow_http_connections WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(conn2.id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        proc2_count, desk2_count,
        "partial write forbidden: proc={proc2_count}, desk={desk2_count}"
    );
    match apply_res.expect("apply must not fail with an internal/DB error") {
        Ok(_) => {
            // Apply won first: both procedure and desk/binding committed atomically, and move
            // either completed after or reported a clean domain conflict.
            assert_eq!((proc2_count, desk2_count), (1, 1));
            match move_res {
                Ok(_) => assert_eq!(final_unit, sibling.as_uuid()),
                Err(AppError::Conflict(_) | AppError::BadRequest(_)) => {
                    assert_eq!(final_unit, unit.as_uuid());
                }
                Err(other) => panic!("unexpected move_http error: {other:?}"),
            }
        }
        Err(refusal) => {
            // Move won first: apply refused atomically with zero partial writes and connection
            // resides in sibling.
            assert!(
                matches!(
                    refusal,
                    ApplyRefusal::Refused(_)
                        | ApplyRefusal::Stale { .. }
                        | ApplyRefusal::Operation { .. }
                ),
                "{refusal:?}"
            );
            assert!(
                move_res.is_ok(),
                "move_http should succeed if apply lost: {move_res:?}"
            );
            assert_eq!((proc2_count, desk2_count), (0, 0));
            assert_eq!(final_unit, sibling.as_uuid());
        }
    }
}

/// Combined workflow handler routing `http.request` to `HttpRuntime` and `mcp.call` to
/// `McpRuntime`, for running multi-step HTTP+MCP procedures end to end.
struct HttpAndMcpHandler {
    http: HttpRuntime,
    mcp: McpRuntime,
}

#[async_trait::async_trait]
impl WorkflowHandler for HttpAndMcpHandler {
    fn supports(&self, kind: &crate::application::workflow::polling::WorkflowStepKind) -> bool {
        kind.0 == "http.request" || kind.0 == "mcp.call"
    }

    async fn execute(
        &self,
        kind: &crate::application::workflow::polling::WorkflowStepKind,
        claim: &crate::application::workflow::lease::ClaimedWorkflow,
    ) -> crate::application::workflow::lease::WorkflowHandlerOutcome {
        if kind.0 == "mcp.call" {
            self.mcp.run(kind, claim).await
        } else {
            self.http.run(kind, claim).await
        }
    }
}

async fn setup_http_connection_with_ops(
    f: &Departments,
    unit: DepartmentId,
    slug: &str,
    origin: &str,
) -> HttpConnection {
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let conn = setup_http_connection(f, unit, slug, origin).await;
    let invoices_op = HttpOperation {
        tool: ToolSnapshot {
            workflow: None,
            company_id: company,
            contract: ToolContract {
                name: TypeName::parse("invoices.get").unwrap(),
                connection: None,
                input_schema: json!({
                    "type": "object",
                    "properties": {"id": {"type": "string"}},
                    "required": ["id"],
                    "additionalProperties": false
                }),
                output_schema: crate::application::workflow::registry::http_result_schema(json!(
                    true
                )),
            },
            policy: ApprovedActionPolicy {
                capability: TypeName::parse("http.request").unwrap(),
                policy_revision: 1,
                effect: ActionEffect::Read,
                recovery: ActionRecovery::Reconcile,
            },
        },
        approval_required: false,
    };
    f.persistence
        .register_http_operation(company, actor, conn.id, conn.revision, invoices_op)
        .await
        .unwrap()
}

async fn seed_ready_model(f: &Departments, unit: DepartmentId) {
    sqlx::query(
        "INSERT INTO company_model_connections \
         (id, company_id, provider, api_key, models, unit_id, default_for_unit) \
         VALUES (gen_random_uuid(), $1, 'openai', 'enc:v2:fixture', ARRAY['gpt-4o'], $2, true) \
         ON CONFLICT DO NOTHING",
    )
    .bind(f.company)
    .bind(unit.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
}

async fn admit_and_run_combined(
    f: &Departments,
    handler: &HttpAndMcpHandler,
    desk_slug: &str,
    key: &str,
) {
    let (binding, channel) = desk_binding_and_channel(f, desk_slug).await;
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let p = &f.persistence;
    let admission = WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
    )
    .admit(AdmitWorkflowRequest {
        selection: None,
        history_session: None,
        company_id: company,
        actor,
        association: RelatedAssociation::Channel(
            crate::application::workflow::RelatedChannelId::new(channel),
        ),
        trigger: TriggerRef::new(
            company,
            TriggerId::new(Uuid::new_v4()),
            TriggerSource::Manual,
        )
        .unwrap(),
        correlation_id: CorrelationId::new(),
        binding_id: WorkflowBindingId::new(binding),
        idempotency_key: IdempotencyKey::parse(key).unwrap(),
        input: json!({"message": "run", "source_message": key}),
        rerun_of: None,
        delivery_policy: crate::application::workflow::DeliveryPolicy::Deliver,
        expected_binding_revision: None,
        admission_claim: None,
    })
    .await
    .unwrap();
    let AdmissionResult::Created(run) = admission else {
        panic!("expected Created, got {admission:?}");
    };
    let worker = WorkflowWorker {
        port: p,
        handler,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: lease(),
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = tokio_util::sync::CancellationToken::new();
    for step in ["lookup", "charge"] {
        let (execution, job): (Uuid, Uuid) = sqlx::query_as(
            "SELECT execution.id, job.id \
             FROM workflow_executions AS execution \
             JOIN background_tasks AS job ON job.workflow_execution_id = execution.id \
             WHERE execution.run_id = $1 AND execution.step_id = $2",
        )
        .bind(run.as_uuid())
        .bind(step)
        .fetch_one(p.pool())
        .await
        .unwrap();
        worker
            .process(
                PollCandidate {
                    scope: ActivationRequest {
                        company,
                        run: RunId::new(run.as_uuid()),
                        execution: ExecutionId::new(execution),
                        job: WorkflowJobId(job),
                    },
                    work: PollWork::Job,
                },
                &shutdown,
            )
            .await
            .unwrap();
    }
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(f.company)
            .bind(run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(
        state, "succeeded",
        "combined HTTP+MCP run on desk `{desk_slug}` must succeed"
    );
}

/// Phase 03A integrated end-to-end acceptance (`blueprint_integration_portability_e2e_`):
/// Company A (`billing` + nested `support`, `stripe-eu`, `stripe-us`, `hubspot`) -> editor publish
/// (HTTP + MCP) + desk binding + agent HTTP grant -> `billing` export (no `http_tool` /
/// `binding_resources`) -> multi-desk reuse (`billing-eu` / `billing-us`, 0 cross hits, 1 YAML
/// copy) -> round-trip 0 ops before and after renaming `stripe-eu` -> apply & run in Company B
/// against B's own test servers (0 hits on A) -> soft-delete `hubspot` + slug reuse omits P with
/// `Omission::ProcedureOperation` without naming the new connection.
#[tokio::test]
async fn blueprint_integration_portability_e2e_across_units_and_companies() {
    use crate::application::ports::department::DepartmentRoleAssignment;
    use crate::entities::department::DepartmentRole;

    let Some(mut fa) = Departments::new().await else {
        return;
    };
    with_cipher(&mut fa);
    let root_a = fa.root_id().await;
    let billing_a = fa.create("Billing", Some(root_a)).await.id;
    let _support_a = fa.create("Support", Some(billing_a)).await.id;
    seed_ready_model(&fa, root_a).await;

    // Make `fa.member` lead of `billing` so editor publish creates P with
    // `managing_department_id = billing_a`.
    fa.use_cases
        .add_member(fa.owner, fa.company, billing_a, fa.member_principal)
        .await
        .unwrap();
    fa.use_cases
        .assign_role(
            fa.owner,
            fa.company,
            billing_a,
            DepartmentRoleAssignment {
                principal: fa.member_principal,
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();

    let srv_a_eu = start_http_server(r#"{"company":"A","region":"eu"}"#).await;
    let srv_a_us = start_http_server(r#"{"company":"A","region":"us"}"#).await;
    let mcp_a = mcp_server(McpCall::Json).await;

    let stripe_eu_a =
        setup_http_connection_with_ops(&fa, billing_a, "stripe-eu", &srv_a_eu.origin).await;
    setup_http_connection_with_ops(&fa, billing_a, "stripe-us", &srv_a_us.origin).await;
    let hubspot_a = setup_mcp_connection(&fa, billing_a, "hubspot", &mcp_a.url).await;

    // 1. Editor publish: `fa.member` publishes procedure P (HTTP `billing` + MCP `crm`) in `billing`.
    let company_a = CompanyId::new(fa.company);
    let lead_actor_a = WorkflowActor::authenticated(fa.member).unwrap();
    let owner_actor_a = WorkflowActor::authenticated(fa.owner).unwrap();
    let proc_id = Uuid::new_v4();
    let workflow = WorkflowId::new(proc_id);
    let pa = &fa.persistence;
    let editor = DefinitionService::new(
        LifecycleAuthorizer::new(pa.clone(), pa.clone(), pa.clone()),
        pa.clone(),
        WorkflowSourceDecoder,
        ToolPublicationDirectory {
            persistence: pa.clone(),
            http: vec![HttpPublicationSelection {
                connection: stripe_eu_a.id,
                slot: Some(ResourceName::parse("billing").unwrap()),
                operation: TypeName::parse("http.request").unwrap(),
            }],
            mcp: vec![McpPublicationSelection {
                connection: hubspot_a.id,
                slot: ResourceName::parse("crm").unwrap(),
                tool: TypeName::parse(MCP_TOOL).unwrap(),
            }],
        },
    );
    let target = DefinitionTarget {
        company: company_a,
        actor: lead_actor_a,
        workflow,
    };
    editor
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Billing Sync".into(),
                description: "Lookup in CRM then charge".into(),
                source: combined_http_mcp_procedure(proc_id),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    editor
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(1).unwrap(),
            version,
            key: IdempotencyKey::parse(format!("e2e-editor:{}", version.as_uuid())).unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();

    // Bind P to `billing-eu` with `stripe-eu` + `hubspot`, and grant `billing-bot` the `stripe-eu`
    // `invoices.get` HTTP tool.
    let initial_setup = format!(
        "format_version: 1\nunit:\n  slug: billing\n  agents:\n\
         \x20   - slug: billing-bot\n\
         \x20     name: Billing Bot\n\
         \x20     model: {{provider: openai, model: gpt-4o}}\n\
         \x20     tools:\n\
         \x20       - http: {{connection: stripe-eu, operation: invoices.get}}\n\
         \x20         alias: stripe_invoices\n\
         \x20 desks:\n\
         \x20   - slug: billing-eu\n\
         \x20     name: Billing EU\n\
         \x20     bindings:\n\
         \x20       - procedure: {{id: {proc_id}}}\n\
         \x20         resources:\n\
         \x20           billing: {{http: stripe-eu}}\n\
         \x20           crm: {{mcp: hubspot}}\n"
    );
    planned_apply(&fa, fa.owner, billing_a, &initial_setup, "e2e-initial")
        .await
        .unwrap()
        .unwrap();

    // 2. Export `billing`: carries P with `operations`, `billing-eu` with `resources`, and
    // `billing-bot` with `{http: ...}`; `omitted` has no `binding_resources`.
    let exported1 = export_yaml(&fa, fa.owner, billing_a, Encoding::Yaml)
        .await
        .unwrap();
    let yaml1 = String::from_utf8(exported1).unwrap();
    let doc1 = parse(yaml1.as_bytes(), Encoding::Yaml).unwrap();
    let p_spec = doc1
        .unit
        .procedures
        .iter()
        .find(|p| p.id == proc_id)
        .expect("billing export must carry P");
    assert_eq!(p_spec.operations.as_ref().unwrap().len(), 2);
    let bot = doc1
        .unit
        .agents
        .iter()
        .find(|a| a.slug.as_str() == "billing-bot")
        .expect("billing export must carry billing-bot");
    assert!(
        bot.tools.as_ref().unwrap().iter().any(|grant| matches!(
            &grant.source,
            GrantSource::Http(http)
                if http.connection.as_str() == "stripe-eu"
                    && http.operation.as_str() == "invoices.get"
        )),
        "billing-bot must carry HTTP grant: {:?}",
        bot.tools
    );
    assert!(
        !doc1
            .omitted
            .iter()
            .any(|o| matches!(o, Omission::BindingResources { .. })),
        "no Omission::BindingResources expected: {:?}",
        doc1.omitted
    );
    // Export -> re-plan yields 0 ops.
    assert_eq!(operations(&fa, billing_a, &yaml1).await, 0);

    // 3. Reuse: add second desk `billing-us` bound to `stripe-us` using the SAME exported YAML
    // (1 copy of P's YAML!), apply, and run both desks against their respective local servers.
    let mut reuse_doc = doc1.clone();
    reuse_doc.omitted.clear();
    let eu_desk = reuse_doc
        .unit
        .desks
        .iter()
        .find(|d| d.slug.as_ref().is_some_and(|s| s.as_str() == "billing-eu"))
        .unwrap()
        .clone();
    let mut us_desk = eu_desk;
    us_desk.slug = Some("billing-us".into());
    us_desk.name = Some("Billing US".into());
    let us_binding = us_desk.bindings.as_mut().unwrap().first_mut().unwrap();
    us_binding.resources.as_mut().unwrap().insert(
        ResourceName::parse("billing").unwrap(),
        crate::application::blueprint::document::ConnectionRef::Http(HttpConnectionSlug::from(
            "stripe-us",
        )),
    );
    reuse_doc.unit.desks.push(us_desk);
    assert_eq!(reuse_doc.unit.procedures.len(), 1, "single YAML copy of P");
    let reuse_yaml = serde_yaml::to_string(&reuse_doc).unwrap();
    planned_apply(&fa, fa.owner, billing_a, &reuse_yaml, "e2e-reuse")
        .await
        .unwrap()
        .unwrap();

    let handler_a = HttpAndMcpHandler {
        http: HttpRuntime::new(
            fa.persistence.clone(),
            HttpDestinationPolicy::new([srv_a_eu.origin.clone(), srv_a_us.origin.clone()]).unwrap(),
            lease(),
        ),
        mcp: McpRuntime::new(
            fa.persistence.clone(),
            mcp_guarded_client(&mcp_a.url),
            lease(),
        ),
    };
    admit_and_run_combined(&fa, &handler_a, "billing-eu", "e2e-a-eu").await;
    assert_eq!(srv_a_eu.hits.load(Ordering::SeqCst), 1);
    assert_eq!(srv_a_us.hits.load(Ordering::SeqCst), 0);
    assert_eq!(mcp_a.calls(), 1);

    admit_and_run_combined(&fa, &handler_a, "billing-us", "e2e-a-us").await;
    assert_eq!(srv_a_eu.hits.load(Ordering::SeqCst), 1);
    assert_eq!(srv_a_us.hits.load(Ordering::SeqCst), 1);
    assert_eq!(mcp_a.calls(), 2);

    // 4. Round trip: export -> re-plan yields 0 ops before AND after renaming `stripe-eu`.
    let exported_pre = export_yaml(&fa, fa.owner, billing_a, Encoding::Yaml)
        .await
        .unwrap();
    let yaml_pre = String::from_utf8(exported_pre).unwrap();
    assert_eq!(operations(&fa, billing_a, &yaml_pre).await, 0);

    fa.persistence
        .rename_http_slug(
            company_a,
            owner_actor_a,
            stripe_eu_a.id,
            stripe_eu_a.revision,
            HttpConnectionSlug::from("stripe-emea"),
        )
        .await
        .unwrap();
    let exported_post = export_yaml(&fa, fa.owner, billing_a, Encoding::Yaml)
        .await
        .unwrap();
    let yaml_post = String::from_utf8(exported_post).unwrap();
    assert!(yaml_post.contains("stripe-emea"), "{yaml_post}");
    assert!(!yaml_post.contains("stripe-eu"), "{yaml_post}");
    assert_eq!(operations(&fa, billing_a, &yaml_post).await, 0);

    // 5. Another company (Company B): same slugs (`stripe-emea`, `stripe-us`, `hubspot`) pointing
    // to B's own test servers. Strip Company A's person addresses (`members`/`roles`/`run_as`) and
    // apply Company A's exported blueprint unchanged in Company B!
    let Some(mut fb) = Departments::new().await else {
        return;
    };
    with_cipher(&mut fb);
    let root_b = fb.root_id().await;
    let billing_b = fb.create("Billing", Some(root_b)).await.id;
    seed_ready_model(&fb, root_b).await;

    let srv_b_eu = start_http_server(r#"{"company":"B","region":"eu"}"#).await;
    let srv_b_us = start_http_server(r#"{"company":"B","region":"us"}"#).await;
    let mcp_b = mcp_server(McpCall::Json).await;
    setup_http_connection_with_ops(&fb, billing_b, "stripe-emea", &srv_b_eu.origin).await;
    setup_http_connection_with_ops(&fb, billing_b, "stripe-us", &srv_b_us.origin).await;
    setup_mcp_connection(&fb, billing_b, "hubspot", &mcp_b.url).await;

    let mut portable_b = parse(yaml_post.as_bytes(), Encoding::Yaml).unwrap();
    portable_b.omitted.clear();
    portable_b.unit.members = None;
    portable_b.unit.roles = None;
    for child in &mut portable_b.unit.units {
        child.members = None;
        child.roles = None;
    }
    for desk in portable_b
        .unit
        .desk
        .iter_mut()
        .chain(portable_b.unit.desks.iter_mut())
    {
        for binding in desk.bindings.iter_mut().flatten() {
            binding.run_as = None;
        }
    }
    let yaml_b = serde_yaml::to_string(&portable_b).unwrap();
    planned_apply(&fb, fb.owner, billing_b, &yaml_b, "e2e-company-b")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(operations(&fb, billing_b, &yaml_b).await, 0);

    let handler_b = HttpAndMcpHandler {
        http: HttpRuntime::new(
            fb.persistence.clone(),
            HttpDestinationPolicy::new([srv_b_eu.origin.clone(), srv_b_us.origin.clone()]).unwrap(),
            lease(),
        ),
        mcp: McpRuntime::new(
            fb.persistence.clone(),
            mcp_guarded_client(&mcp_b.url),
            lease(),
        ),
    };
    admit_and_run_combined(&fb, &handler_b, "billing-eu", "e2e-b-eu").await;
    admit_and_run_combined(&fb, &handler_b, "billing-us", "e2e-b-us").await;
    assert_eq!(srv_b_eu.hits.load(Ordering::SeqCst), 1);
    assert_eq!(srv_b_us.hits.load(Ordering::SeqCst), 1);
    assert_eq!(mcp_b.calls(), 2);
    // Company A's servers received zero cross-company hits.
    assert_eq!(srv_a_eu.hits.load(Ordering::SeqCst), 1);
    assert_eq!(srv_a_us.hits.load(Ordering::SeqCst), 1);
    assert_eq!(mcp_a.calls(), 2);

    // 6. Gone connection in Company A: soft-delete `hubspot` and create a brand-new connection
    // taking its slug -> export leaves P out with `Omission::ProcedureOperation` and never names
    // the new connection.
    fa.persistence
        .delete_mcp_connection(
            fa.company,
            billing_a.as_uuid(),
            hubspot_a.id,
            hubspot_a.revision,
        )
        .await
        .unwrap();
    let mcp_a_new = mcp_server(McpCall::Json).await;
    setup_mcp_connection(&fa, billing_a, "hubspot", &mcp_a_new.url).await;

    let exported_gone = export_yaml(&fa, fa.owner, billing_a, Encoding::Yaml)
        .await
        .unwrap();
    let parsed_gone = parse(&exported_gone, Encoding::Yaml).unwrap();
    assert!(
        !parsed_gone.unit.procedures.iter().any(|p| p.id == proc_id),
        "P must be omitted after hubspot soft-delete"
    );
    assert!(
        parsed_gone.omitted.iter().any(|o| matches!(
            o,
            Omission::ProcedureOperation { procedure, slot, operation }
                if *procedure == proc_id
                    && slot.as_ref().map(|s| s.as_str()) == Some("crm")
                    && operation.as_str() == MCP_TOOL
        )),
        "expected Omission::ProcedureOperation, got: {:?}",
        parsed_gone.omitted
    );
}

/// Phase 03A competing claimants: concurrent HTTP slug rename racing `apply_blueprint` behind a
/// `tokio::sync::Barrier` completes without deadlock and either commits atomically or refuses with
/// zero partial writes.
#[tokio::test]
async fn blueprint_integration_portability_e2e_competing_slug_rename_races_apply() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (_, unit) = team(&f).await;

    let srv = start_http_server(r#"{"ok":true}"#).await;
    let conn = setup_http_connection(&f, unit, "stripe-eu", &srv.origin).await;

    let proc_id = Uuid::new_v4();
    let doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n\
         \x20   - id: {proc_id}\n\
         \x20     title: Charge Rename Race\n\
         \x20     source: |\n{src}\
         \x20     operations:\n\
         \x20       - slot: billing\n\
         \x20         http: {{connection: stripe-eu, operation: http.request}}\n\
         \x20 desks:\n\
         \x20   - slug: rename-race-desk\n\
         \x20     name: Rename Race Desk\n\
         \x20     bindings:\n\
         \x20       - procedure: {{id: {proc_id}}}\n\
         \x20         resources:\n\
         \x20           billing: {{http: stripe-eu}}\n",
        src = indented(&slotted_http_procedure(proc_id, "billing"), 8),
    );
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, unit, doc.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    let plan_digest = preview.plan_digest.unwrap();

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let b_rename = barrier.clone();
    let b_apply = barrier.clone();
    let p_rename = f.persistence.clone();
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let (rename_res, apply_res) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(
            async {
                b_rename.wait().await;
                p_rename
                    .rename_http_slug(
                        company,
                        actor,
                        conn.id,
                        conn.revision,
                        HttpConnectionSlug::from("stripe-renamed"),
                    )
                    .await
            },
            async {
                b_apply.wait().await;
                apply_as(&f, f.owner, unit, &doc, &plan_digest, "race-rename-1").await
            }
        )
    })
    .await
    .expect("concurrent rename_http_slug and apply_as must not deadlock");

    assert!(
        rename_res.is_ok(),
        "rename_http_slug failed: {rename_res:?}"
    );
    let proc_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(proc_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let desk_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM addresses WHERE company_id = $1 AND slug = 'rename-race-desk'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(proc_count, desk_count, "partial write forbidden");
    match apply_res.expect("apply must not fail with an internal error") {
        Ok(_) => assert_eq!((proc_count, desk_count), (1, 1)),
        Err(refusal) => {
            assert!(
                matches!(
                    refusal,
                    ApplyRefusal::Refused(_)
                        | ApplyRefusal::Stale { .. }
                        | ApplyRefusal::Operation { .. }
                ),
                "{refusal:?}"
            );
            assert_eq!((proc_count, desk_count), (0, 0));
        }
    }
}

#[tokio::test]
async fn sandbox_clone_blueprint_ordinary_projection_retains_operations_and_plans_no_change() {
    Box::pin(ordinary_sandbox_projection()).await;
}

async fn ordinary_sandbox_projection() {
    use crate::adapters::persistence::{
        blueprint_apply::{PostgresBlueprintApply, sandbox_setup::PostgresSandboxSetup},
        company,
        test_support::{own_database, provisioning_templates},
    };
    use crate::application::{
        blueprint::{canonical, export::encode},
        ports::{
            department::OpenWork,
            sandbox_setup::{CloneCompanySetup, SandboxSetup},
        },
        workflow::compiler::rebase_workflow_id,
    };

    let db = own_database()
        .await
        .expect("the projection has an owned fixture");
    let mut source = Departments::on(db.pool.clone()).await;
    with_cipher(&mut source);
    let company = CompanyId::new(source.company);
    let root = source.root_id().await;
    let group = source.create("Portfolio", Some(root)).await.id;
    let billing = source.create("Billing", Some(group)).await.id;
    let retired = source.create("Retired", Some(root)).await.id;
    source
        .use_cases
        .archive_department(source.owner, source.company, retired, OpenWork::Refuse)
        .await
        .unwrap();
    seed_ready_model(&source, root).await;
    setup_http_connection_with_ops(
        &source,
        billing,
        "projection-http",
        "https://fixture.invalid",
    )
    .await;
    setup_mcp_connection(
        &source,
        billing,
        "projection-mcp",
        "https://fixture.invalid/mcp",
    )
    .await;

    let (source_seat, seat): (Uuid, String) = sqlx::query_as(
        "SELECT person.id,address.slug::text FROM principals AS person
         JOIN addresses AS address ON (address.company_id,address.principal_id)=(person.company_id,person.id)
         WHERE person.company_id=$1 AND person.user_id=$2 AND address.is_primary",
    )
    .bind(source.company)
    .bind(source.admin)
    .fetch_one(source.pool())
    .await
    .unwrap();

    let workflow = Uuid::new_v4();
    let mut procedure: Value =
        serde_yaml::from_str(&combined_http_mcp_procedure(workflow)).unwrap();
    procedure["input_schema"]["properties"]["scheduled_for"] = json!({"type": "string"});
    let body = indented(&serde_yaml::to_string(&procedure).unwrap(), 8);
    let document = format!(
        "format_version: 1
unit:
  slug: billing
  members: [{seat}]
  agents:
    - slug: projection-agent
      name: Projection agent
      model: {{provider: openai, model: gpt-4o}}
      tools:
        - http: {{connection: projection-http, operation: invoices.get}}
          alias: projection_invoices
  procedures:
    - id: {workflow}
      title: Configured lookup and invoice
      source: |
{body}      operations:
        - slot: billing
          http: {{connection: projection-http, operation: http.request}}
        - slot: crm
          mcp: {{connection: projection-mcp, operation: {MCP_TOOL}}}
  desks:
    - slug: projection-desk
      name: Projection desk
      access: public
      bindings:
        - procedure: {{id: {workflow}}}
          run_as: {seat}
          resources: {{billing: {{http: projection-http}}, crm: {{mcp: projection-mcp}}}}
          schedules: [{{name: projection-hourly, every: 3600, timezone: UTC}}]
  rooms:
    - slug: projection-room
      name: Projection room
      roster: [{seat}]
"
    );
    planned_apply(
        &source,
        source.owner,
        billing,
        &document,
        "projection-source",
    )
    .await
    .unwrap()
    .unwrap();

    let ordinary = blueprints(&source, SpamScanning::Available);
    let initial = ordinary
        .export_unit(source.owner, source.company, root, Encoding::Json)
        .await
        .unwrap();
    let original = parse(&initial, Encoding::Json).unwrap();
    assert!(original.omitted.iter().any(|omission| matches!(
        omission,
        Omission::ArchivedUnit { unit } if unit.as_str() == "retired"
    )));
    let credentials = projection_credentials(&source).await;
    assert_eq!(credentials.0.len(), 1);
    assert_eq!(credentials.1.len(), 1);
    assert!(!credentials.2.is_empty());

    let apply = PostgresBlueprintApply::new(source.persistence.clone(), provisioning_templates());
    let setup = PostgresSandboxSetup::new(apply, SpamScanning::Available);
    let clone = setup
        .clone_setup(CloneCompanySetup {
            source: company,
            root,
            actor: WorkflowActor::authenticated(source.owner).unwrap(),
            key: IdempotencyKey::parse("ordinary-export-projection").unwrap(),
            label: "Projection candidate".to_owned(),
            ttl: chrono::Duration::minutes(10),
            knowledge: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(
        clone.base_blueprint_digest,
        canonical::document_digest(&original).unwrap()
    );
    assert!(clone.manifest.omissions.iter().any(|omission| {
        omission.object == "retired"
            && omission.reason == "Archived unit"
            && omission.count == 1
            && !omission.unfaithful
    }));
    let clone_root = company::root_on(&mut source.pool().acquire().await.unwrap(), clone.company)
        .await
        .unwrap();
    let exported = ordinary
        .export_unit(
            source.owner,
            clone.company.as_uuid(),
            clone_root,
            Encoding::Json,
        )
        .await
        .unwrap();
    let mut projection = parse(&exported, Encoding::Json).unwrap();
    assert_ne!(projection.unit.slug, original.unit.slug);
    assert!(
        projection
            .unit
            .units
            .iter()
            .all(|unit| unit.slug.as_str() != "retired")
    );
    projection.unit.slug = original.unit.slug.clone();

    let original_billing = &original.unit.units[0].units[0];
    let local_billing = &mut projection.unit.units[0].units[0];
    assert_eq!(local_billing.slug, original_billing.slug);
    let installed: Uuid = sqlx::query_scalar(
        "SELECT workflow_id FROM sandbox_setup_workflows
         WHERE company_id=$1 AND logical_workflow_id=$2",
    )
    .bind(clone.company.as_uuid())
    .bind(workflow)
    .fetch_one(source.pool())
    .await
    .unwrap();
    assert_ne!(installed, workflow);
    let original_seat = original_billing.desks[0].bindings.as_ref().unwrap()[0]
        .run_as
        .clone()
        .unwrap();
    assert_eq!(original_seat.as_str(), seat);
    let local_seat = clone
        .manifest
        .standins
        .iter()
        .find(|standin| standin.source_principal.as_uuid() == source_seat)
        .unwrap();
    let alias = format!(
        "sandbox-person-{}",
        local_seat.local_principal.as_uuid().simple()
    );
    let seat_source: String = sqlx::query_scalar(
        "SELECT address.slug::text FROM sandbox_standins AS seat
         JOIN addresses AS address
         ON (address.company_id,address.principal_id)=(seat.source_company_id,seat.source_principal_id)
         WHERE seat.company_id=$1 AND seat.principal_id=$2 AND address.is_primary",
    )
    .bind(clone.company.as_uuid())
    .bind(local_seat.local_principal.as_uuid())
    .fetch_one(source.pool())
    .await
    .unwrap();
    assert_eq!(seat_source, seat);

    let local_procedure = &mut local_billing.procedures[0];
    let original_procedure = &original_billing.procedures[0];
    assert_eq!(local_procedure.id, installed);
    assert_eq!(original_procedure.id, workflow);
    assert_eq!(local_procedure.operations.as_ref().unwrap().len(), 2);
    assert_eq!(local_procedure.operations, original_procedure.operations);
    local_procedure.source = rebase_workflow_id(
        &WorkflowSourceDecoder,
        &local_procedure.source,
        WorkflowId::new(workflow),
    )
    .unwrap();
    local_procedure.id = workflow;

    let local_tools = local_billing.agents[0].tools.as_ref().unwrap();
    assert!(local_tools.iter().any(|grant| matches!(
        &grant.source,
        GrantSource::Http(http)
            if http.connection.as_str() == "projection-http" && http.operation.as_str() == "invoices.get"
    )));
    assert_eq!(
        &local_billing.agents[0].tools,
        &original_billing.agents[0].tools
    );
    let local_binding = &mut local_billing.desks[0].bindings.as_mut().unwrap()[0];
    let original_binding = &original_billing.desks[0].bindings.as_ref().unwrap()[0];
    assert_eq!(local_binding.resources.as_ref().unwrap().len(), 2);
    assert_eq!(local_binding.resources, original_binding.resources);
    assert_eq!(local_binding.schedules.as_ref().unwrap().len(), 1);
    assert_eq!(local_binding.schedules, original_binding.schedules);
    assert_eq!(local_binding.procedure.as_ref().unwrap().id, installed);
    local_binding.procedure.as_mut().unwrap().id = workflow;
    assert_eq!(local_binding.run_as.as_ref().unwrap().as_str(), alias);
    local_binding.run_as = Some(original_seat.clone());
    let local_members = local_billing.members.as_mut().unwrap();
    assert_eq!(
        local_members.len(),
        original_billing.members.as_ref().unwrap().len()
    );
    assert_eq!(
        local_members
            .iter()
            .filter(|member| member.as_str() == alias)
            .count(),
        1
    );
    *local_members
        .iter_mut()
        .find(|member| member.as_str() == alias)
        .unwrap() = original_seat.clone();
    let local_roster = local_billing.rooms[0].roster.as_mut().unwrap();
    assert_eq!(local_roster.len(), 1);
    assert_eq!(local_roster[0].as_str(), alias);
    local_roster[0] = original_seat;

    let preview = ordinary
        .preview(
            source.owner,
            source.company,
            root,
            &encode(&projection, Encoding::Json).unwrap(),
            Encoding::Json,
        )
        .await
        .unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    assert!(preview.operations.is_empty(), "{:?}", preview.operations);
    assert_eq!(
        ordinary
            .export_unit(source.owner, source.company, root, Encoding::Json)
            .await
            .unwrap(),
        initial
    );
    assert!(projection_credentials(&source).await == credentials);
}

async fn projection_credentials(source: &Departments) -> (Vec<String>, Vec<String>, Vec<String>) {
    let http = sqlx::query_scalar(
        "SELECT envelope FROM workflow_http_credentials WHERE company_id=$1 ORDER BY connection_id",
    )
    .bind(source.company)
    .fetch_all(source.pool())
    .await
    .unwrap();
    let mcp = sqlx::query_scalar(
        "SELECT envelope FROM company_mcp_credentials WHERE company_id=$1 ORDER BY connection_id",
    )
    .bind(source.company)
    .fetch_all(source.pool())
    .await
    .unwrap();
    let model = sqlx::query_scalar(
        "SELECT api_key FROM company_model_connections WHERE company_id=$1 AND api_key IS NOT NULL ORDER BY id",
    )
    .bind(source.company)
    .fetch_all(source.pool())
    .await
    .unwrap();
    (http, mcp, model)
}
