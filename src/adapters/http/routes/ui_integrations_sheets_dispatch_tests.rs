//! Database-backed focused proof for Phase 4 of `plan/.archive/google-sheets/README.md`
//! (`sheets_dispatch_` prefix):
//! - P4-AC1: frozen `operation_digest` and approval `proposal["sheets_target"]` identity,
//!   stale approval refusal after target/policy change, gateway wire-ID mismatch refusal,
//!   server schema drift (`CatalogChanged`), and revocation during OAuth token refresh;
//! - P4-AC2: reviewed result envelope & downstream `/steps/read_leads/output/structuredContent/values`,
//!   valid empty range with explicit `{default: ..., fallback: {literal: []}}`, malformed cell /
//!   missing write proof / mismatched `spreadsheetId` refusal, definitive `isError: true`
//!   (`mcp.tool_error` with 0 retries), and spoofed `_meta["openbot/sheetsError"]` rejection;
//! - P4-AC3: `-32021` (`MissingRequiredClientCapability`) -> `failed` (`mcp.interaction_required`,
//!   0 retries, NOT `waiting (reconciliation)`), HTTP 429 (pre-dispatch and post-entry) ->
//!   `mcp.quota_exceeded`, pre-dispatch 401 -> `mcp.authentication_rejected`, transient 503 on
//!   read-only `get_values` -> fresh-session single retry succeeds, cancellation stops cleanly;
//! - P4-AC4: two competing workers claiming one action -> 1 outbound dispatch, two independent
//!   simultaneous appends both succeed, lost write response after server records row ->
//!   `waiting (reconciliation)` (`PossibleDispatchExists`) with 0 automatic reappends, successful
//!   first write survives later step failure, and Sheets write vs read-only rerun classification +
//!   reconciliation recovery copy.
use super::gmail_reply_tests::Api;
use super::*;
use crate::{
    adapters::{
        mcp::preparation_test_server::{SheetsReply, Stage},
        persistence::workflow::mcp::McpPublicationSelection,
    },
    application::{
        integrations::{
            manifests::SHEETS_MCP_ENDPOINT,
            sheets::{GoogleSheetGrant, SheetsInvocationEvidence},
        },
        workflow::{
            lifecycle::{
                BindingTarget as WorkflowBindingTarget, ConfigureBinding, DefinitionTarget,
                DraftContent, PublishDraft, SaveDraft, SetBindingActivity,
            },
            reads::{GOOGLE_RERUN_REFUSAL, RunRerun},
            *,
        },
    },
    domain::{
        integrations::{
            CancellationId, CorrelationId as IntegrationCorrelationId, DispatchId,
            HostAuthorityReference, OperationId, SpreadsheetId,
            authority::{AuthorizationSnapshot, HostAuthorityFacts, InvocationKind},
        },
        workflow::{CompanyId, TypeName},
    },
    entities::mcp::McpToolName,
};
use serde_json::Value;

const FILE_A: &str = "1ExampleLeads_AaBbCcDdEeFf0123456789";
const FILE_B: &str = "1ExampleReports_XxYyZz9876543210";

struct TestAllowAuthority;

#[async_trait::async_trait]
impl DispatchAuthority for TestAllowAuthority {
    async fn check(
        &self,
        invocation: &AuthorizedInvocation,
        gate: &dyn CredentialDispatchGate,
    ) -> crate::domain::integrations::IntegrationResult<()> {
        let host = HostAuthorityFacts {
            owner_is_member: true,
            connection_enabled: true,
            action_authorized: true,
            server_created_provenance: true,
            kind: InvocationKind::DeterministicMcp,
            connection_revision: invocation.authorization.connection_revision,
            catalog_revision: invocation.authorization.catalog_revision,
        };
        gate.check(invocation, host).await
    }
}

struct TestNoopDispatch;

#[async_trait::async_trait]
impl BusinessDispatch for TestNoopDispatch {
    async fn dispatch(
        &self,
        _invocation: &AuthorizedInvocation,
        _call: &dyn PreparedBusinessCall,
    ) -> crate::domain::integrations::IntegrationResult<ExecutionOutcome> {
        panic!("wire-ID mismatch must fail closed before business dispatch");
    }
}

fn sheet_grant(id: &str, tool: &str) -> GoogleSheetGrant {
    GoogleSheetGrant {
        spreadsheet_id: SpreadsheetId::parse(id).unwrap(),
        tool: McpToolName::try_from(tool.to_owned()).unwrap(),
    }
}

fn valid_append_reply(id: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": "Appended 1 row"}],
        "structuredContent": {"content": {
            "spreadsheetId": id,
            "updates": {
                "spreadsheetId": id,
                "updatedRange": "Leads!A2:B2",
                "updatedRows": 1,
                "updatedColumns": 2,
                "updatedCells": 2
            }
        }},
        "isError": false
    })
}

fn valid_get_values_reply(rows: Value) -> Value {
    json!({
        "content": [{"type": "text", "text": "Read values"}],
        "structuredContent": {
            "range": "Leads!A2:B101",
            "majorDimension": "ROWS",
            "values": rows
        },
        "isError": false
    })
}

async fn connect_and_verify(
    journey: &Journey,
    files: &[(&'static str, &'static str)],
) -> ConnectedAccount {
    journey.server.install_sheets_fixture(files.iter().copied());
    let account = journey.account().await;
    let ids: Vec<_> = files
        .iter()
        .map(|(id, _)| SpreadsheetId::parse(*id).unwrap())
        .collect();
    journey
        .env
        .integrations
        .verify_google_spreadsheets(
            &journey.owner,
            account.id,
            account.authorization_revision,
            ids,
            ConnectWork {
                deadline: chrono::Utc::now() + chrono::Duration::seconds(30),
                cancellation: tokio_util::sync::CancellationToken::new(),
            },
        )
        .await
        .unwrap();
    account
}

async fn install_and_discover(
    journey: &Journey,
    unit_id: Uuid,
    slug: &str,
    account: &ConnectedAccount,
) -> CompanyMcpConnection {
    let installed = journey
        .env
        .mcp_use_cases
        .install_google(
            journey.fixture.owner.id,
            journey.fixture.company.id,
            unit_id,
            journey.app.clone(),
            slug.to_owned().into(),
            McpEndpoint::try_from(SHEETS_MCP_ENDPOINT.to_owned()).unwrap(),
        )
        .await
        .unwrap();
    let prop = journey.proposal(&installed).await;
    journey
        .confirm(prop.id, account, Journey::acceptance())
        .await
        .unwrap();
    journey
        .env
        .mcp_use_cases
        .refresh_google(journey.fixture.member.id, journey.owner.clone(), prop.id)
        .await
        .unwrap()
}

