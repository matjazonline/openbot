//! Phase 02 DB-backed focused checks (`blueprint_agent_procedure_rules_`,
//! `blueprint_agent_activation_`): company opt-in unlock, `local_agent.run` refused for agents
//! (direct and via transitive `workflow.call` children) while allowed for persons, agent YAML
//! static guardrails (`SelfChange`, `ProvisioningGrant`, `OutsideRunUnit`, `OutsideTarget`,
//! `RoleNeed::Agent`, per-apply caps), `ProcedureAuditSummary` (including `channel.call`),
//! competing toggle-off vs `apply_blueprint` race, paused bindings on agent-published procedures,
//! `blueprint.agent_activation`, Activate toggle + real HTTP/MCP execution, and live-desk switches.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::blueprint_apply::team;
use super::blueprint_carried::indented;
use super::*;
use crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply;
use crate::adapters::persistence::blueprint_plan;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::workflow::native_mcp_remote_fixture::{
    Call as McpCall, guarded_client as mcp_guarded_client, mcp_server,
};
use crate::adapters::workflow_http::{HttpDestinationPolicy, HttpRuntime};
use crate::adapters::workflow_mcp::McpRuntime;
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::blueprint::operation::{
    AgentKey, ChangePlan, Origin, RefusalCode, Refusals,
};
use crate::application::blueprint::{Encoding, canonical, parse::parse, plan, preview};
use crate::application::ports::blueprint::{
    AgentProposal, ApplyCommand, ApplyOrigin, ApplyRefusal, BlueprintApply, PlanInputs,
};
use crate::application::use_cases::agent::SpamScanning;
use crate::application::use_cases::company::{CompanyPersistence, CompanyUseCases, CompanyWrite};
use crate::application::use_cases::mcp::{
    McpConnectionWrite, McpCredentialPersistence, McpPersistence,
};
use crate::application::workflow::activation::{ActivationRequest, WorkflowJobId};
use crate::application::workflow::http::{
    HttpConnection, HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin,
};
use crate::application::workflow::lease::{
    ClaimedWorkflow, LeasePolicy, WorkflowHandlerOutcome, WorkflowWorkerId,
};
use crate::application::workflow::lifecycle::{BindingService, BindingTarget, SetBindingActivity};
use crate::application::workflow::mcp::{McpOperation, McpOperationWrite, McpOperations};
use crate::application::workflow::polling::{
    PollCandidate, PollPolicy, PollWork, WorkflowPolling, WorkflowStepKind,
};
use crate::application::workflow::publication::ToolSnapshot;
use crate::application::workflow::registry::ToolContract;
use crate::application::workflow::worker::{WorkflowHandler, WorkflowWorker};
use crate::application::workflow::{
    AdmissionResult, AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey, LifecycleAuthorizer,
    RelatedAssociation, RelatedChannelId, WorkflowService,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::{
    CompanyId, ExecutionId, RunId, TriggerId, TriggerRef, TriggerSource, TypeName,
    WorkflowBindingId,
};
use crate::entities::agent_capability::{AgentBuiltinTool, AgentId};
use crate::entities::department::DepartmentId;
use crate::entities::mcp::{CompanyMcpConnection, McpAuth, McpDiscoveredTool};
use crate::entities::transport::PrincipalId;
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

async fn set_allow_agent_procedures(f: &Departments, allow: bool) {
    let companies = CompanyUseCases::new(Arc::new(f.persistence.clone()));
    let stored = CompanyPersistence::get_by_id(&f.persistence, f.company)
        .await
        .unwrap()
        .unwrap();
    companies
        .update_company_for_user(
            f.owner,
            f.company,
            CompanyWrite {
                name: stored.name,
                slug: stored.slug.to_string(),
                channel_defaults: stored.channel_defaults,
                allow_agent_procedures: allow,
                avatar_url: stored.avatar_url,
            },
        )
        .await
        .unwrap();
}

async fn start_http_server(tag: &'static str) -> (String, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let counter = Arc::clone(&counter);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                counter.fetch_add(1, Ordering::SeqCst);
                let body = serde_json::json!({ "server": tag, "ok": true }).to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("http://127.0.0.1:{}", addr.port()), hits)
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
            Some(SecretString::from(format!("secret-{slug}"))),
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
            Some(SecretString::from(format!("mcp-secret-{slug}"))),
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

fn slot_http_mcp_yaml(wf_id: Uuid, tag: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: "{wf_id}"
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
entry: call_http
steps:
  call_http:
    type: http.request
    with:
      connection: {{literal: billing}}
      method: {{literal: POST}}
      path: {{literal: /charge/{tag}}}
      body: {{literal: {{tag: "{tag}"}}}}
    routes: {{success: call_mcp}}
  call_mcp:
    type: mcp.call
    with:
      connection: {{literal: crm}}
      tool: {{literal: {MCP_TOOL}}}
      arguments: {{literal: {{customer_id: "{tag}"}}}}
    routes: {{success: $end}}
limits: {{max_steps: 20, max_context_bytes: 32768}}
"#
    )
}

fn local_agent_yaml(wf_id: Uuid) -> String {
    format!(
        r#"format_version: 1
workflow_id: "{wf_id}"
input_schema: {{type: object}}
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: {{type: object}}
resources: []
entry: run_local
steps:
  run_local:
    type: local_agent.run
    with:
      profile_id: {{literal: "00000000-0000-0000-0000-000000000006"}}
      prompt: {{literal: "run locally"}}
    routes: {{success: $end}}
limits: {{max_steps: 10, max_context_bytes: 32768}}
"#
    )
}

