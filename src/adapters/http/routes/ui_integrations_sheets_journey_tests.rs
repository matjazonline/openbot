//! End-to-end Phase 5 journey proof (`sheets_journey_` prefix) for `plan/.archive/google-sheets/README.md` §5:
//! - Workflow editor Google Sheets panel (add/select-authorized/paste-literal/remove row, step picker
//!   limited to slot's declared names, broken references surfaced before publication, metadata
//!   isolation for inaccessible/other-owner files, YAML/visual round-trip);
//! - Save/validate preview showing name, stable ID, tab/range, tool/effect, and approval mode +
//!   synthetic sample runs with ZERO Google HTTP calls;
//! - End-to-end replay of both verbatim examples through UI & normal worker:
//!   Sales appends unique lead to file A -> Finance reads it in a separate run and appends report to
//!   file B -> assert returned lead ID & exact row in B -> change Google title and repeat Finance read
//!   -> try 3rd file and unauthorized sibling (0 outbound calls) -> parent connection shared by 2
//!   reachable desks -> separate sibling connections with disjoint tool rights -> action approval UI
//!   rendering (`sheets_target` name, stable ID, range, effect, approval mode) -> revoke one grant
//!   during pending review (0 blocked calls dispatched, Finance unaffected) -> run diagnostics UI
//!   guidance for `-32021` (`mcp.interaction_required`) sharing inspection.
use super::gmail_reply_tests::Api;
use super::*;
use crate::{
    adapters::{
        mcp::preparation_test_server::SheetsReply,
        persistence::workflow::mcp::McpPublicationSelection,
    },
    application::{
        integrations::{manifests::SHEETS_MCP_ENDPOINT, sheets::GoogleSheetGrant},
        workflow::{
            lifecycle::{
                BindingTarget as WorkflowBindingTarget, ConfigureBinding, DefinitionTarget,
                DraftContent, PublishDraft, SaveDraft, SetBindingActivity,
            },
            *,
        },
    },
    domain::{
        integrations::SpreadsheetId,
        workflow::{CompanyId, TypeName},
    },
    entities::mcp::McpToolName,
};
use serde_json::Value;

const FILE_A: &str = "1ExampleLeads_AaBbCcDdEeFf0123456789";
const FILE_B: &str = "1ExampleReports_XxYyZz9876543210";
const FILE_C: &str = "1ExamplePrivateOther_99887766554433";

const VERBATIM_ONE_DOC: &str = r#"format_version: 1
workflow_id: 38739d76-5ebc-4c0d-a3a6-38aa3e29928a
input_schema:
  type: object
  properties:
    lead_id: {type: string, minLength: 1, maxLength: 64}
    company: {type: string, minLength: 1, maxLength: 200}
  required: [lead_id, company]
  additionalProperties: false
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources:
  - slot: sales
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Sales leads": "1ExampleLeads_AaBbCcDdEeFf0123456789"
entry: save_lead
steps:
  save_lead:
    type: mcp.call
    with:
      connection: {literal: sales}
      spreadsheet: {literal: "Sales leads"}
      tool: {literal: append_values}
      arguments:
        object:
          range: {literal: "Leads!A:B"}
          values:
            array:
              - array:
                  - {ref: /input/lead_id}
                  - {ref: /input/company}
    routes: {success: $end}
limits: {max_steps: 4, max_context_bytes: 65536}
"#;

const VERBATIM_TWO_DOCS: &str = r#"format_version: 1
workflow_id: ed309746-dc0d-437c-9c2a-0b01063b2bd0
input_schema:
  type: object
  properties:
    report_id: {type: string, minLength: 1, maxLength: 64}
  required: [report_id]
  additionalProperties: false
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources:
  - slot: reporting
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      source: "1ExampleLeads_AaBbCcDdEeFf0123456789"
      "Report log": "1ExampleReports_XxYyZz9876543210"