async fn review_and_activate(
    journey: &Journey,
    conn: &CompanyMcpConnection,
    account: &ConnectedAccount,
    tools: &[(&str, bool)],
    sheets: &[(&str, &str)],
) -> CompanyMcpConnection {
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let existing = journey
        .env
        .workflow
        .mcp_operations()
        .reviewed_mcp_operations(
            company,
            actor,
            McpOperationRead {
                connection: conn.id,
                catalog_revision: conn.revision,
                selection: McpOperationSelection::Page { after: None },
            },
        )
        .await
        .unwrap();
    let existing_versions: BTreeMap<String, Uuid> = existing
        .operations
        .into_iter()
        .map(|op| {
            (
                op.operation.tool.contract.name.as_str().to_owned(),
                op.version,
            )
        })
        .collect();
    journey
        .env
        .workflow
        .mcp_operations()
        .review_google_catalog(
            company,
            actor,
            GoogleCatalogReview {
                connection: conn.id,
                catalog_revision: conn.revision,
                tools: tools
                    .iter()
                    .map(|(name, approval)| GoogleToolReview {
                        name: McpToolName::try_from((*name).to_owned()).unwrap(),
                        expected_version: existing_versions.get(*name).copied(),
                        approval_required: *approval,
                    })
                    .collect(),
                sheet_grants: sheets.iter().map(|(id, t)| sheet_grant(id, t)).collect(),
            },
        )
        .await
        .unwrap();
    let reviewed = journey.current(conn.id).await;
    let prop = journey.proposal(&reviewed).await;
    journey
        .env
        .integration_bindings
        .confirm_screened_with_digest(
            journey.owner.clone(),
            prop.id,
            account.id,
            account.authorization_revision,
            Journey::acceptance(),
            prop.policy_digest.clone(),
        )
        .await
        .unwrap();
    journey.current(conn.id).await
}

async fn publish_and_bind(
    journey: &Journey,
    conn: &CompanyMcpConnection,
    workflow_id: WorkflowId,
    slug: &str,
    yaml: &str,
    slot: &str,
    tools: &[&str],
) -> WorkflowBindingId {
    publish_and_bind_with_params(
        journey,
        conn,
        workflow_id,
        slug,
        yaml,
        slot,
        tools,
        json!({}),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn publish_and_bind_with_params(
    journey: &Journey,
    conn: &CompanyMcpConnection,
    workflow_id: WorkflowId,
    slug: &str,
    yaml: &str,
    slot: &str,
    tools: &[&str],
    params: Value,
) -> WorkflowBindingId {
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let selections: Vec<_> = tools
        .iter()
        .map(|tool| McpPublicationSelection {
            slot: ResourceName::parse(slot).unwrap(),
            connection: conn.id,
            tool: TypeName::parse(*tool).unwrap(),
        })
        .collect();
    let defs = journey.env.workflow.definitions(vec![], selections);
    let target = DefinitionTarget {
        company,
        actor,
        workflow: workflow_id,
    };
    let saved = defs
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: format!("Sheets {slug}"),
                description: "Phase 4 dispatch test".into(),
                source: yaml.to_owned(),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-{slug}")).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();

    let binding_id = WorkflowBindingId::new(Uuid::new_v4());
    let btarget = WorkflowBindingTarget {
        company,
        actor,
        binding: binding_id,
    };
    let assoc = RelatedAssociation::Channel(RelatedChannelId::new(journey.fixture.channel));
    let configured = journey
        .env
        .workflow
        .bindings()
        .configure(ConfigureBinding {
            target: btarget,
            expected: None,
            association: assoc,
            version,
            params,
            resources: BTreeMap::from([(
                ResourceName::parse(slot).unwrap(),
                RuntimeResourceId::new(conn.id),
            )]),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    journey
        .env
        .workflow
        .bindings()
        .activate(SetBindingActivity {
            target: btarget,
            expected: configured.revision,
        })
        .await
        .unwrap();
    binding_id
}

async fn owner_reviewers_params(journey: &Journey) -> Value {
    let principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
    )
    .bind(journey.fixture.company.id)
    .bind(journey.fixture.owner.id)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    json!({"reviewers": [{"kind": "principal", "id": principal}]})
}

async fn admit_run(
    journey: &Journey,
    binding_id: WorkflowBindingId,
    key: &str,
    input: Value,
) -> Uuid {
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let assoc = RelatedAssociation::Channel(RelatedChannelId::new(journey.fixture.channel));
    match journey
        .env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: company,
            actor,
            binding_id,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            association: assoc,
            correlation_id: CorrelationId::new(),
            idempotency_key: IdempotencyKey::parse(key).unwrap(),
            input,
            delivery_policy: DeliveryPolicy::InAppOnly,
            history_session: None,
            rerun_of: None,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(run) => run.as_uuid(),
        other => panic!("expected created run, got {other:?}"),
    }
}

async fn run_state_and_failure(
    journey: &Journey,
    run: Uuid,
) -> (String, Option<String>, Option<String>) {
    let pool = journey.env.persistence.pool();
    let (state, waiting_reason): (String, Option<String>) = sqlx::query_as(
        "SELECT state, waiting_reason FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(journey.fixture.company.id)
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap();
    let failure_code: Option<String> = sqlx::query_scalar(
        "SELECT ta.workflow_failure_code
         FROM workflow_executions we
         JOIN background_tasks bt ON bt.company_id = we.company_id AND bt.workflow_execution_id = we.id
         JOIN task_attempts ta ON ta.task_id = bt.id
         WHERE we.company_id=$1 AND we.run_id=$2 AND ta.workflow_failure_code IS NOT NULL
         ORDER BY we.activation DESC, ta.attempt_number DESC
         LIMIT 1",
    )
    .bind(journey.fixture.company.id)
    .bind(run)
    .fetch_optional(pool)
    .await
    .unwrap()
    .flatten();
    (state, waiting_reason, failure_code)
}

async fn action_counts(journey: &Journey, run: Uuid) -> (i64, i64, i64) {
    let pool = journey.env.persistence.pool();
    sqlx::query_as(
        "SELECT
            (SELECT count(*) FROM workflow_action_dispatches WHERE company_id=$1 AND run_id=$2),
            (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1 AND run_id=$2),
            (SELECT count(*) FROM workflow_action_reconciliations WHERE company_id=$1 AND run_id=$2)",
    )
    .bind(journey.fixture.company.id)
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn append_yaml(wf_id: WorkflowId, file_id: &str, range: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: {wf_id}
input_schema:
  type: object
  properties:
    lead_id: {{type: string, minLength: 1, maxLength: 64}}
    company: {{type: string, minLength: 1, maxLength: 200}}
  required: [lead_id, company]
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: true
resources:
  - slot: sales
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Sales leads": "{file_id}"
entry: save_lead
steps:
  save_lead:
    type: mcp.call
    with:
      connection: {{literal: sales}}
      spreadsheet: {{literal: "Sales leads"}}
      tool: {{literal: append_values}}
      arguments:
        object:
          range: {{literal: "{range}"}}
          values:
            array:
              - array:
                  - {{ref: /input/lead_id}}
                  - {{ref: /input/company}}
    routes: {{success: $end}}
limits: {{max_steps: 4, max_context_bytes: 65536}}
"#
    )
}

fn append_with_approval_yaml(wf_id: WorkflowId, file_id: &str, range: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: {wf_id}
input_schema:
  type: object
  properties:
    lead_id: {{type: string, minLength: 1, maxLength: 64}}
    company: {{type: string, minLength: 1, maxLength: 200}}
  required: [lead_id, company]
  additionalProperties: false
parameter_schema:
  type: object
  properties:
    reviewers:
      type: array
      minItems: 1
      items:
        type: object
        properties:
          kind: {{type: string, enum: [principal]}}
          id: {{type: string, format: uuid}}
        required: [kind, id]
        additionalProperties: false
  required: [reviewers]
  additionalProperties: false
output_schema: true
resources:
  - slot: sales
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Sales leads": "{file_id}"
entry: save_lead
steps:
  save_lead:
    type: mcp.call
    with:
      connection: {{literal: sales}}
      spreadsheet: {{literal: "Sales leads"}}
      tool: {{literal: append_values}}
      arguments:
        object:
          range: {{literal: "{range}"}}
          values:
            array:
              - array:
                  - {{ref: /input/lead_id}}
                  - {{ref: /input/company}}
      approval:
        object:
          reviewers: {{ref: /params/reviewers}}
          deadline: {{ref: /run/deadline}}
    routes: {{success: $end}}
limits: {{max_steps: 4, max_context_bytes: 65536}}
"#
    )
}

fn read_only_yaml(wf_id: WorkflowId, file_id: &str, range: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: {wf_id}
input_schema: {{type: object, additionalProperties: false}}
parameter_schema: {{type: object, additionalProperties: false}}
output_schema:
  type: object
  properties:
    rows: {{type: array}}
  required: [rows]
  additionalProperties: false
resources:
  - slot: reporting
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      source: "{file_id}"
entry: read_leads
steps:
  read_leads:
    type: mcp.call
    with:
      connection: {{literal: reporting}}
      spreadsheet: {{literal: source}}
      tool: {{literal: get_values}}
      arguments: {{object: {{range: {{literal: "{range}"}}}}}}
    routes: {{success: summarize}}
  summarize:
    type: data.map
    with:
      value:
        object:
          rows:
            default:
              ref: /steps/read_leads/output/structuredContent/values
              value: {{literal: []}}
      output_schema:
        literal:
          type: object
          properties:
            rows: {{type: array}}
          required: [rows]
          additionalProperties: false
    routes: {{success: $end}}
limits: {{max_steps: 4, max_context_bytes: 131072}}
"#
    )
}

async fn review_decision(journey: &Journey, api: &Api, run: Uuid) -> (String, Value) {
    let pool = journey.env.persistence.pool();
    let decision: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id=$1 AND run_id=$2 AND subject_kind='action_approval'",
    )
    .bind(journey.fixture.company.id)
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap();
    let path = format!("/workflow-decisions/{decision}");
    let review = api.request("GET", &path, json!(null), StatusCode::OK).await;
    (path, review)
}