fn agent_step_yaml(wf_id: Uuid, agent_slug: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: "{wf_id}"
input_schema: {{type: object}}
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: {{type: string}}
resources: []
entry: ask_agent
steps:
  ask_agent:
    type: agent.run
    with:
      agent: {{literal: "{agent_slug}"}}
      context: {{literal: {{message: "handle request"}}}}
      output_schema: {{literal: {{type: string, maxLength: 128}}}}
    routes: {{success: $end}}
limits: {{max_steps: 10, max_context_bytes: 32768}}
"#
    )
}

fn role_agent_step_yaml(wf_id: Uuid) -> String {
    format!(
        r#"format_version: 1
workflow_id: "{wf_id}"
input_schema: {{type: object}}
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: {{type: string}}
resources: []
entry: ask_lead
steps:
  ask_lead:
    type: agent.run
    with:
      role: {{literal: lead}}
      context: {{literal: {{message: "handle as role"}}}}
      output_schema: {{literal: {{type: string, maxLength: 128}}}}
    routes: {{success: $end}}
limits: {{max_steps: 10, max_context_bytes: 32768}}
"#
    )
}

async fn plan_with_origin(
    f: &Departments,
    target: DepartmentId,
    yaml: &str,
    origin: &Origin,
) -> (Result<ChangePlan, Refusals>, PlanInputs, String) {
    let blueprint = parse(yaml.as_bytes(), Encoding::Yaml).unwrap();
    let doc_digest = canonical::document_digest(&blueprint).unwrap();
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    let names = plan::names(&blueprint);
    let mut conn = f.persistence.pool().acquire().await.unwrap();
    let scope = blueprint_plan::Scope {
        company: f.company,
        target,
        actor: f.owner,
        catalogue: templates.catalogue(),
        refused_kinds: templates.refused_kinds(),
        agent_origin: matches!(origin, Origin::Agent { .. }),
        setup: false,
    };
    let inputs = blueprint_plan::read(&mut conn, &scope, &names)
        .await
        .unwrap();
    let outcome = plan::plan(&blueprint, &inputs, origin, templates.catalogue()).unwrap();
    (outcome, inputs, doc_digest)
}

async fn apply_with_origin(
    f: &Departments,
    target: DepartmentId,
    yaml: &str,
    origin: ApplyOrigin,
    key: &str,
) -> Result<crate::application::ports::blueprint::Application, ApplyRefusal> {
    let blueprint = parse(yaml.as_bytes(), Encoding::Yaml).unwrap();
    let plan_origin = origin.plan_origin();
    let (planned, _inputs, doc_digest) = plan_with_origin(f, target, yaml, &plan_origin).await;
    let change = planned.expect("document must plan cleanly before apply");
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    let applier = PostgresBlueprintApply::new(f.persistence.clone(), templates);
    applier
        .apply(ApplyCommand {
            company: CompanyId::new(f.company),
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            target,
            blueprint,
            document_digest: doc_digest,
            plan_digest: change.plan_digest,
            key: key.to_owned(),
            spam: SpamScanning::Available,
            origin,
        })
        .await
        .unwrap()
}