entry: read_leads
steps:
  read_leads:
    type: mcp.call
    with:
      connection: {literal: reporting}
      spreadsheet: {literal: source}
      tool: {literal: get_values}
      arguments: {object: {range: {literal: "Leads!A2:B101"}}}
    routes: {success: log_read}
  log_read:
    type: mcp.call
    with:
      connection: {literal: reporting}
      spreadsheet: {literal: "Report log"}
      tool: {literal: append_values}
      arguments:
        object:
          range: {literal: "Runs!A:B"}
          values:
            array:
              - array:
                  - {ref: /input/report_id}
                  - {literal: "Read completed"}
    routes: {success: $end}
limits: {max_steps: 4, max_context_bytes: 131072}
"#;

fn sheet_grant(id: &str, tool: &str) -> GoogleSheetGrant {
    GoogleSheetGrant {
        spreadsheet_id: SpreadsheetId::parse(id).unwrap(),
        tool: McpToolName::try_from(tool.to_owned()).unwrap(),
    }
}

fn append_reply(id: &str) -> Value {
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

fn get_values_reply(rows: Value) -> Value {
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

async fn resp_text(response: axum::response::Response, expected: StatusCode) -> String {
    assert_eq!(response.status(), expected);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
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

async fn create_dept_and_desk(journey: &Journey, slug: &str, name: &str) -> (Uuid, Uuid, Uuid) {
    use crate::application::ports::channel::{ChannelPersistence, ChannelWrite};
    use crate::entities::department::DepartmentId;
    let company = journey.fixture.company.id;
    let unit = journey.env.persistence.test_unit(company, slug).await;
    let lead = journey.env.persistence.test_unit_lead(company, unit).await;
    let owner_actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let desk = journey
        .env
        .persistence
        .create(
            owner_actor,
            company,
            ChannelWrite {
                name: name.into(),
                description: None,
                slug: format!("{slug}-desk"),
                alias_slugs: Vec::new(),
                participant_emails: None,
                enabled: true,
                add_3rd_party: false,
                created_by: None,
                department_id: Some(DepartmentId::new(unit)),
            },
        )
        .await
        .unwrap();
    (unit, desk.id, lead)
}

#[allow(clippy::too_many_arguments)]
async fn publish_and_bind_on_desk(
    journey: &Journey,
    author_user: Uuid,
    desk: Uuid,
    conn: &CompanyMcpConnection,
    workflow_id: WorkflowId,
    title: &str,
    yaml: &str,
    slot: &str,
    tools: &[&str],
    params: Value,
) -> Result<WorkflowBindingId, String> {
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(author_user).unwrap();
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
                title: title.into(),
                description: "Phase 5 journey".into(),
                source: yaml.to_owned(),
            },
        })
        .await
        .map_err(|e| format!("{e:?}"))?;
    let version = VersionId::new(Uuid::new_v4());
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-{}", Uuid::new_v4())).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .map_err(|e| format!("{e:?}"))?;

    let binding_id = WorkflowBindingId::new(Uuid::new_v4());
    let btarget = WorkflowBindingTarget {
        company,
        actor,
        binding: binding_id,
    };
    let assoc = RelatedAssociation::Channel(RelatedChannelId::new(desk));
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
        .map_err(|e| format!("{e:?}"))?;
    journey
        .env
        .workflow
        .bindings()
        .activate(SetBindingActivity {
            target: btarget,
            expected: configured.revision,
        })
        .await
        .map_err(|e| format!("{e:?}"))?;
    Ok(binding_id)
}

async fn admit_on_desk(
    journey: &Journey,
    desk: Uuid,
    binding_id: WorkflowBindingId,
    key: &str,
    input: Value,
) -> AppResult<Uuid> {
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let assoc = RelatedAssociation::Channel(RelatedChannelId::new(desk));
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
        .await?
    {
        AdmissionResult::Created(run) => Ok(run.as_uuid()),
        other => panic!("expected created run, got {other:?}"),
    }
}