async fn submit_approval(api: &Api, path: &str, review: &Value, key: &str, expected: StatusCode) {
    api.request(
        "POST",
        &format!("{path}/submit"),
        json!({
            "command_key": key,
            "expected_revision": review["revision"],
            "expected_artifact": review["artifact_digest"],
            "choice": "approve",
            "data": {}
        }),
        expected,
    )
    .await;
}

/// P4-AC1 + P4-AC3 (revocation during refresh):
/// - Frozen `operation_digest` and approval `proposal["sheets_target"]` pin file, range, tool,
///   company, connection, connection revision, policy digest, and approval revision;
/// - Changed target / bumped policy revision invalidates prior approval;
/// - Gateway `mcp.rs::prepare` rejects wire-ID mismatch fail closed;
/// - Server schema drift triggers `CatalogChanged` with 0 outbound tool calls;
/// - Revocation during OAuth token refresh fails closed with 0 outbound tool calls.
#[tokio::test]
async fn sheets_dispatch_stale_approval_schema_drift_and_revocation_during_refresh() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let desk = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;
    let account =
        connect_and_verify(&journey, &[(FILE_A, "Sales leads"), (FILE_B, "Report log")]).await;
    let discovered = install_and_discover(&journey, desk, "sheets-p4-ac1", &account).await;
    let active = review_and_activate(
        &journey,
        &discovered,
        &account,
        &[("append_values", true), ("get_values", false)],
        &[
            (FILE_A, "append_values"),
            (FILE_A, "get_values"),
            (FILE_B, "append_values"),
        ],
    )
    .await;

    // 1. Frozen action identity & approval proposal pinning.
    let reviewer_params = owner_reviewers_params(&journey).await;
    let wf_a = WorkflowId::new(Uuid::new_v4());
    let bind_a = publish_and_bind_with_params(
        &journey,
        &active,
        wf_a,
        "p4-approve-a",
        &append_with_approval_yaml(wf_a, FILE_A, "Leads!A:B"),
        "sales",
        &["append_values"],
        reviewer_params.clone(),
    )
    .await;
    let wf_b = WorkflowId::new(Uuid::new_v4());
    let bind_b = publish_and_bind_with_params(
        &journey,
        &active,
        wf_b,
        "p4-approve-b",
        &append_with_approval_yaml(wf_b, FILE_B, "Leads!A:B"),
        "sales",
        &["append_values"],
        reviewer_params,
    )
    .await;

    let run_a = admit_run(
        &journey,
        bind_a,
        "p4-run-a",
        json!({"lead_id": "L-1", "company": "Acme"}),
    )
    .await;
    let run_b = admit_run(
        &journey,
        bind_b,
        "p4-run-b",
        json!({"lead_id": "L-1", "company": "Acme"}),
    )
    .await;
    drive_fixture(&journey, run_a).await;
    drive_fixture(&journey, run_b).await;

    let api = Box::pin(Api::new(&journey)).await;
    let (path_a, review_a) = review_decision(&journey, &api, run_a).await;
    let (_path_b, review_b) = review_decision(&journey, &api, run_b).await;

    let target_a = &review_a["proposal"]["sheets_target"];
    assert_eq!(target_a["company_id"], json!(journey.fixture.company.id));
    assert_eq!(target_a["spreadsheet_id"], json!(FILE_A));
    assert_eq!(target_a["tool"], json!("append_values"));
    assert_eq!(target_a["range"], json!("Leads!A:B"));
    assert_eq!(target_a["connection_revision"], json!(active.revision));
    assert!(
        target_a["policy_digest"]
            .as_str()
            .is_some_and(|d| d.len() == 64)
    );
    assert!(target_a["policy_revision"].as_i64().is_some());

    // Changing file target produces distinct frozen operation_digest & proposal artifact_digest.
    let (digest_a, digest_b): (String, String) = sqlx::query_as(
        "SELECT
            (SELECT operation_digest FROM workflow_action_intents WHERE company_id=$1 AND run_id=$2 LIMIT 1),
            (SELECT operation_digest FROM workflow_action_intents WHERE company_id=$1 AND run_id=$3 LIMIT 1)",
    )
    .bind(journey.fixture.company.id)
    .bind(run_a)
    .bind(run_b)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_ne!(
        digest_a, digest_b,
        "changed target file must change operation_digest"
    );
    assert_ne!(review_a["artifact_digest"], review_b["artifact_digest"]);

    // Submitting approval with mismatched artifact digest (stale/wrong target) is rejected.
    let mut wrong_artifact = review_a.clone();
    wrong_artifact["artifact_digest"] = review_b["artifact_digest"].clone();
    submit_approval(
        &api,
        &path_a,
        &wrong_artifact,
        "p4-stale-artifact",
        StatusCode::CONFLICT,
    )
    .await;

    // 2. Verify frozen operation carries `sheets` + `sheets_authorization` AND test gateway
    //    `mcp.rs::prepare` wire-ID mismatch fail-closed check directly via `ExecutionGateway::call_mcp`.
    let req_base: Value = sqlx::query_scalar(
        "SELECT operation FROM workflow_action_intents WHERE company_id=$1 AND run_id=$2 LIMIT 1",
    )
    .bind(journey.fixture.company.id)
    .bind(run_a)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(
        req_base["context"]["sheets"]["spreadsheet_id"],
        json!(FILE_A)
    );
    assert_eq!(
        req_base["context"]["sheets"]["tool"],
        json!("append_values")
    );
    assert_eq!(
        req_base["context"]["integration"]["connection_revision"],
        json!(active.revision)
    );
    let frozen_auth: AuthorizationSnapshot =
        serde_json::from_value(req_base["context"]["integration"].clone()).unwrap();
    let frozen_sheets: SheetsInvocationEvidence =
        serde_json::from_value(req_base["context"]["sheets"].clone()).unwrap();

    let calls_before_mismatch = journey.server.counts().calls;
    let received_before_mismatch = journey.server.counts().received;
    let mismatch_invocation = AuthorizedInvocation {
        calendar: None,
        sheets: Some(Box::new(SheetsInvocationEvidence {
            spreadsheet_id: SpreadsheetId::parse(FILE_A).unwrap(),
            spreadsheet_name: Some("Sales leads".into()),
            tool: "get_values".into(),
            policy_digest: frozen_sheets.policy_digest.clone(),
            workflow_selection_digest: frozen_sheets.workflow_selection_digest.clone(),
        })),
        authorization: frozen_auth,
        operation: OperationId::parse("get_values").unwrap(),
        target: OperationTarget::Mcp {
            tool: McpToolName::try_from("get_values".to_owned()).unwrap(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "range": {"type": "string"}
                },
                "required": ["spreadsheetId", "range"],
                "additionalProperties": false
            }),
            output_schema: Some(json!({"type": "object"})),
        },
        arguments: OperationArguments::new(json!({
            "spreadsheetId": FILE_B,
            "range": "Leads!A2:B10"
        }))
        .unwrap(),
        request_digest: [0x11; 32],
        correlation: IntegrationCorrelationId::parse(Uuid::new_v4().to_string()).unwrap(),
        dispatch: DispatchId::new(Uuid::new_v4()),
        deadline: chrono::Utc::now() + chrono::Duration::seconds(30),
        cancellation: CancellationId::parse(Uuid::new_v4().to_string()).unwrap(),
        host_authority: HostAuthorityReference::parse("p4-mismatch-check").unwrap(),
    };
    let mismatch_outcome = journey
        .env
        .integrations
        .call_mcp(
            mismatch_invocation,
            ExecutionContext {
                authority: Arc::new(TestAllowAuthority),
                dispatch: Arc::new(TestNoopDispatch),
                cancellation: tokio_util::sync::CancellationToken::new(),
                response_bound: ResponseBound::Standard,
            },
        )
        .await;
    assert!(
        matches!(
            mismatch_outcome,
            Ok(ExecutionOutcome::PreDispatch {
                failure: PreDispatchFailure::Denied
            }) | Err(crate::domain::integrations::IntegrationError::Denied)
        ),
        "wire-ID mismatch must fail closed with Denied, got {mismatch_outcome:?}"
    );
    assert_eq!(journey.server.counts().calls, calls_before_mismatch);
    assert_eq!(
        journey.server.counts().received,
        received_before_mismatch,
        "wire-ID mismatch must stop before opening any MCP HTTP session"
    );

    // Bumping connection policy revision after freeze invalidates the previously frozen approval
    // (0 outbound append_values calls after approving the stale decision).
    let active_v2 = review_and_activate(
        &journey,
        &active,
        &account,
        &[("append_values", true), ("get_values", false)],
        &[(FILE_A, "append_values"), (FILE_A, "get_values")],
    )
    .await;
    assert!(active_v2.revision > active.revision);
    let calls_before_stale = journey.server.counts().calls;
    submit_approval(
        &api,
        &path_a,
        &review_a,
        "p4-approve-stale-rev",
        StatusCode::OK,
    )
    .await;
    drive_fixture(&journey, run_a).await;
    assert_eq!(
        journey.server.counts().calls,
        calls_before_stale,
        "stale approval after policy revision bump must not dispatch to Google Sheets"
    );
    let (state_a, _, _) = run_state_and_failure(&journey, run_a).await;
    assert_ne!(state_a, "succeeded");

    // 3. Server schema drift (`CatalogChanged`) aborts pre-dispatch with 0 tool calls.
    let wf_read = WorkflowId::new(Uuid::new_v4());
    let bind_read = publish_and_bind(
        &journey,
        &active_v2,
        wf_read,
        "p4-read-drift",
        &read_only_yaml(wf_read, FILE_A, "Leads!A2:B101"),
        "reporting",
        &["get_values"],
    )
    .await;
    let drifted_tools = vec![McpDiscoveredTool {
        name: McpToolName::try_from("get_values".to_owned()).unwrap(),
        description: "Drifted schema".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "spreadsheetId": {"type": "string"},
                "range": {"type": "string"},
                "unexpectedRequired": {"type": "string"}
            },
            "required": ["spreadsheetId", "range", "unexpectedRequired"],
            "additionalProperties": false
        }),
        output_schema: Some(json!({"type": "object"})),
    }];
    journey.server.replace_tools(drifted_tools);
    let calls_before_drift = journey.server.counts().calls;
    let drift_run = admit_run(&journey, bind_read, "p4-drift-run", json!({})).await;
    drive_fixture(&journey, drift_run).await;
    assert_eq!(
        journey.server.counts().calls,
        calls_before_drift,
        "schema drift must stop before tools/call"
    );
    let (drift_state, _, drift_code) = run_state_and_failure(&journey, drift_run).await;
    assert_eq!(drift_state, "failed");
    assert_eq!(
        drift_code.as_deref(),
        Some("mcp.integration_catalog_changed")
    );

    // 4. Revocation during OAuth token refresh fails closed with 0 outbound tool calls.
    let j3 = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let desk3 = j3
        .env
        .persistence
        .test_root_unit(j3.fixture.company.id)
        .await;
    {
        let mut reply = j3.token.state.reply.lock().unwrap();
        if let Reply::Json(ref mut body) = *reply {
            body["expires_in"] = json!(62);
        }
    }
    let acc3 = connect_and_verify(&j3, &[(FILE_A, "Sales leads")]).await;
    let disc3 = install_and_discover(&j3, desk3, "sheets-p4-revoke-refresh", &acc3).await;
    let act3 = review_and_activate(
        &j3,
        &disc3,
        &acc3,
        &[("get_values", false)],
        &[(FILE_A, "get_values")],
    )
    .await;
    let wf_rev = WorkflowId::new(Uuid::new_v4());
    let bind_rev = publish_and_bind(
        &j3,
        &act3,
        wf_rev,
        "p4-revoke-refresh",
        &read_only_yaml(wf_rev, FILE_A, "Leads!A2:B101"),
        "reporting",
        &["get_values"],
    )
    .await;
    {
        let mut reply = j3.token.state.reply.lock().unwrap();
        if let Reply::Json(ref mut body) = *reply {
            body["expires_in"] = json!(3600);
        }
    }
    // Wait briefly so the 62s token enters the 60s renewal margin and forces a live refresh.
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    let calls_before_refresh = j3.server.counts().calls;
    let token_calls_before = j3.token.calls();
    // Hold `/token` in-flight while the worker tries to refresh!
    let gate_permit = j3.token.state.gate.clone().acquire_owned().await.unwrap();
    let rev_run = admit_run(&j3, bind_rev, "p4-rev-run", json!({})).await;
    let worker_fut = drive_fixture(&j3, rev_run);
    let revoke_fut = async {
        j3.token.wait_calls(token_calls_before + 1).await;
        // Disconnect the Google account while token refresh is in flight!
        j3.env
            .integrations
            .disconnect_account(&j3.owner, acc3.id, acc3.authorization_revision)
            .await
            .unwrap();
        drop(gate_permit);
    };
    tokio::join!(worker_fut, revoke_fut);
    assert_eq!(
        j3.server.counts().calls,
        calls_before_refresh,
        "revocation during token refresh must make 0 outbound tool calls"
    );
    let (rev_state, _, _) = run_state_and_failure(&j3, rev_run).await;
    assert_ne!(rev_state, "succeeded");
}