async fn seed_agent(
    f: &Departments,
    unit: DepartmentId,
    slug: &str,
    builtins: &[AgentBuiltinTool],
) -> AgentKey {
    let id = Uuid::new_v4();
    let principal = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agents (id, company_id, name, slug, provider, model, system_prompt, created_by) \
         VALUES ($1, $2, $3, $4, 'openai', 'gpt-4o', 'Agent prompt', $5)",
    )
    .bind(id)
    .bind(f.company)
    .bind(slug)
    .bind(slug)
    .bind(json!({"actor_type":"system","actor_id":null,"actor_name":"Test"}))
    .execute(f.persistence.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO principals (id, company_id, kind, agent_id, display_label) \
         VALUES ($1, $2, 'agent', $3, $4)",
    )
    .bind(principal)
    .bind(f.company)
    .bind(id)
    .bind(slug)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO addresses (company_id, slug, target_kind, principal_id, is_primary) \
         VALUES ($1, $2, 'principal', $3, true)",
    )
    .bind(f.company)
    .bind(slug)
    .bind(principal)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members (company_id, department_id, principal_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(f.company)
    .bind(unit.as_uuid())
    .bind(principal)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    let mut tx = f.persistence.pool().begin().await.unwrap();
    for (pos, tool) in builtins.iter().enumerate() {
        let binding_id = Uuid::new_v4();
        let stored_builtin = serde_json::to_value(*tool)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned();
        sqlx::query(
            "INSERT INTO agent_capability_bindings (company_id, agent_id, id, alias, kind, builtin) \
             VALUES ($1, $2, $3, $4, 'builtin', $5)",
        )
        .bind(f.company)
        .bind(id)
        .bind(binding_id)
        .bind(tool.name())
        .bind(&stored_builtin)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_draft_bindings (company_id, agent_id, binding_id, alias, position) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(f.company)
        .bind(id)
        .bind(binding_id)
        .bind(tool.name())
        .bind(pos as i16)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    crate::adapters::persistence::agent_publication::publish_initial_on(
        &mut tx,
        crate::application::agent::AgentPublicationScope {
            company: CompanyId::new(f.company),
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            agent: AgentId::new(id),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    AgentKey {
        agent: AgentId::new(id),
        principal: PrincipalId::new(principal),
    }
}

struct HttpAndMcpHandler {
    http: HttpRuntime,
    mcp: McpRuntime,
}

#[async_trait::async_trait]
impl WorkflowHandler for HttpAndMcpHandler {
    fn supports(&self, kind: &WorkflowStepKind) -> bool {
        self.http.supports(kind) || self.mcp.supports(kind)
    }

    async fn execute(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        if self.http.supports(kind) {
            self.http.execute(kind, claim).await
        } else {
            self.mcp.execute(kind, claim).await
        }
    }
}

async fn run_desk_message(
    f: &Departments,
    desk_id: Uuid,
    http_origins: &[String],
    mcp_endpoint: &str,
) -> usize {
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let p = &f.persistence;
    let active_bindings: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT binding.id, revision.version_id \
         FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS revision \
           ON revision.company_id = binding.company_id \
          AND revision.binding_id = binding.id \
          AND revision.revision = binding.configuration_revision \
         WHERE binding.company_id = $1 AND binding.channel_id = $2 AND binding.active",
    )
    .bind(f.company)
    .bind(desk_id)
    .fetch_all(p.pool())
    .await
    .unwrap();
    if active_bindings.is_empty() {
        return 0;
    }
    let service = WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
    );
    let handler = HttpAndMcpHandler {
        http: HttpRuntime::new(
            p.clone(),
            HttpDestinationPolicy::new(http_origins.iter().cloned()).unwrap(),
            lease(),
        ),
        mcp: McpRuntime::new(p.clone(), mcp_guarded_client(mcp_endpoint), lease()),
    };
    let worker = WorkflowWorker {
        port: p,
        handler: &handler,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: lease(),
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = tokio_util::sync::CancellationToken::new();
    let mut executed = 0;
    for (binding_id, _) in active_bindings {
        let admitted = service
            .admit(AdmitWorkflowRequest {
                selection: None,
                history_session: None,
                company_id: company,
                actor,
                association: RelatedAssociation::Channel(RelatedChannelId::new(desk_id)),
                trigger: TriggerRef::new(
                    company,
                    TriggerId::new(Uuid::new_v4()),
                    TriggerSource::Manual,
                )
                .unwrap(),
                correlation_id: CorrelationId::new(),
                binding_id: WorkflowBindingId::new(binding_id),
                idempotency_key: IdempotencyKey::parse(format!("bw-run-{}", Uuid::new_v4()))
                    .unwrap(),
                input: json!({
                    "message": "check invoice",
                    "source_message": Uuid::new_v4().to_string(),
                    "subject": "Invoice",
                    "sender": "customer@example.test"
                }),
                rerun_of: None,
                delivery_policy: DeliveryPolicy::Deliver,
                expected_binding_revision: None,
                admission_claim: None,
            })
            .await
            .unwrap();
        let AdmissionResult::Created(run_id) = admitted else {
            panic!("unexpected admission outcome: {admitted:?}");
        };
        let mut steps = 0;
        loop {
            steps += 1;
            assert!(steps < 30, "workflow did not finish");
            let state: String = sqlx::query_scalar(
                "SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2",
            )
            .bind(f.company)
            .bind(run_id.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
            if state == "succeeded" {
                executed += 1;
                break;
            }
            assert_ne!(state, "failed", "workflow run failed");
            let polled = p.poll_work(None, 32).await.unwrap();
            if let Some(candidate) = polled
                .candidates
                .into_iter()
                .find(|c| c.scope.run == run_id)
            {
                worker.process(candidate, &shutdown).await.unwrap();
            } else {
                let jobs: Vec<(Uuid, Uuid)> = sqlx::query_as(
                    "SELECT execution.id, job.id \
                     FROM workflow_executions AS execution \
                     JOIN background_tasks AS job ON job.workflow_execution_id = execution.id \
                     WHERE execution.run_id = $1 AND job.status = 'pending'",
                )
                .bind(run_id.as_uuid())
                .fetch_all(p.pool())
                .await
                .unwrap();
                if let Some((exec_id, job_id)) = jobs.into_iter().next() {
                    worker
                        .process(
                            PollCandidate {
                                scope: ActivationRequest {
                                    company,
                                    run: RunId::new(run_id.as_uuid()),
                                    execution: ExecutionId::new(exec_id),
                                    job: WorkflowJobId(job_id),
                                },
                                work: PollWork::Job,
                            },
                            &shutdown,
                        )
                        .await
                        .unwrap();
                } else {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }
    }
    executed
}

#[tokio::test]
async fn blueprint_agent_procedure_rules_toggle_local_agent_and_guardrails() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root_id, billing_id) = team(&f).await;
    let support_id = DepartmentId::new(f.persistence.test_unit(f.company, "support").await);
    let billing_child_id = DepartmentId::new(
        sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO departments (id, company_id, parent_id, slug, name, created_by) \
             VALUES ($1, $2, $3, 'billing-sub', 'Billing Sub', $4) RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(f.company)
        .bind(billing_id.as_uuid())
        .bind(json!({"actor_type":"system","actor_id":null,"actor_name":"Test"}))
        .fetch_one(f.persistence.pool())
        .await
        .unwrap(),
    );

    let (http_origin, _hits) = start_http_server("eu").await;
    let mcp = mcp_server(McpCall::Json).await;
    setup_http_connection(&f, root_id, "stripe-eu", &http_origin).await;
    setup_mcp_connection(&f, root_id, "hubspot", &mcp.url).await;

    // Seed agents: builder in billing, helper (with channel.call) in billing, outsider in support,
    // and privileged agent (with create_agent) in billing.
    let builder_key = seed_agent(&f, billing_id, "builder-agent", &[]).await;
    let _helper_key = seed_agent(
        &f,
        billing_id,
        "billing-helper",
        &[AgentBuiltinTool::ChannelCall],
    )
    .await;
    let _outsider_key = seed_agent(&f, support_id, "support-outsider", &[]).await;
    let _priv_key = seed_agent(
        &f,
        billing_id,
        "priv-agent",
        &[AgentBuiltinTool::CreateAgent],
    )
    .await;

    let agent_origin = Origin::Agent {
        own_unit: billing_id,
        selected_agents: vec![builder_key],
    };

    // 1. Toggle OFF (default): carried procedure refused with ProcedureSource.
    let proc_id = Uuid::new_v4();
    let valid_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: Billing Flow\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n",
        src = indented(&slot_http_mcp_yaml(proc_id, "eu"), 8),
    );
    let (res_off, _, _) = plan_with_origin(&f, billing_id, &valid_doc, &agent_origin).await;
    let err_off = res_off.expect_err("toggle off must refuse carried procedure");
    assert!(
        err_off
            .list
            .iter()
            .any(|r| r.code == RefusalCode::ProcedureSource),
        "{err_off:?}"
    );

    // 2. Toggle ON: valid slot-based HTTP/MCP procedure plans cleanly & audit summary is populated.
    set_allow_agent_procedures(&f, true).await;
    let (res_on, inputs_on, _) = plan_with_origin(&f, billing_id, &valid_doc, &agent_origin).await;
    assert!(res_on.is_ok(), "toggle on must plan cleanly: {res_on:?}");
    let audit = &inputs_on
        .carried
        .iter()
        .find(|c| c.id == proc_id)
        .unwrap()
        .compiled
        .as_ref()
        .unwrap()
        .audit;
    assert!(audit.step_kinds.contains("http.request"));
    assert!(audit.step_kinds.contains("mcp.call"));
    assert_eq!(audit.http_operations.len(), 1);
    assert_eq!(audit.http_operations[0].connection_slug, "stripe-eu");
    assert_eq!(audit.mcp_operations.len(), 1);
    assert_eq!(audit.mcp_operations[0].connection_slug, "hubspot");
    assert!(!audit.has_human_gate);

    // 3. `local_agent.run` refused for agents with agent reason, compiles for persons.
    let local_id = Uuid::new_v4();
    let local_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {local_id}\n      \
         title: Local Runner\n      source: |\n{src}",
        src = indented(&local_agent_yaml(local_id), 8),
    );
    let (local_agent_res, _, _) = plan_with_origin(&f, billing_id, &local_doc, &agent_origin).await;
    let local_err = local_agent_res.expect_err("local_agent.run must be refused for agents");
    assert!(
        local_err.list.iter().any(|r| {
            r.code == RefusalCode::Invalid
                && r.message.contains("workflow.unsupported_step")
                && r.message.contains("not available to an agent's blueprint")
                && r.message.contains("/steps/run_local/type")
        }),
        "{local_err:?}"
    );
    let (local_person_res, _, _) =
        plan_with_origin(&f, billing_id, &local_doc, &Origin::Person).await;
    assert!(
        local_person_res.is_ok(),
        "local_agent.run must still compile for persons: {local_person_res:?}"
    );

    // 4. Transitive child workflow (`workflow.call`) wrapping `local_agent.run` is also refused for agents (F1).
    let applied_local = apply_with_origin(
        &f,
        billing_id,
        &local_doc,
        ApplyOrigin::Person,
        "person-local-child",
    )
    .await
    .expect("person publishes local_agent.run child");
    assert!(!applied_local.operations.is_empty());
    let local_version: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_versions WHERE company_id = $1 AND workflow_id = $2",
    )
    .bind(f.company)
    .bind(local_id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    let wrapper_id = Uuid::new_v4();
    let wrapper_yaml = format!(
        "format_version: 1\nworkflow_id: \"{wrapper_id}\"\ninput_schema: {{type: object}}\n\
         parameter_schema: {{type: object, additionalProperties: false}}\noutput_schema: {{type: object}}\n\
         resources: []\nentry: call_child\nsteps:\n  call_child:\n    type: workflow.call\n    \
         child_workflow_id: \"{local_id}\"\n    child_version_id: \"{local_version}\"\n    \
         with:\n      input: {{literal: {{}}}}\n    routes: {{success: $end}}\n\
         limits: {{max_steps: 10, max_context_bytes: 32768}}\n"
    );
    let wrapper_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {wrapper_id}\n      \
         title: Wrapper\n      source: |\n{src}",
        src = indented(&wrapper_yaml, 8),
    );
    let (wrap_res, _, _) = plan_with_origin(&f, billing_id, &wrapper_doc, &agent_origin).await;
    let wrap_err =
        wrap_res.expect_err("transitive local_agent.run child must be refused for agents");
    assert!(
        wrap_err
            .list
            .iter()
            .any(|r| r.message.contains("workflow.unsupported_step")
                && r.message.contains("not available to an agent's blueprint")),
        "{wrap_err:?}"
    );

    // 5. Audit summary captures `channel.call` on an invoked in-subtree helper agent.
    let helper_proc_id = Uuid::new_v4();
    let helper_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {helper_proc_id}\n      \
         title: Uses Helper\n      source: |\n{src}",
        src = indented(&agent_step_yaml(helper_proc_id, "billing-helper"), 8),
    );
    let (helper_res, helper_inputs, _) =
        plan_with_origin(&f, billing_id, &helper_doc, &agent_origin).await;
    assert!(helper_res.is_ok(), "{helper_res:?}");
    let helper_audit = &helper_inputs
        .carried
        .iter()
        .find(|c| c.id == helper_proc_id)
        .unwrap()
        .compiled
        .as_ref()
        .unwrap()
        .audit;
    assert!(
        helper_audit
            .desk_calls
            .iter()
            .any(|c| c.via_agent.as_deref() == Some("billing-helper")),
        "audit must list channel.call desk call capability: {:?}",
        helper_audit.desk_calls
    );

    // 5b. Same-blueprint `CreateAgent` with `channel.call` invoked by a carried procedure
    //     is caught via `effective_desk_calls` in preview (F5).
    let planned_caller_proc = Uuid::new_v4();
    let planned_caller_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  agents:\n    - slug: planned-caller\n      \
         name: Planned Caller\n      prompt: Call billing desk.\n      tools:\n        \
         - builtin: channel.call\n  procedures:\n    - id: {planned_caller_proc}\n      \
         title: Uses Planned Caller\n      source: |\n{src}",
        src = indented(&agent_step_yaml(planned_caller_proc, "planned-caller"), 8),
    );
    let (pc_res, pc_inputs, _) =
        plan_with_origin(&f, billing_id, &planned_caller_doc, &agent_origin).await;
    let pc_change = pc_res.expect("same-blueprint agent with channel.call plans cleanly");
    let pc_audit = &pc_inputs
        .carried
        .iter()
        .find(|c| c.id == planned_caller_proc)
        .unwrap()
        .compiled
        .as_ref()
        .unwrap()
        .audit;
    let merged_calls = preview::effective_desk_calls(pc_audit, &pc_change.steps, &pc_inputs);
    assert!(
        merged_calls
            .iter()
            .any(|c| c.via_agent.as_deref() == Some("planned-caller")),
        "effective_desk_calls must capture same-blueprint CreateAgent channel.call: {merged_calls:?}"
    );

    // 6. `agent.run` guardrails: Builder (SelfChange), outside-unit agent (OutsideRunUnit),
    //    provisioning-tool agent (ProvisioningGrant), and role-based agent selection (Invalid).
    let check_refused = |slug: &str, expected: RefusalCode| {
        let id = Uuid::new_v4();
        let doc = format!(
            "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {id}\n      \
             title: Guardrail\n      source: |\n{src}",
            src = indented(&agent_step_yaml(id, slug), 8),
        );
        (doc, expected)
    };
    for (doc, expected) in [
        check_refused("builder-agent", RefusalCode::SelfChange),
        check_refused("support-outsider", RefusalCode::OutsideRunUnit),
        check_refused("priv-agent", RefusalCode::ProvisioningGrant),
    ] {
        let (res, _, _) = plan_with_origin(&f, billing_id, &doc, &agent_origin).await;
        let err = res.expect_err("guardrail must refuse");
        assert!(
            err.list.iter().any(|r| r.code == expected),
            "expected {expected:?}, got {err:?}"
        );
    }

    let role_id = Uuid::new_v4();
    let role_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {role_id}\n      \
         title: Role Agent\n      source: |\n{src}",
        src = indented(&role_agent_step_yaml(role_id), 8),
    );
    let (role_res, _, _) = plan_with_origin(&f, billing_id, &role_doc, &agent_origin).await;
    let role_err = role_res.expect_err("with.role agent step must be refused for agents");
    assert!(
        role_err
            .list
            .iter()
            .any(|r| r.code == RefusalCode::Invalid
                && r.message.contains("select agents by unit role")),
        "{role_err:?}"
    );

    // 7. Shared procedure update: active binding on an unnamed inside-subtree child succeeds (F4),
    //    while active binding on an outside-target desk (`support`) refuses with OutsideTarget.
    let shared_id = Uuid::new_v4();
    let create_shared = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {shared_id}\n      \
         title: Shared Flow\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n  \
         units:\n    - slug: billing-sub\n      desks:\n        - slug: sub-desk\n          \
         name: Sub Desk\n          bindings:\n            - procedure: {{id: {shared_id}}}\n              \
         resources:\n                billing: {{http: stripe-eu}}\n                crm: {{mcp: hubspot}}\n",
        src = indented(&slot_http_mcp_yaml(shared_id, "v1"), 8),
    );
    apply_with_origin(
        &f,
        billing_id,
        &create_shared,
        ApplyOrigin::Person,
        "create-shared-sub",
    )
    .await
    .expect("create shared procedure bound in billing-sub");
    // Update without naming `billing-sub` in the document (unnamed descendant inside target -> succeeds!).
    let update_shared = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {shared_id}\n      \
         title: Shared Flow v2\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n",
        src = indented(&slot_http_mcp_yaml(shared_id, "v2"), 8),
    );
    let (sub_update_res, _, _) =
        plan_with_origin(&f, billing_id, &update_shared, &agent_origin).await;
    assert!(
        sub_update_res.is_ok(),
        "unnamed inside-subtree active binding must allow update: {sub_update_res:?}"
    );
    // Now also bind `shared_id` actively on a desk in `support` (outside `billing` target).
    let bind_support = format!(
        "format_version: 1\nunit:\n  slug: support\n  desks:\n    - slug: support-desk\n      \
         name: Support Desk\n      bindings:\n        - procedure: {{id: {shared_id}}}\n          \
         resources:\n            billing: {{http: stripe-eu}}\n            crm: {{mcp: hubspot}}\n"
    );
    apply_with_origin(
        &f,
        support_id,
        &bind_support,
        ApplyOrigin::Person,
        "bind-shared-support",
    )
    .await
    .expect("bind shared procedure on support desk");
    let (outside_update_res, _, _) =
        plan_with_origin(&f, billing_id, &update_shared, &agent_origin).await;
    let outside_err =
        outside_update_res.expect_err("active binding outside target subtree must refuse update");
    assert!(
        outside_err
            .list
            .iter()
            .any(|r| r.code == RefusalCode::OutsideTarget),
        "{outside_err:?}"
    );

    // 8. Per-apply byte cap (>16 KiB) and procedure count cap (>4) both refuse with TooLarge.
    let big_id = Uuid::new_v4();
    let padding = "a".repeat(17 * 1024);
    let big_yaml = format!(
        "format_version: 1\nworkflow_id: \"{big_id}\"\n# {padding}\ninput_schema: {{type: object}}\n\
         parameter_schema: {{type: object, additionalProperties: false}}\noutput_schema: {{type: string}}\n\
         resources: []\nentry: done\nsteps:\n  done:\n    type: data.map\n    with:\n      value: {{literal: ok}}\n      \
         output_schema: {{literal: {{type: string, maxLength: 16}}}}\n    routes: {{success: $end}}\n\
         limits: {{max_steps: 10, max_context_bytes: 32768}}\n"
    );
    let big_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {big_id}\n      \
         title: Huge\n      source: |\n{src}",
        src = indented(&big_yaml, 8),
    );
    let (big_res, _, _) = plan_with_origin(&f, billing_id, &big_doc, &agent_origin).await;
    let big_err = big_res.expect_err("oversized agent procedure must refuse");
    assert!(
        big_err.list.iter().any(|r| r.code == RefusalCode::TooLarge),
        "{big_err:?}"
    );

    let mut five_procs = String::from("format_version: 1\nunit:\n  slug: team\n  procedures:\n");
    for idx in 0..5 {
        let id = Uuid::new_v4();
        let yaml = format!(
            "format_version: 1\nworkflow_id: \"{id}\"\ninput_schema: {{type: object}}\n\
             parameter_schema: {{type: object, additionalProperties: false}}\noutput_schema: {{type: string}}\n\
             resources: []\nentry: s\nsteps:\n  s:\n    type: data.map\n    with:\n      value: {{literal: \"p{idx}\"}}\n      \
             output_schema: {{literal: {{type: string, maxLength: 16}}}}\n    routes: {{success: $end}}\n\
             limits: {{max_steps: 10, max_context_bytes: 32768}}\n"
        );
        five_procs.push_str(&format!(
            "    - id: {id}\n      title: Proc {idx}\n      source: |\n{}",
            indented(&yaml, 8)
        ));
    }
    let (five_res, _, _) = plan_with_origin(&f, billing_id, &five_procs, &agent_origin).await;
    let five_err = five_res.expect_err("more than 4 agent procedures must refuse");
    assert!(
        five_err
            .list
            .iter()
            .any(|r| r.code == RefusalCode::TooLarge),
        "{five_err:?}"
    );
    let _ = billing_child_id;
}