fn extract_applied_source(html: &str) -> String {
    let marker = "data-workflow-agent-source=\"";
    let start = html
        .find(marker)
        .unwrap_or_else(|| panic!("expected data-workflow-agent-source in: {html}"))
        + marker.len();
    let rest = &html[start..];
    let end = rest.find('"').unwrap();
    rest[..end]
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Phase 5 AC1: Workflow editor Google Sheets panel, YAML/visual round-trip, broken references,
/// metadata isolation for inaccessible files, validation preview showing target name/ID/range/
/// effect/approval mode, and synthetic sample run with ZERO Google HTTP calls.
#[tokio::test]
async fn sheets_journey_authoring_editor_preview_sample_and_metadata_isolation() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let company = journey.fixture.company.id;
    let root = journey.env.persistence.test_root_unit(company).await;
    let account = connect_and_verify(
        &journey,
        &[
            (FILE_A, "Sales leads"),
            (FILE_B, "Report log"),
            (FILE_C, "Secret Executive Sheet — Never Leak"),
        ],
    )
    .await;
    let disc = install_and_discover(&journey, root, "sheets-editor-conn", &account).await;
    // Deliberately grant ONLY FILE_A (append_values, approval_required=true) — NOT FILE_C!
    let active = review_and_activate(
        &journey,
        &disc,
        &account,
        &[("append_values", true)],
        &[(FILE_A, "append_values")],
    )
    .await;

    let api = Box::pin(Api::new(&journey)).await;
    // 1. Create draft via UI and inspect Sheets picker panel.
    let wf_id = WorkflowId::new(Uuid::parse_str("38739d76-5ebc-4c0d-a3a6-38aa3e29928a").unwrap());
    let defs = journey.env.workflow.definitions(vec![], vec![]);
    let target = DefinitionTarget {
        company: CompanyId::new(company),
        actor: WorkflowActor::authenticated(journey.fixture.owner.id).unwrap(),
        workflow: wf_id,
    };
    let saved = defs
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Sales lead capture".into(),
                description: "Authoring journey".into(),
                source: VERBATIM_ONE_DOC.into(),
            },
        })
        .await
        .unwrap();

    let google_requests_before = journey.server.counts().received;

    // 2. Sheets picker shows FILE_A as Authorized, allows adding literal FILE_C, and reports
    //    FILE_C as Inaccessible WITHOUT revealing its private Google title!
    let add_resp = api
        .ui_form(
            &format!("/ui/workflows/{wf_id}/sheets-apply?company_id={company}"),
            &[
                ("source", VERBATIM_ONE_DOC),
                ("action", "add_sheet"),
                ("slot", "sales"),
                ("sheet_name", "Secret target"),
                ("spreadsheet_id", FILE_C),
            ],
        )
        .await;
    let add_html = resp_text(add_resp, StatusCode::OK).await;
    // `sheets-apply` immediately refreshes the editable table & access badges in the SAME response!
    assert!(add_html.contains("Authorized"));
    assert!(add_html.contains("Inaccessible or not granted"));
    assert!(
        !add_html.contains("Secret Executive Sheet — Never Leak"),
        "inaccessible file must NEVER reveal private vault title metadata"
    );
    let with_secret = extract_applied_source(&add_html);
    assert!(with_secret.contains(FILE_C));

    // Also test selecting an authorized department file via `authorized_spreadsheet_id` (no literal paste)
    // and two-slot step-picker isolation (slot `sales` cannot pick a name declared only on slot `other`).
    let two_slot_yaml = with_secret.replace(
        "entry: save_lead",
        "- slot: other\n  kind: mcp\n  contract: google-sheets-v1\n  spreadsheets:\n    \"Other log\": \"1ExampleReports_XxYyZz9876543210\"\nentry: save_lead",
    );
    let two_slot_html = resp_text(
        api.ui_form(
            &format!("/ui/workflows/{wf_id}/sheets-picker?company_id={company}"),
            &[("source", &two_slot_yaml)],
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let step_section = &two_slot_html[two_slot_html
        .find(r#"data-sheets-step="save_lead""#)
        .unwrap()..];
    let step_select = &step_section[..step_section.find("</select>").unwrap()];
    assert!(step_select.contains("Sales leads"));
    assert!(
        !step_select.contains("Other log"),
        "step picker on slot `sales` must be limited to `sales`'s declared names: {step_select}"
    );
    // Attempting to apply a name from another slot fails closed (returns error, no applied source).
    let wrong_slot_html = resp_text(
        api.ui_form(
            &format!("/ui/workflows/{wf_id}/sheets-apply?company_id={company}"),
            &[
                ("source", &two_slot_yaml),
                ("action", "set_step_sheet"),
                ("step_id", "save_lead"),
                ("sheet_name", "Other log"),
            ],
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(!wrong_slot_html.contains("data-workflow-agent-source"));

    // Selecting an authorized department file via `authorized_spreadsheet_id` adds a row on `other` cleanly.
    let auth_pick_html = resp_text(
        api.ui_form(
            &format!("/ui/workflows/{wf_id}/sheets-apply?company_id={company}"),
            &[
                ("source", &two_slot_yaml),
                ("action", "add_sheet"),
                ("slot", "other"),
                ("sheet_name", "Picked leads"),
                ("authorized_spreadsheet_id", FILE_A),
                ("spreadsheet_id", ""),
            ],
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(auth_pick_html.contains("Picked leads"));
    let picked_src = extract_applied_source(&auth_pick_html);
    assert!(picked_src.contains("Picked leads"));

    // 3. Switch step to "Secret target", then remove "Secret target" -> `sheets-apply` itself
    //    immediately surfaces `data-sheets-broken-ref` BEFORE publication without a manual refresh!
    let set_resp = api
        .ui_form(
            &format!("/ui/workflows/{wf_id}/sheets-apply?company_id={company}"),
            &[
                ("source", &with_secret),
                ("action", "set_step_sheet"),
                ("step_id", "save_lead"),
                ("sheet_name", "Secret target"),
            ],
        )
        .await;
    let retargeted = extract_applied_source(&resp_text(set_resp, StatusCode::OK).await);
    let rem_html = resp_text(
        api.ui_form(
            &format!("/ui/workflows/{wf_id}/sheets-apply?company_id={company}"),
            &[
                ("source", &retargeted),
                ("action", "remove_sheet"),
                ("slot", "sales"),
                ("sheet_name", "Secret target"),
            ],
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        rem_html.contains(r#"data-sheets-broken-ref="save_lead""#),
        "remove_sheet response must immediately surface broken spreadsheet reference: {rem_html}"
    );
    let broken_src = extract_applied_source(&rem_html);

    // 4. Restore step to "Sales leads" via picker, save & validate via UI -> preview displays
    //    name, stable ID, tab/range, tool/effect, and approval mode (`Require approval`), with
    //    ZERO Google calls!
    let fixed_src = extract_applied_source(
        &resp_text(
            api.ui_form(
                &format!("/ui/workflows/{wf_id}/sheets-apply?company_id={company}"),
                &[
                    ("source", &broken_src),
                    ("action", "set_step_sheet"),
                    ("step_id", "save_lead"),
                    ("sheet_name", "Sales leads"),
                ],
            )
            .await,
            StatusCode::OK,
        )
        .await,
    );
    let rev_str = saved.revision().get().to_string();
    let conn_id_str = active.id.to_string();
    let validate_html = resp_text(
        api.ui_form(
            &format!("/ui/workflows/{wf_id}/save?company_id={company}"),
            &[
                ("expected_revision", &rev_str),
                ("title", "Sales lead capture"),
                ("description", "Authoring journey"),
                ("source", &fixed_src),
                ("intent", "validate"),
                ("mcp:sales:append_values", &conn_id_str),
            ],
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        validate_html.contains("data-preview-sheets-targets"),
        "preview must show Google Sheets targets table: {validate_html}"
    );
    assert!(validate_html.contains("Sales leads"));
    assert!(validate_html.contains(FILE_A));
    assert!(validate_html.contains("Leads!A:B"));
    assert!(validate_html.contains("append_values (Write)"));
    assert!(validate_html.contains("Require approval"));

    // 5. Run synthetic sample via UI -> succeeds with ZERO Google HTTP calls!
    let next_rev = (saved.revision().get() + 1).to_string();
    let scripts = json!([{
        "workflow_id": wf_id.as_uuid(),
        "step": "save_lead",
        "responses": [{"output": append_reply(FILE_A)}]
    }])
    .to_string();
    let sample_html = resp_text(
        api.ui_form(
            &format!("/ui/workflows/{wf_id}/sample?company_id={company}"),
            &[
                ("expected_revision", &next_rev),
                ("input", r#"{"lead_id":"SYN-1","company":"SyntheticCo"}"#),
                ("params", "{}"),
                ("scripts", &scripts),
                ("mcp:sales:append_values", &conn_id_str),
            ],
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        sample_html.contains("Sample completed")
            && sample_html.contains(r#"&quot;kind&quot;: &quot;intercepted_write&quot;"#)
            && sample_html.contains(FILE_A),
        "synthetic sample run should complete with intercepted_write on FILE_A: {sample_html}"
    );
    assert_eq!(
        journey.server.counts().received,
        google_requests_before,
        "editor, preview, and synthetic sample runs must make ZERO Google HTTP calls"
    );
}

/// Phase 5 AC2 + AC3: Full end-to-end replay of both verbatim examples across Sales & Finance
/// (parent connection -> separate sibling connections with disjoint rights), title rename,
/// 3rd file & unauthorized sibling refusal, approval UI & revocation during review, and
/// `-32021` run diagnostics UI guidance.
#[tokio::test]
async fn sheets_journey_sales_finance_parent_and_sibling_revocation_and_diagnostics() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let company = journey.fixture.company.id;
    let root = journey.env.persistence.test_root_unit(company).await;
    let (sales_unit, sales_desk, sales_lead) =
        create_dept_and_desk(&journey, "sales", "Sales").await;
    let (finance_unit, finance_desk, finance_lead) =
        create_dept_and_desk(&journey, "finance", "Finance").await;
    let (_legal_unit, legal_desk, legal_lead) =
        create_dept_and_desk(&journey, "legal", "Legal").await;

    let account = connect_and_verify(
        &journey,
        &[
            (FILE_A, "Sales leads"),
            (FILE_B, "Report log"),
            (FILE_C, "Unrelated file"),
        ],
    )
    .await;

    // --- PART 1: Shared parent (root) connection granted to both Sales & Finance desks ---
    let parent_disc = install_and_discover(&journey, root, "root-sheets", &account).await;
    let parent_conn = review_and_activate(
        &journey,
        &parent_disc,
        &account,
        &[("append_values", false), ("get_values", false)],
        &[
            (FILE_A, "append_values"),
            (FILE_A, "get_values"),
            (FILE_B, "append_values"),
        ],
    )
    .await;

    let sales_wf =
        WorkflowId::new(Uuid::parse_str("38739d76-5ebc-4c0d-a3a6-38aa3e29928a").unwrap());
    let sales_bind = publish_and_bind_on_desk(
        &journey,
        sales_lead,
        sales_desk,
        &parent_conn,
        sales_wf,
        "Sales append lead",
        VERBATIM_ONE_DOC,
        "sales",
        &["append_values"],
        json!({}),
    )
    .await
    .unwrap();

    let finance_wf =
        WorkflowId::new(Uuid::parse_str("ed309746-dc0d-437c-9c2a-0b01063b2bd0").unwrap());
    let finance_bind = publish_and_bind_on_desk(
        &journey,
        finance_lead,
        finance_desk,
        &parent_conn,
        finance_wf,
        "Finance read & report",
        VERBATIM_TWO_DOCS,
        "reporting",
        &["get_values", "append_values"],
        json!({}),
    )
    .await
    .unwrap();

    // Sales appends unique lead to FILE_A.
    let unique_lead = "LEAD-J-2026-001";
    journey.server.script_sheets([append_reply(FILE_A)]);
    let sales_run = admit_on_desk(
        &journey,
        sales_desk,
        sales_bind,
        "journey-sales-1",
        json!({"lead_id": unique_lead, "company": "Acme Corp"}),
    )
    .await
    .unwrap();
    drive_fixture(&journey, sales_run).await;
    let sales_writes = journey.server.sheets_recorded_writes();
    assert_eq!(sales_writes.len(), 1);
    assert_eq!(sales_writes[0]["arguments"]["spreadsheetId"], json!(FILE_A));
    assert_eq!(sales_writes[0]["arguments"]["range"], json!("Leads!A:B"));
    assert_eq!(
        sales_writes[0]["arguments"]["values"],
        json!([[unique_lead, "Acme Corp"]])
    );

    // Finance reads FILE_A in a separate run and records a report in FILE_B.
    journey.server.script_sheets([
        get_values_reply(json!([[unique_lead, "Acme Corp"]])),
        append_reply(FILE_B),
    ]);
    let finance_run = admit_on_desk(
        &journey,
        finance_desk,
        finance_bind,
        "journey-fin-1",
        json!({"report_id": "RPT-001"}),
    )
    .await
    .unwrap();
    drive_fixture(&journey, finance_run).await;
    let read_out: Value = sqlx::query_scalar(
        "SELECT committed_output FROM workflow_executions
         WHERE company_id=$1 AND run_id=$2 AND step_id='read_leads'",
    )
    .bind(company)
    .bind(finance_run)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(
        read_out["structuredContent"]["values"][0][0],
        json!(unique_lead),
        "Finance run must observe Sales's unique lead ID"
    );
    let writes_after_fin = journey.server.sheets_recorded_writes();
    assert_eq!(writes_after_fin.len(), 2);
    assert_eq!(
        writes_after_fin[1]["arguments"]["spreadsheetId"],
        json!(FILE_B)
    );
    assert_eq!(writes_after_fin[1]["arguments"]["range"], json!("Runs!A:B"));
    assert_eq!(
        writes_after_fin[1]["arguments"]["values"],
        json!([["RPT-001", "Read completed"]])
    );

    // Change Google title of FILE_A -> repeat Finance read still works because ID is fixed!
    journey.server.install_sheets_fixture([
        (FILE_A, "Renamed 2026 Leads Title"),
        (FILE_B, "Report log"),
        (FILE_C, "Unrelated file"),
    ]);
    journey.server.script_sheets([
        get_values_reply(json!([[unique_lead, "Acme Corp"]])),
        append_reply(FILE_B),
    ]);
    let fin_after_rename = admit_on_desk(
        &journey,
        finance_desk,
        finance_bind,
        "journey-fin-rename",
        json!({"report_id": "RPT-002"}),
    )
    .await
    .unwrap();
    drive_fixture(&journey, fin_after_rename).await;
    let rename_state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(company)
            .bind(fin_after_rename)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    assert_eq!(rename_state, "succeeded");

    // Try a 3rd file (FILE_C, not granted on parent_conn) -> blocked with 0 outbound calls!
    let calls_before_blocked = journey.server.counts().calls;
    let third_wf = WorkflowId::new(Uuid::new_v4());
    let third_yaml = VERBATIM_ONE_DOC
        .replace(
            "38739d76-5ebc-4c0d-a3a6-38aa3e29928a",
            &third_wf.to_string(),
        )
        .replace(FILE_A, FILE_C);
    assert!(
        publish_and_bind_on_desk(
            &journey,
            sales_lead,
            sales_desk,
            &parent_conn,
            third_wf,
            "Third file attempt",
            &third_yaml,
            "sales",
            &["append_values"],
            json!({}),
        )
        .await
        .is_err(),
        "ungranted 3rd file must be refused before execution"
    );
    assert_eq!(journey.server.counts().calls, calls_before_blocked);

    // --- PART 2: Separate sibling connections with disjoint rights, unauthorized sibling,
    //             approval UI rendering, and revocation during review ---
    let sales_own_disc =
        install_and_discover(&journey, sales_unit, "sales-only-sheets", &account).await;
    // Sales connection: ONLY (FILE_A, append_values) with approval_required=true!
    let sales_own_conn = review_and_activate(
        &journey,
        &sales_own_disc,
        &account,
        &[("append_values", true)],
        &[(FILE_A, "append_values")],
    )
    .await;

    let fin_own_disc =
        install_and_discover(&journey, finance_unit, "finance-only-sheets", &account).await;
    // Finance connection: ONLY (FILE_A, get_values) + (FILE_B, append_values)!
    let fin_own_conn = review_and_activate(
        &journey,
        &fin_own_disc,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    // Unauthorized sibling (Legal) trying to bind Sales's sibling connection -> refused, 0 calls!
    let legal_wf = WorkflowId::new(Uuid::new_v4());
    let legal_yaml = VERBATIM_ONE_DOC.replace(
        "38739d76-5ebc-4c0d-a3a6-38aa3e29928a",
        &legal_wf.to_string(),
    );
    assert!(
        publish_and_bind_on_desk(
            &journey,
            legal_lead,
            legal_desk,
            &sales_own_conn,
            legal_wf,
            "Legal cross-sibling attempt",
            &legal_yaml,
            "sales",
            &["append_values"],
            json!({}),
        )
        .await
        .is_err(),
        "unauthorized sibling desk must not bind Sales's connection"
    );
    assert_eq!(journey.server.counts().calls, calls_before_blocked);

    // Sales approval-required workflow parks in `action_approval` -> inspect approval UI HTML!
    let owner_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
    )
    .bind(company)
    .bind(journey.fixture.owner.id)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    let sales_rev_wf = WorkflowId::new(Uuid::new_v4());
    let sales_rev_yaml = format!(
        r#"format_version: 1
workflow_id: {sales_rev_wf}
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
      "Sales leads": "{FILE_A}"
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
          range: {{literal: "Leads!A:B"}}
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
    );
    let sales_rev_bind = publish_and_bind_on_desk(
        &journey,
        sales_lead,
        sales_desk,
        &sales_own_conn,
        sales_rev_wf,
        "Sales reviewed append",
        &sales_rev_yaml,
        "sales",
        &["append_values"],
        json!({"reviewers": [{"kind": "principal", "id": owner_principal}]}),
    )
    .await
    .unwrap();
    let sales_rev_run = admit_on_desk(
        &journey,
        sales_desk,
        sales_rev_bind,
        "journey-sales-review",
        json!({"lead_id": "LEAD-REVOKED-1", "company": "RevokeCo"}),
    )
    .await
    .unwrap();
    drive_fixture(&journey, sales_rev_run).await;

    let decision_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id=$1 AND run_id=$2 AND subject_kind='action_approval'",
    )
    .bind(company)
    .bind(sales_rev_run)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();

    // Load actual decision review HTML page -> asserts reviewer sees name, stable ID, range,
    // tool/effect, and approval mode!
    let api = Box::pin(Api::new(&journey)).await;
    let decision_html = resp_text(
        api.ui_get(&format!(
            "/ui/workflow-decisions/{decision_id}?company_id={company}"
        ))
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        decision_html.contains("data-sheets-approval-review"),
        "decision page must render Google Sheets reviewer card: {decision_html}"
    );
    assert!(decision_html.contains("Sales leads"));
    assert!(decision_html.contains(FILE_A));
    assert!(decision_html.contains("Leads!A:B"));
    assert!(decision_html.contains("append_values"));
    assert!(decision_html.contains("Write"));
    assert!(decision_html.contains("Require approval"));

    // Revoke Sales's sibling connection DURING pending review!
    journey
        .env
        .mcp_use_cases
        .delete(journey.fixture.owner.id, &sales_own_conn)
        .await
        .unwrap();

    // Approving after revocation must dispatch ZERO blocked calls!
    let review_json = api
        .request(
            "GET",
            &format!("/workflow-decisions/{decision_id}"),
            json!(null),
            StatusCode::OK,
        )
        .await;
    api.request(
        "POST",
        &format!("/workflow-decisions/{decision_id}/submit"),
        json!({
            "command_key": "approve-after-revoke",
            "expected_revision": review_json["revision"],
            "expected_artifact": review_json["artifact_digest"],
            "choice": "approve",
            "data": {}
        }),
        StatusCode::OK,
    )
    .await;
    let calls_before_revoked_dispatch = journey.server.counts().calls;
    drive_fixture(&journey, sales_rev_run).await;
    assert_eq!(
        journey.server.counts().calls,
        calls_before_revoked_dispatch,
        "revoking grant during review must dispatch ZERO blocked calls"
    );
    let revoked_run_state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(company)
            .bind(sales_rev_run)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    assert_eq!(
        revoked_run_state, "failed",
        "approved run after grant revocation must settle to terminal failed"
    );

    // Finance's independent sibling connection still succeeds after Sales's grant was revoked!
    let fin_own_wf = WorkflowId::new(Uuid::new_v4());
    let fin_own_yaml = VERBATIM_TWO_DOCS.replace(
        "ed309746-dc0d-437c-9c2a-0b01063b2bd0",
        &fin_own_wf.to_string(),
    );
    let fin_own_bind = publish_and_bind_on_desk(
        &journey,
        finance_lead,
        finance_desk,
        &fin_own_conn,
        fin_own_wf,
        "Finance sibling run",
        &fin_own_yaml,
        "reporting",
        &["get_values", "append_values"],
        json!({}),
    )
    .await
    .unwrap();
    journey.server.script_sheets([
        get_values_reply(json!([[unique_lead, "Acme Corp"]])),
        append_reply(FILE_B),
    ]);
    let fin_own_run = admit_on_desk(
        &journey,
        finance_desk,
        fin_own_bind,
        "journey-fin-sibling",
        json!({"report_id": "RPT-SIB-1"}),
    )
    .await
    .unwrap();
    drive_fixture(&journey, fin_own_run).await;
    let fin_sib_state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(company)
            .bind(fin_own_run)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    assert_eq!(fin_sib_state, "succeeded");

    // --- PART 3: Run diagnostics step HTML explains `-32021` (`mcp.interaction_required`)
    //             and directs owner to inspect Google sharing list ---
    journey.server.script_sheets([SheetsReply::rpc_error(json!({
        "code": -32021,
        "message": "MissingRequiredClientCapability: elicitation required"
    }))]);
    let diag_run = admit_on_desk(
        &journey,
        finance_desk,
        fin_own_bind,
        "journey-fin-elicit",
        json!({"report_id": "RPT-ELICIT"}),
    )
    .await
    .unwrap();
    drive_fixture(&journey, diag_run).await;
    let diag_exec: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND step_id='read_leads'",
    )
    .bind(company)
    .bind(diag_run)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    let step_html = resp_text(
        api.ui_get(&format!(
            "/ui/workflow-runs/{diag_run}/steps/{diag_exec}?company_id={company}"
        ))
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        step_html.contains(r#"data-mcp-failure-guidance="mcp.interaction_required""#),
        "step diagnostics must show interaction_required recovery callout: {step_html}"
    );
    assert!(
        step_html.contains("MissingRequiredClientCapability") && step_html.contains("sharing"),
        "step diagnostics must explain Google sharing inspection: {step_html}"
    );
}