/// P4-AC2:
/// - Downstream step reads `/steps/read_leads/output/structuredContent/values`;
/// - Valid empty range (omitted `values`) resolves via explicit `{default: ..., fallback: {literal: []}}`;
/// - Nested object inside `values` cell fails closed;
/// - Missing write proof (`updatedRows: 0`) & mismatched `spreadsheetId` on `append_values` fail closed;
/// - `isError: true` (missing tab) commits terminal `mcp.tool_error` with 0 retries;
/// - Provider-spoofed `_meta["openbot/sheetsError"]` cannot spoof `mcp.interaction_required`.
#[tokio::test]
async fn sheets_dispatch_result_envelopes_empty_range_write_proof_and_tool_errors() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let desk = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;
    let account =
        connect_and_verify(&journey, &[(FILE_A, "Sales leads"), (FILE_B, "Report log")]).await;
    let discovered = install_and_discover(&journey, desk, "sheets-p4-ac2", &account).await;
    let active = review_and_activate(
        &journey,
        &discovered,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    let wf_read = WorkflowId::new(Uuid::new_v4());
    let bind_read = publish_and_bind(
        &journey,
        &active,
        wf_read,
        "p4-read-env",
        &read_only_yaml(wf_read, FILE_A, "Leads!A2:B101"),
        "reporting",
        &["get_values"],
    )
    .await;
    let wf_write = WorkflowId::new(Uuid::new_v4());
    let bind_write = publish_and_bind(
        &journey,
        &active,
        wf_write,
        "p4-write-env",
        &append_yaml(wf_write, FILE_B, "Runs!A:B"),
        "sales",
        &["append_values"],
    )
    .await;

    // 1. Populated `get_values` -> downstream step reads `/steps/read_leads/output/structuredContent/values`.
    journey.server.script_sheets([valid_get_values_reply(json!([
        ["L-1", "Acme"],
        ["L-2", "Beta"]
    ]))]);
    let r1 = admit_run(&journey, bind_read, "p4-env-1", json!({})).await;
    drive_fixture(&journey, r1).await;
    let (s1, _, _) = run_state_and_failure(&journey, r1).await;
    assert_eq!(s1, "succeeded");
    let out1: Value = sqlx::query_scalar(
        "SELECT committed_output FROM workflow_executions
         WHERE company_id=$1 AND run_id=$2 AND step_id='summarize'",
    )
    .bind(journey.fixture.company.id)
    .bind(r1)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(out1["rows"], json!([["L-1", "Acme"], ["L-2", "Beta"]]));

    // 2. Valid empty range (Google omits `values` key) -> explicit default produces `[]`.
    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "Empty range"}],
        "structuredContent": {"range": "Leads!A2:B101", "majorDimension": "ROWS"},
        "isError": false
    })]);
    let r2 = admit_run(&journey, bind_read, "p4-env-2", json!({})).await;
    drive_fixture(&journey, r2).await;
    let (s2, _, _) = run_state_and_failure(&journey, r2).await;
    assert_eq!(s2, "succeeded");
    let out2: Value = sqlx::query_scalar(
        "SELECT committed_output FROM workflow_executions
         WHERE company_id=$1 AND run_id=$2 AND step_id='summarize'",
    )
    .bind(journey.fixture.company.id)
    .bind(r2)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(out2["rows"], json!([]));

    // 3. Malformed `values` cell (nested object) fails closed.
    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "Bad cell"}],
        "structuredContent": {"values": [[{"nested": "bad"}]]},
        "isError": false
    })]);
    let r3 = admit_run(&journey, bind_read, "p4-env-3", json!({})).await;
    drive_fixture(&journey, r3).await;
    let (s3, wait, failure) = run_state_and_failure(&journey, r3).await;
    assert_eq!(s3, "failed");
    assert_eq!(wait, None);
    assert_eq!(failure.as_deref(), Some("mcp.invalid_result"));

    // 4. Missing write proof (`updatedRows: 0`) fails closed.
    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "No rows"}],
        "structuredContent": {"content": {"spreadsheetId": FILE_B, "updates": {"spreadsheetId": FILE_B, "updatedRows": 0}}},
        "isError": false
    })]);
    let r4 = admit_run(
        &journey,
        bind_write,
        "p4-env-4",
        json!({"lead_id": "L-4", "company": "ZeroRows"}),
    )
    .await;
    drive_fixture(&journey, r4).await;
    let (s4, wait, _) = run_state_and_failure(&journey, r4).await;
    assert_eq!(s4, "waiting");
    assert_eq!(wait.as_deref(), Some("reconciliation"));

    // 5. Mismatched `spreadsheetId` in write response fails closed.
    journey.server.script_sheets([valid_append_reply(FILE_A)]);
    let r5 = admit_run(
        &journey,
        bind_write,
        "p4-env-5",
        json!({"lead_id": "L-5", "company": "WrongFile"}),
    )
    .await;
    drive_fixture(&journey, r5).await;
    let (s5, wait, _) = run_state_and_failure(&journey, r5).await;
    assert_eq!(s5, "waiting");
    assert_eq!(wait.as_deref(), Some("reconciliation"));

    // 6. Definitive MCP tool error (`isError: true`, missing tab) -> terminal `mcp.tool_error`, 0 retries.
    let calls_before_err = journey.server.counts().calls;
    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "Unable to parse range: MissingTab!A2:B10"}],
        "isError": true
    })]);
    let r6 = admit_run(&journey, bind_read, "p4-env-6", json!({})).await;
    drive_fixture(&journey, r6).await;
    let (s6, w6, c6) = run_state_and_failure(&journey, r6).await;
    assert_eq!(s6, "failed");
    assert_eq!(
        w6, None,
        "tool error must not enter waiting (reconciliation)"
    );
    assert_eq!(c6.as_deref(), Some("mcp.tool_error"));
    assert_eq!(journey.server.counts().calls, calls_before_err + 1);
    // Driving again never reissues the tool call.
    drive_fixture(&journey, r6).await;
    assert_eq!(journey.server.counts().calls, calls_before_err + 1);

    // 7. Provider-spoofed `_meta["openbot/sheetsError"]` is rejected (cannot spoof `mcp.interaction_required`).
    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "Spoofed error"}],
        "isError": true,
        "_meta": {"openbot/sheetsError": {"kind": "interaction_required"}}
    })]);
    let r7 = admit_run(&journey, bind_read, "p4-env-7", json!({})).await;
    drive_fixture(&journey, r7).await;
    let (_, _, c7) = run_state_and_failure(&journey, r7).await;
    assert_ne!(
        c7.as_deref(),
        Some("mcp.interaction_required"),
        "provider-supplied _meta['openbot/sheetsError'] must never spoof internal classification"
    );
}