#[tokio::test]
async fn blueprint_agent_procedure_rules_competing_toggle_off_races_apply() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root_id, billing_id) = team(&f).await;
    let (http_origin, _hits) = start_http_server("race").await;
    let mcp = mcp_server(McpCall::Json).await;
    setup_http_connection(&f, root_id, "stripe-eu", &http_origin).await;
    setup_mcp_connection(&f, root_id, "hubspot", &mcp.url).await;
    let builder_key = seed_agent(&f, billing_id, "race-builder", &[]).await;

    set_allow_agent_procedures(&f, true).await;
    let proc_id = Uuid::new_v4();
    let doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: Race Flow\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n  \
         desks:\n    - slug: race-desk\n      name: Race Desk\n      bindings:\n        \
         - procedure: {{id: {proc_id}}}\n          resources:\n            \
         billing: {{http: stripe-eu}}\n            crm: {{mcp: hubspot}}\n",
        src = indented(&slot_http_mcp_yaml(proc_id, "race"), 8),
    );
    let origin = ApplyOrigin::Agent(AgentProposal {
        run: Uuid::new_v4(),
        invocation: Uuid::new_v4(),
        proposer: builder_key.principal,
        proposer_label: "Race Builder".into(),
        own_unit: billing_id,
        selected_agents: vec![builder_key],
    });
    let blueprint = parse(doc.as_bytes(), Encoding::Yaml).unwrap();
    let (planned, _, doc_digest) =
        plan_with_origin(&f, billing_id, &doc, &origin.plan_origin()).await;
    let change = planned.expect("plan succeeds while toggle is true");

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let p_toggle = Arc::new(f.persistence.clone());
    let p_apply = f.persistence.clone();
    let company_id = f.company;
    let owner_id = f.owner;

    let b1 = Arc::clone(&barrier);
    let toggle_task = async move {
        let companies = CompanyUseCases::new(p_toggle.clone());
        let stored = CompanyPersistence::get_by_id(p_toggle.as_ref(), company_id)
            .await
            .unwrap()
            .unwrap();
        b1.wait().await;
        companies
            .update_company_for_user(
                owner_id,
                company_id,
                CompanyWrite {
                    name: stored.name,
                    slug: stored.slug.to_string(),
                    channel_defaults: stored.channel_defaults,
                    allow_agent_procedures: false,
                    avatar_url: stored.avatar_url,
                },
            )
            .await
            .unwrap();
    };

    let b2 = Arc::clone(&barrier);
    let apply_task = async move {
        let templates = crate::adapters::persistence::test_support::provisioning_templates();
        let applier = PostgresBlueprintApply::new(p_apply, templates);
        b2.wait().await;
        applier
            .apply(ApplyCommand {
                company: CompanyId::new(company_id),
                actor: WorkflowActor::authenticated(owner_id).unwrap(),
                target: billing_id,
                blueprint,
                document_digest: doc_digest,
                plan_digest: change.plan_digest,
                key: "race-toggle-off".into(),
                spam: SpamScanning::Available,
                origin,
            })
            .await
            .unwrap()
    };

    let ((), apply_outcome) = tokio::join!(toggle_task, apply_task);
    let proc_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(proc_id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    let desk_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM addresses \
         WHERE company_id = $1 AND target_kind = 'desk' AND slug = 'race-desk'",
    )
    .bind(f.company)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    match apply_outcome {
        Ok(_) => assert_eq!((proc_count, desk_count), (1, 1)),
        Err(ApplyRefusal::Refused(refusals)) => {
            assert!(
                refusals
                    .list
                    .iter()
                    .any(|r| r.code == RefusalCode::ProcedureSource),
                "{refusals:?}"
            );
            assert_eq!((proc_count, desk_count), (0, 0));
        }
        other => panic!("unexpected competing race outcome: {other:?}"),
    }

    // Deterministic companion check: plan while toggle is ON, owner turns toggle OFF before
    // apply runs -> re-plan inside apply's company lock refuses with ProcedureSource and writes
    // zero rows (guarantees exercising the post-plan toggle-off refusal branch on every run).
    set_allow_agent_procedures(&f, true).await;
    let det_proc_id = Uuid::new_v4();
    let det_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {det_proc_id}\n      \
         title: Deterministic Toggle Off Flow\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n  \
         desks:\n    - slug: det-off-desk\n      name: Det Off Desk\n      bindings:\n        \
         - procedure: {{id: {det_proc_id}}}\n          resources:\n            \
         billing: {{http: stripe-eu}}\n            crm: {{mcp: hubspot}}\n",
        src = indented(&slot_http_mcp_yaml(det_proc_id, "det-off"), 8),
    );
    let det_origin = ApplyOrigin::Agent(AgentProposal {
        run: Uuid::new_v4(),
        invocation: Uuid::new_v4(),
        proposer: builder_key.principal,
        proposer_label: "Race Builder".into(),
        own_unit: billing_id,
        selected_agents: vec![builder_key],
    });
    let det_blueprint = parse(det_doc.as_bytes(), Encoding::Yaml).unwrap();
    let (det_planned, _, det_doc_digest) =
        plan_with_origin(&f, billing_id, &det_doc, &det_origin.plan_origin()).await;
    let det_change = det_planned.expect("plan succeeds while toggle is true");
    set_allow_agent_procedures(&f, false).await;

    let det_templates = crate::adapters::persistence::test_support::provisioning_templates();
    let det_applier = PostgresBlueprintApply::new(f.persistence.clone(), det_templates);
    let det_outcome = det_applier
        .apply(ApplyCommand {
            company: CompanyId::new(f.company),
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            target: billing_id,
            blueprint: det_blueprint,
            document_digest: det_doc_digest,
            plan_digest: det_change.plan_digest,
            key: "det-toggle-off".into(),
            spam: SpamScanning::Available,
            origin: det_origin,
        })
        .await
        .unwrap();
    match det_outcome {
        Err(ApplyRefusal::Refused(refusals)) => {
            assert!(
                refusals
                    .list
                    .iter()
                    .any(|r| r.code == RefusalCode::ProcedureSource),
                "{refusals:?}"
            );
        }
        other => panic!("expected ProcedureSource refusal after toggle-off, got: {other:?}"),
    }
    let det_proc_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(det_proc_id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    let det_desk_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM addresses \
         WHERE company_id = $1 AND target_kind = 'desk' AND slug = 'det-off-desk'",
    )
    .bind(f.company)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    assert_eq!((det_proc_count, det_desk_count), (0, 0));
}