/// P4-AC3:
/// - JSON-RPC `-32021` (`MissingRequiredClientCapability`) -> `failed`, `mcp.interaction_required`,
///   1 call, 0 retries, NOT `waiting (reconciliation)`;
/// - HTTP 429 on `tools/call` AND on `initialize` -> `failed`, `mcp.quota_exceeded`;
/// - HTTP 401 on `initialize` (pre-dispatch lost auth) -> `failed`, `mcp.authentication_rejected`;
/// - Transient 503 on read-only `get_values` -> fresh-session single retry succeeds;
/// - Cancellation stops cleanly with 0 outbound tool calls.
#[tokio::test]
async fn sheets_dispatch_interaction_required_quota_read_retry_and_cancellation() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let desk = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;
    let account =
        connect_and_verify(&journey, &[(FILE_A, "Sales leads"), (FILE_B, "Report log")]).await;
    let discovered = install_and_discover(&journey, desk, "sheets-p4-ac3", &account).await;
    let active = review_and_activate(
        &journey,
        &discovered,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    let wf_read = WorkflowId::new(Uuid::new_v4());
    let bind_read = publish_and_bind(
        &journey,
        &active,
        wf_read,
        "p4-ac3-read",
        &read_only_yaml(wf_read, FILE_A, "Leads!A2:B101"),
        "reporting",
        &["get_values"],
    )
    .await;
    let wf_write = WorkflowId::new(Uuid::new_v4());
    let bind_write = publish_and_bind(
        &journey,
        &active,
        wf_write,
        "p4-ac3-write",
        &append_yaml(wf_write, FILE_B, "Runs!A:B"),
        "sales",
        &["append_values"],
    )
    .await;

    // 1. JSON-RPC -32021 (`MissingRequiredClientCapability`) -> `failed` + `mcp.interaction_required`.
    let calls_before = journey.server.counts().calls;
    journey.server.script_sheets([SheetsReply::rpc_error(json!({
        "code": -32021,
        "message": "MissingRequiredClientCapability: interactive elicitation required"
    }))]);
    let r_inter = admit_run(
        &journey,
        bind_write,
        "p4-inter",
        json!({"lead_id": "L-INT", "company": "ElicitCo"}),
    )
    .await;
    drive_fixture(&journey, r_inter).await;
    let (state_i, wait_i, code_i) = run_state_and_failure(&journey, r_inter).await;
    assert_eq!(
        state_i, "failed",
        "-32021 must fail cleanly, not enter reconciliation"
    );
    assert_eq!(wait_i, None);
    assert_eq!(code_i.as_deref(), Some("mcp.interaction_required"));
    assert_eq!(journey.server.counts().calls, calls_before + 1);
    assert_eq!(action_counts(&journey, r_inter).await, (1, 1, 0));
    let receipt_text: String = sqlx::query_scalar(
        "SELECT result->'content'->0->>'text' FROM workflow_action_receipts
         WHERE company_id=$1 AND run_id=$2",
    )
    .bind(journey.fixture.company.id)
    .bind(r_inter)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert!(
        receipt_text.contains("MissingRequiredClientCapability")
            && receipt_text.contains("sharing"),
        "receipt should explain interaction requirement and sharing check: {receipt_text}"
    );
    // Replay must not reissue.
    drive_fixture(&journey, r_inter).await;
    assert_eq!(journey.server.counts().calls, calls_before + 1);

    // Free text is not proof that the append was rejected.
    let before = journey.server.counts().calls;
    journey.server.script_sheets([SheetsReply::rpc_error(json!({
        "code": -32603,
        "message": "RESOURCE_EXHAUSTED after elicitation: MissingRequiredClientCapability"
    }))]);
    let ambiguous = admit_run(
        &journey,
        bind_write,
        "p4-ambiguous",
        json!({"lead_id": "L-AMB", "company": "Unknown"}),
    )
    .await;
    drive_fixture(&journey, ambiguous).await;
    let (state, wait, _) = run_state_and_failure(&journey, ambiguous).await;
    assert_eq!(state, "waiting");
    assert_eq!(wait.as_deref(), Some("reconciliation"));
    drive_fixture(&journey, ambiguous).await;
    assert_eq!(journey.server.counts().calls, before + 1);

    // 2. Post-entry HTTP 429 quota error -> `failed` + `mcp.quota_exceeded`, 0 retries.
    let calls_before_q = journey.server.counts().calls;
    journey
        .server
        .script_sheets([SheetsReply::http_status(StatusCode::TOO_MANY_REQUESTS)]);
    let r_quota = admit_run(
        &journey,
        bind_write,
        "p4-quota-call",
        json!({"lead_id": "L-Q1", "company": "QuotaCo"}),
    )
    .await;
    drive_fixture(&journey, r_quota).await;
    let (sq, wq, cq) = run_state_and_failure(&journey, r_quota).await;
    assert_eq!(sq, "failed");
    assert_eq!(wq, None);
    assert_eq!(cq.as_deref(), Some("mcp.quota_exceeded"));
    assert_eq!(journey.server.counts().calls, calls_before_q + 1);

    // 3. Pre-dispatch HTTP 429 on `initialize` -> `failed` + `mcp.quota_exceeded`, 0 tool calls.
    let calls_before_qinit = journey.server.counts().calls;
    journey
        .server
        .script_init_statuses([StatusCode::TOO_MANY_REQUESTS]);
    let r_qinit = admit_run(&journey, bind_read, "p4-quota-init", json!({})).await;
    drive_fixture(&journey, r_qinit).await;
    let (sqi, _, cqi) = run_state_and_failure(&journey, r_qinit).await;
    assert_eq!(sqi, "failed");
    assert_eq!(cqi.as_deref(), Some("mcp.quota_exceeded"));
    assert_eq!(journey.server.counts().calls, calls_before_qinit);

    // 4. Pre-dispatch HTTP 401 on `initialize` -> `failed` + `mcp.authentication_rejected`, 0 tool calls.
    let calls_before_auth = journey.server.counts().calls;
    journey
        .server
        .script_init_statuses([StatusCode::UNAUTHORIZED]);
    let r_auth = admit_run(&journey, bind_read, "p4-auth-init", json!({})).await;
    drive_fixture(&journey, r_auth).await;
    let (sa, _, ca) = run_state_and_failure(&journey, r_auth).await;
    assert_eq!(sa, "failed");
    assert_eq!(ca.as_deref(), Some("mcp.authentication_rejected"));
    assert_eq!(journey.server.counts().calls, calls_before_auth);

    // 5. Transient HTTP 503 on read-only `get_values` -> fresh-session single retry succeeds!
    let counts_before_retry = journey.server.counts();
    journey.server.script_sheets([
        SheetsReply::http_status(StatusCode::SERVICE_UNAVAILABLE),
        SheetsReply::ok(valid_get_values_reply(json!([["L-RETRY", "Recovered"]]))),
    ]);
    let r_retry = admit_run(&journey, bind_read, "p4-read-retry", json!({})).await;
    drive_fixture(&journey, r_retry).await;
    let (sr, _, _) = run_state_and_failure(&journey, r_retry).await;
    assert_eq!(
        sr, "succeeded",
        "transient 503 on read-only get_values must retry once and succeed"
    );
    let counts_after_retry = journey.server.counts();
    assert_eq!(counts_after_retry.calls, counts_before_retry.calls + 2);
    assert!(
        counts_after_retry.initialize >= counts_before_retry.initialize + 2,
        "read retry must open a fresh MCP session"
    );

    // 6. Cancellation stops cleanly before dispatch (0 outbound tool calls).
    let calls_before_cancel = journey.server.counts().calls;
    let r_cancel = admit_run(&journey, bind_read, "p4-cancel", json!({})).await;
    let cancel_rev: i64 =
        sqlx::query_scalar("SELECT revision FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(journey.fixture.company.id)
            .bind(r_cancel)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    let api = Box::pin(Api::new(&journey)).await;
    api.request(
        "POST",
        &format!("/workflow-runs/{r_cancel}/cancel"),
        json!({"expected_revision": cancel_rev, "command_key": "p4-cancel-cmd"}),
        StatusCode::OK,
    )
    .await;
    drive_fixture(&journey, r_cancel).await;
    let (sc, _, _) = run_state_and_failure(&journey, r_cancel).await;
    assert_eq!(sc, "cancelled");
    assert_eq!(journey.server.counts().calls, calls_before_cancel);
}

/// P4-AC4:
/// - Two competing workers claiming one action produce exactly 1 outbound dispatch;
/// - Two independent simultaneous `append_values` runs both succeed;
/// - Lost write response after server records row pauses in `waiting (reconciliation)`
///   (`PossibleDispatchExists`) with 0 automatic reappends;
/// - Successful first write survives a later step failure;
/// - Sheets write run reports `RunRerun::Blocked` with duplicate-row warning & reconciliation copy,
///   while Sheets read-only run reports `RunRerun::Standard`.
#[tokio::test]
async fn sheets_dispatch_competing_workers_simultaneous_appends_and_lost_write_reconciliation() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let desk = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;
    let account =
        connect_and_verify(&journey, &[(FILE_A, "Sales leads"), (FILE_B, "Report log")]).await;
    let discovered = install_and_discover(&journey, desk, "sheets-p4-ac4", &account).await;
    let active = review_and_activate(
        &journey,
        &discovered,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    let wf_write = WorkflowId::new(Uuid::new_v4());
    let bind_write = publish_and_bind(
        &journey,
        &active,
        wf_write,
        "p4-ac4-write",
        &append_yaml(wf_write, FILE_B, "Runs!A:B"),
        "sales",
        &["append_values"],
    )
    .await;
    let wf_read = WorkflowId::new(Uuid::new_v4());
    let bind_read = publish_and_bind(
        &journey,
        &active,
        wf_read,
        "p4-ac4-read",
        &read_only_yaml(wf_read, FILE_A, "Leads!A2:B101"),
        "reporting",
        &["get_values"],
    )
    .await;

    // 1. Two competing workers claiming one action -> exactly 1 outbound dispatch.
    let gate = Stage::new();
    journey
        .server
        .script_sheets([SheetsReply::held(valid_append_reply(FILE_B), gate.clone())]);
    let race_run = admit_run(
        &journey,
        bind_write,
        "p4-race",
        json!({"lead_id": "LEAD-RACE-001", "company": "RaceCo"}),
    )
    .await;
    let claimant_done = tokio::sync::Notify::new();
    let claimant = || async {
        Box::pin(drive_fixture_for_polls(&journey, race_run, 1)).await;
        claimant_done.notify_one();
    };
    let observer = async {
        gate.observed().await;
        tokio::time::timeout(std::time::Duration::from_secs(8), claimant_done.notified())
            .await
            .expect("competing claimant should exit without issuing a duplicate call");
        assert_eq!(journey.server.sheets_recorded_writes().len(), 1);
        gate.release();
    };
    tokio::join!(claimant(), claimant(), observer);
    drive_fixture(&journey, race_run).await;
    let (s_race, _, _) = run_state_and_failure(&journey, race_run).await;
    assert_eq!(s_race, "succeeded");
    assert_eq!(journey.server.sheets_recorded_writes().len(), 1);
    assert_eq!(
        journey.server.sheets_recorded_writes()[0]["arguments"]["values"][0][0],
        json!("LEAD-RACE-001")
    );

    // 2. Two independent simultaneous `append_values` runs both succeed.
    let writes_before_sim = journey.server.sheets_recorded_writes().len();
    journey.server.script_sheets([
        SheetsReply::ok(valid_append_reply(FILE_B)),
        SheetsReply::ok(valid_append_reply(FILE_B)),
    ]);
    let sim1 = admit_run(
        &journey,
        bind_write,
        "p4-sim-1",
        json!({"lead_id": "LEAD-SIM-1", "company": "SimOne"}),
    )
    .await;
    let sim2 = admit_run(
        &journey,
        bind_write,
        "p4-sim-2",
        json!({"lead_id": "LEAD-SIM-2", "company": "SimTwo"}),
    )
    .await;
    tokio::join!(drive_fixture(&journey, sim1), drive_fixture(&journey, sim2));
    assert_eq!(run_state_and_failure(&journey, sim1).await.0, "succeeded");
    assert_eq!(run_state_and_failure(&journey, sim2).await.0, "succeeded");
    let writes_after_sim = journey.server.sheets_recorded_writes();
    assert_eq!(writes_after_sim.len(), writes_before_sim + 2);
    let recorded_ids: BTreeSet<String> = writes_after_sim[writes_before_sim..]
        .iter()
        .filter_map(|w| w["arguments"]["values"][0][0].as_str().map(str::to_owned))
        .collect();
    assert!(recorded_ids.contains("LEAD-SIM-1"));
    assert!(recorded_ids.contains("LEAD-SIM-2"));

    // 3. Lost response after server records row -> `waiting (reconciliation)` with 0 automatic reappends.
    let writes_before_lost = journey.server.sheets_recorded_writes().len();
    journey
        .server
        .script_sheets([SheetsReply::lost_after_write(valid_append_reply(FILE_B))]);
    let lost_run = admit_run(
        &journey,
        bind_write,
        "p4-lost",
        json!({"lead_id": "LEAD-LOST-999", "company": "LostCo"}),
    )
    .await;
    drive_fixture(&journey, lost_run).await;
    let (s_lost, w_lost, c_lost) = run_state_and_failure(&journey, lost_run).await;
    assert_eq!(s_lost, "waiting");
    assert_eq!(w_lost.as_deref(), Some("reconciliation"));
    assert_eq!(c_lost.as_deref(), Some("mcp.unresolved"));
    assert_eq!(action_counts(&journey, lost_run).await, (1, 0, 1));
    assert_eq!(
        journey.server.sheets_recorded_writes().len(),
        writes_before_lost + 1,
        "server recorded the row before dropping the response"
    );
    assert_eq!(
        journey.server.sheets_recorded_writes()[writes_before_lost]["arguments"]["values"][0][0],
        json!("LEAD-LOST-999")
    );
    // Driving worker again must NEVER automatically reappend!
    drive_fixture(&journey, lost_run).await;
    assert_eq!(
        journey.server.sheets_recorded_writes().len(),
        writes_before_lost + 1,
        "uncertain append must produce 0 automatic reappends"
    );

    // 4. Rerun classification + duplicate-row warning + reconciliation recovery copy.
    //    Write run is Blocked; read-only Sheets run is Standard.
    let company = CompanyId::new(journey.fixture.company.id);
    let write_detail = journey
        .env
        .workflow
        .reads()
        .run_detail(company, RunId::new(lost_run))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(write_detail.rerun, RunRerun::Blocked);
    assert!(write_detail.google_write);
    assert!(GOOGLE_RERUN_REFUSAL.contains("require a fresh selection"));
    assert!(GOOGLE_RERUN_REFUSAL.contains("duplicated"));

    // Verify reconciliation recovery UI copy names Google Sheet.
    let api = Box::pin(Api::new(&journey)).await;
    let detail_resp = api
        .ui_get(&format!(
            "/ui/workflow-runs/{lost_run}?company_id={}",
            journey.fixture.company.id
        ))
        .await;
    assert_eq!(detail_resp.status(), StatusCode::OK);
    let detail_bytes = axum::body::to_bytes(detail_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let detail_html = String::from_utf8(detail_bytes.to_vec()).unwrap();
    assert!(
        detail_html.contains("Check Gmail Drafts, Calendar, or the target Google Sheet before starting a fresh selection."),
        "reconciliation copy must name Google Sheet"
    );

    // Read-only Sheets run classifies as Standard (allowed to rerun without mailbox pin).
    journey
        .server
        .script_sheets([valid_get_values_reply(json!([["L-RO", "ReadOnly"]]))]);
    let ro_run = admit_run(&journey, bind_read, "p4-ro-rerun", json!({})).await;
    drive_fixture(&journey, ro_run).await;
    let ro_detail = journey
        .env
        .workflow
        .reads()
        .run_detail(company, RunId::new(ro_run))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ro_detail.rerun, RunRerun::Standard);
    assert!(!ro_detail.google_write);

    // 5. Successful first write survives a later step failure.
    let wf_two = WorkflowId::new(Uuid::new_v4());
    let two_step_yaml = format!(
        r#"format_version: 1
workflow_id: {wf_two}
input_schema:
  type: object
  properties:
    lead_id: {{type: string, minLength: 1, maxLength: 64}}
  required: [lead_id]
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: true
resources:
  - slot: reporting
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      source: "{FILE_A}"
      "Report log": "{FILE_B}"
entry: write_first
steps:
  write_first:
    type: mcp.call
    with:
      connection: {{literal: reporting}}
      spreadsheet: {{literal: "Report log"}}
      tool: {{literal: append_values}}
      arguments:
        object:
          range: {{literal: "Runs!A:B"}}
          values:
            array:
              - array:
                  - {{ref: /input/lead_id}}
                  - {{literal: "Logged"}}
    routes: {{success: read_second}}
  read_second:
    type: mcp.call
    with:
      connection: {{literal: reporting}}
      spreadsheet: {{literal: source}}
      tool: {{literal: get_values}}
      arguments: {{object: {{range: {{literal: "MissingTab!A1:B2"}}}}}}
    routes: {{success: $end}}
limits: {{max_steps: 4, max_context_bytes: 131072}}
"#
    );
    let bind_two = publish_and_bind(
        &journey,
        &active,
        wf_two,
        "p4-survive-write",
        &two_step_yaml,
        "reporting",
        &["append_values", "get_values"],
    )
    .await;
    let writes_before_survive = journey.server.sheets_recorded_writes().len();
    journey.server.script_sheets([
        SheetsReply::ok(valid_append_reply(FILE_B)),
        SheetsReply::ok(json!({
            "content": [{"type": "text", "text": "Unable to parse range: MissingTab!A1:B2"}],
            "isError": true
        })),
    ]);
    let surv_run = admit_run(
        &journey,
        bind_two,
        "p4-survive",
        json!({"lead_id": "LEAD-SURVIVE-1"}),
    )
    .await;
    drive_fixture(&journey, surv_run).await;
    let (s_surv, w_surv, c_surv) = run_state_and_failure(&journey, surv_run).await;
    assert_eq!(s_surv, "failed");
    assert_eq!(w_surv, None);
    assert_eq!(c_surv.as_deref(), Some("mcp.tool_error"));
    // Step 1's write receipt is durably committed and the server recorded it exactly once!
    assert_eq!(action_counts(&journey, surv_run).await, (2, 2, 0));
    assert_eq!(
        journey.server.sheets_recorded_writes().len(),
        writes_before_survive + 1
    );
    assert_eq!(
        journey.server.sheets_recorded_writes()[writes_before_survive]["arguments"]["values"][0][0],
        json!("LEAD-SURVIVE-1")
    );
}