#[tokio::test]
async fn blueprint_agent_activation_paused_by_default_refuses_true_and_tracks_live_switches() {
    let Some(mut f) = Departments::new().await else {
        return;
    };
    with_cipher(&mut f);
    let (root_id, billing_id) = team(&f).await;
    let (http_origin, http_hits) = start_http_server("act").await;
    let mcp = mcp_server(McpCall::Json).await;
    setup_http_connection(&f, root_id, "stripe-eu", &http_origin).await;
    setup_mcp_connection(&f, root_id, "hubspot", &mcp.url).await;
    let builder_key = seed_agent(&f, billing_id, "act-builder", &[]).await;
    set_allow_agent_procedures(&f, true).await;

    let agent_origin_val = Origin::Agent {
        own_unit: billing_id,
        selected_agents: vec![builder_key],
    };
    let agent_apply_origin = || {
        ApplyOrigin::Agent(AgentProposal {
            run: Uuid::new_v4(),
            invocation: Uuid::new_v4(),
            proposer: builder_key.principal,
            proposer_label: "Act Builder".into(),
            own_unit: billing_id,
            selected_agents: vec![builder_key],
        })
    };

    let proc_id = Uuid::new_v4();
    // 1. Explicit `active: true` on a new binding to a carried procedure -> refused with AgentActivation.
    let explicit_active_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: Billing Flow\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n  \
         desks:\n    - slug: billing-eu\n      name: Billing EU\n      bindings:\n        \
         - procedure: {{id: {proc_id}}}\n          active: true\n          resources:\n            \
         billing: {{http: stripe-eu}}\n            crm: {{mcp: hubspot}}\n",
        src = indented(&slot_http_mcp_yaml(proc_id, "v1"), 8),
    );
    let (res_active, _, _) =
        plan_with_origin(&f, billing_id, &explicit_active_doc, &agent_origin_val).await;
    let err_active = res_active.expect_err("explicit active: true must be refused");
    assert!(
        err_active
            .list
            .iter()
            .any(|r| { r.code == RefusalCode::AgentActivation && r.path.ends_with(".active") }),
        "{err_active:?}"
    );

    // 2. Omitted `active` on agent plan creates the binding PAUSED; message produces 0 runs & 0 hits.
    let omitted_active_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: Billing Flow\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n  \
         desks:\n    - slug: billing-eu\n      name: Billing EU\n      bindings:\n        \
         - procedure: {{id: {proc_id}}}\n          resources:\n            \
         billing: {{http: stripe-eu}}\n            crm: {{mcp: hubspot}}\n",
        src = indented(&slot_http_mcp_yaml(proc_id, "v1"), 8),
    );
    // Person's own plan with the exact same omitted `active` still defaults to active: true!
    let (person_plan, _, _) =
        plan_with_origin(&f, billing_id, &omitted_active_doc, &Origin::Person).await;
    let person_change = person_plan.expect("person plan succeeds");
    assert!(
        person_change.steps.iter().any(|s| matches!(
            s.operation,
            crate::application::blueprint::operation::Operation::CreateBinding { active: true, .. }
        )),
        "person plan must keep active omitted -> true"
    );

    apply_with_origin(
        &f,
        billing_id,
        &omitted_active_doc,
        agent_apply_origin(),
        "agent-create-paused",
    )
    .await
    .expect("agent apply succeeds with paused binding");

    let (desk_id, binding_id, active_flag, state_rev): (Uuid, Uuid, bool, i64) = sqlx::query_as(
        "SELECT binding.channel_id, binding.id, binding.active, binding.state_revision \
         FROM workflow_bindings AS binding \
         JOIN addresses AS address \
           ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
          AND address.target_kind = 'desk' \
         WHERE binding.company_id = $1 AND address.slug = 'billing-eu'",
    )
    .bind(f.company)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    assert!(
        !active_flag,
        "new agent-published binding must start paused"
    );
    let runs_while_paused =
        run_desk_message(&f, desk_id, std::slice::from_ref(&http_origin), &mcp.url).await;
    assert_eq!(runs_while_paused, 0);
    assert_eq!(http_hits.load(Ordering::SeqCst), 0);

    // 3. Existing paused binding + changed procedure + explicit `active: true` -> refused with AgentActivation.
    let paused_upgrade_active = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: Billing Flow v2\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n  \
         desks:\n    - slug: billing-eu\n      name: Billing EU\n      bindings:\n        \
         - procedure: {{id: {proc_id}}}\n          active: true\n          resources:\n            \
         billing: {{http: stripe-eu}}\n            crm: {{mcp: hubspot}}\n",
        src = indented(&slot_http_mcp_yaml(proc_id, "v2"), 8),
    );
    let (res_paused_act, _, _) =
        plan_with_origin(&f, billing_id, &paused_upgrade_active, &agent_origin_val).await;
    assert!(
        res_paused_act
            .expect_err("activating paused binding on changed procedure must refuse")
            .list
            .iter()
            .any(|r| r.code == RefusalCode::AgentActivation)
    );

    // 4. Later agent plan leaving the procedure UNCHANGED MAY set `active: true`.
    let (res_unchanged_act, _, _) =
        plan_with_origin(&f, billing_id, &explicit_active_doc, &agent_origin_val).await;
    assert!(
        res_unchanged_act.is_ok(),
        "unchanged procedure may be activated in a follow-up agent plan: {res_unchanged_act:?}"
    );

    // 5. Desk manager activates via BindingService::activate -> next message runs and hits HTTP + MCP.
    let bindings = BindingService::new(
        LifecycleAuthorizer::new(
            f.persistence.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
        ),
        f.persistence.clone(),
        f.persistence.clone(),
        f.persistence.clone(),
    );
    bindings
        .activate(SetBindingActivity {
            target: BindingTarget {
                company: CompanyId::new(f.company),
                actor: WorkflowActor::authenticated(f.owner).unwrap(),
                binding: WorkflowBindingId::new(binding_id),
            },
            expected: crate::domain::workflow::BindingStateRevision::new(state_rev as u64).unwrap(),
        })
        .await
        .expect("desk manager activates binding");
    let runs_after_activate =
        run_desk_message(&f, desk_id, std::slice::from_ref(&http_origin), &mcp.url).await;
    assert_eq!(runs_after_activate, 1);
    assert_eq!(http_hits.load(Ordering::SeqCst), 1);

    // 6. Agent plan updating the procedure whose binding is LIVE keeps it active and records
    //    `live_desk_switches` + preview callout naming `billing-eu` and `version 1`.
    let live_upgrade_doc = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: Billing Flow v2\n      source: |\n{src}      operations:\n        \
         - slot: billing\n          http: {{connection: stripe-eu, operation: http.request}}\n        \
         - slot: crm\n          mcp: {{connection: hubspot, operation: {MCP_TOOL}}}\n  \
         desks:\n    - slug: billing-eu\n      name: Billing EU\n      bindings:\n        \
         - procedure: {{id: {proc_id}}}\n          resources:\n            \
         billing: {{http: stripe-eu}}\n            crm: {{mcp: hubspot}}\n",
        src = indented(&slot_http_mcp_yaml(proc_id, "v2"), 8),
    );
    let (live_plan, live_inputs, live_digest) =
        plan_with_origin(&f, billing_id, &live_upgrade_doc, &agent_origin_val).await;
    let live_change = live_plan.expect("updating procedure with live binding plans cleanly");
    assert_eq!(live_change.live_desk_switches.len(), 1);
    assert_eq!(
        live_change.live_desk_switches[0].desk_slug.as_str(),
        "billing-eu"
    );
    assert_eq!(live_change.live_desk_switches[0].from_version_number, 1);
    let viewer = plan::Viewer {
        managed: [root_id, billing_id].into_iter().collect(),
        owner: true,
        company_admin: true,
        principal: live_inputs.actor,
    };
    let preview = preview::view(Ok(live_change), live_digest, &live_inputs, &viewer).unwrap();
    let callouts_all: Vec<&str> = preview
        .operations
        .iter()
        .filter_map(|op| op["callouts"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        callouts_all.iter().any(|note| {
            note.contains(
                "Live desk `billing-eu` switches from version 1 to this change on approval",
            )
        }),
        "preview callouts must name live desk switch: {callouts_all:?}"
    );

    // Explicitly pausing (`active: false`) on the same upgrade must NOT record a live_desk_switch (F6).
    let live_pause_doc = live_upgrade_doc.replace(
        "          resources:",
        "          active: false\n          resources:",
    );
    let (pause_plan, _, _) =
        plan_with_origin(&f, billing_id, &live_pause_doc, &agent_origin_val).await;
    assert!(
        pause_plan.unwrap().live_desk_switches.is_empty(),
        "pausing a live binding must not emit a live-desk switch"
    );

    // Apply the live upgrade: binding stays active and runs v2!
    apply_with_origin(
        &f,
        billing_id,
        &live_upgrade_doc,
        agent_apply_origin(),
        "agent-live-upgrade",
    )
    .await
    .expect("live upgrade applies cleanly");
    let still_active: bool = sqlx::query_scalar(
        "SELECT active FROM workflow_bindings WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(binding_id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    assert!(
        still_active,
        "live binding must stay active after approved upgrade"
    );
    let runs_v2 = run_desk_message(&f, desk_id, &[http_origin], &mcp.url).await;
    assert_eq!(runs_v2, 1);
    assert_eq!(http_hits.load(Ordering::SeqCst), 2);
}
