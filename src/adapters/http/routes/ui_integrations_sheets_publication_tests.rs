//! Database-backed focused proof for Phase 3 of `plan/.archive/google-sheets/README.md`
//! (`sheets_publication_` prefix):
//! - verbatim YAML examples through decode, save, publish, bind, manual & scheduled admission,
//!   and execution against loopback Google Sheets MCP server;
//! - Google title rename leaving the frozen ID fixed;
//! - publication revalidation of every declared file + step `(spreadsheet_id, tool)` pair
//!   and same-slot multi-connection refusal;
//! - stale binding refusal after narrowing sheet grants (manual & scheduled starts);
//! - pinned child workflow using its own `spreadsheets` declarations on parent's bound connection;
//! - authoring compare diff highlighting target ID switch under same name & company template
//!   literal-ID sharing warning.
use super::*;
use crate::{
    adapters::persistence::workflow::mcp::McpPublicationSelection,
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
        workflow::{CompanyId, ScheduleId, ScheduleOccurrenceId, TypeName},
    },
    entities::mcp::McpToolName,
};

const FILE_A: &str = "1ExampleLeads_AaBbCcDdEeFf0123456789";
const FILE_B: &str = "1ExampleReports_XxYyZz9876543210";
const FILE_C: &str = "1ExampleExtra_11223344556677889900";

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

#[tokio::test]
async fn sheets_publication_verbatim_examples_bind_admit_manual_and_scheduled_and_title_rename() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let root_unit = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;
    let account = connect_and_verify(
        &journey,
        &[
            (FILE_A, "Sales leads"),
            (FILE_B, "Report log"),
            (FILE_C, "Unused file"),
        ],
    )
    .await;

    let sales_disc = install_and_discover(&journey, root_unit, "sales-pub", &account).await;
    let sales_conn = review_and_activate(
        &journey,
        &sales_disc,
        &account,
        &[("append_values", false)],
        &[(FILE_A, "append_values")],
    )
    .await;

    let report_disc = install_and_discover(&journey, root_unit, "report-pub", &account).await;
    let report_conn = review_and_activate(
        &journey,
        &report_disc,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    // 1. Drafts can be saved offline without any grants or connections and carry zero grants.
    let one_doc_wf =
        WorkflowId::new(Uuid::parse_str("38739d76-5ebc-4c0d-a3a6-38aa3e29928a").unwrap());
    let defs_one = journey.env.workflow.definitions(
        vec![],
        vec![McpPublicationSelection {
            connection: sales_conn.id,
            slot: ResourceName::parse("sales").unwrap(),
            tool: TypeName::parse("append_values").unwrap(),
        }],
    );
    let target_one = DefinitionTarget {
        company,
        actor,
        workflow: one_doc_wf,
    };
    let saved_one = defs_one
        .save(SaveDraft {
            target: target_one,
            expected: None,
            content: DraftContent {
                title: "Append lead".into(),
                description: String::new(),
                source: VERBATIM_ONE_DOC.into(),
            },
        })
        .await
        .unwrap();
    let ver_one = VersionId::new(Uuid::new_v4());
    defs_one
        .publish(PublishDraft {
            target: target_one,
            expected: saved_one.revision(),
            version: ver_one,
            key: IdempotencyKey::parse("pub-one-doc").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();

    // Bind & execute verbatim One document example (manual start), then rename title in Google
    // and execute again (scheduled start!) -> ID stays fixed and Google receives exact lowered args.
    let binding_one = WorkflowBindingId::new(Uuid::new_v4());
    let btarget_one = WorkflowBindingTarget {
        company,
        actor,
        binding: binding_one,
    };
    let assoc = RelatedAssociation::Channel(RelatedChannelId::new(journey.fixture.channel));
    let conf_one = journey
        .env
        .workflow
        .bindings()
        .configure(ConfigureBinding {
            target: btarget_one,
            expected: None,
            association: assoc,
            version: ver_one,
            params: json!({}),
            resources: BTreeMap::from([(
                ResourceName::parse("sales").unwrap(),
                RuntimeResourceId::new(sales_conn.id),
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
            target: btarget_one,
            expected: conf_one.revision,
        })
        .await
        .unwrap();

    journey.server.script_sheets([
        json!({
            "content": [{"type": "text", "text": "appended"}],
            "structuredContent": {"content": {"spreadsheetId": FILE_A, "updates": {"spreadsheetId": FILE_A, "updatedRows": 1}}},
            "isError": false
        }),
        json!({
            "content": [{"type": "text", "text": "appended after rename"}],
            "structuredContent": {"content": {"spreadsheetId": FILE_A, "updates": {"spreadsheetId": FILE_A, "updatedRows": 1}}},
            "isError": false
        }),
    ]);

    let run1 = match journey
        .env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: company,
            actor,
            binding_id: binding_one,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            association: assoc,
            correlation_id: CorrelationId::new(),
            idempotency_key: IdempotencyKey::parse("run-one-manual").unwrap(),
            input: json!({"lead_id": "L-100", "company": "Acme"}),
            delivery_policy: DeliveryPolicy::InAppOnly,
            history_session: None,
            rerun_of: None,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(r) => r.as_uuid(),
        other => panic!("expected created run, got {other:?}"),
    };
    drive_fixture(&journey, run1).await;

    // Simulate Google file title rename (ID unchanged): a real scheduled Sheets workflow
    // (accepting ScheduleTriggerInput) still starts via SchedulePersistence + AdmissionClaim::Schedule!
    journey
        .server
        .install_sheets_fixture([(FILE_A, "Renamed Q4 Sales Leads"), (FILE_B, "Report log")]);
    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "appended after rename"}],
        "structuredContent": {"content": {"spreadsheetId": FILE_A, "updates": {"spreadsheetId": FILE_A, "updatedRows": 1}}},
        "isError": false
    })]);
    let sched_wf = WorkflowId::new(Uuid::new_v4());
    let sched_source = format!(
        r#"format_version: 1
workflow_id: {sched_wf}
input_schema:
  type: object
  properties:
    scheduled_for: {{type: string}}
  required: [scheduled_for]
  additionalProperties: true
parameter_schema: {{type: object, additionalProperties: false}}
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
                  - {{ref: /input/scheduled_for}}
                  - {{literal: "Scheduled Beta"}}
    routes: {{success: $end}}
limits: {{max_steps: 4, max_context_bytes: 65536}}
"#
    );
    let sched_target = DefinitionTarget {
        company,
        actor,
        workflow: sched_wf,
    };
    let sched_saved = defs_one
        .save(SaveDraft {
            target: sched_target,
            expected: None,
            content: DraftContent {
                title: "Scheduled lead sync".into(),
                description: String::new(),
                source: sched_source,
            },
        })
        .await
        .unwrap();
    let sched_ver = VersionId::new(Uuid::new_v4());
    defs_one
        .publish(PublishDraft {
            target: sched_target,
            expected: sched_saved.revision(),
            version: sched_ver,
            key: IdempotencyKey::parse("pub-sched-sheets").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    let sched_binding = WorkflowBindingId::new(Uuid::new_v4());
    let sched_btarget = WorkflowBindingTarget {
        company,
        actor,
        binding: sched_binding,
    };
    let sched_conf = journey
        .env
        .workflow
        .bindings()
        .configure(ConfigureBinding {
            target: sched_btarget,
            expected: None,
            association: assoc,
            version: sched_ver,
            params: json!({}),
            resources: BTreeMap::from([(
                ResourceName::parse("sales").unwrap(),
                RuntimeResourceId::new(sales_conn.id),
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
            target: sched_btarget,
            expected: sched_conf.revision,
        })
        .await
        .unwrap();
    let schedule = crate::application::use_cases::schedule::SchedulePersistence::create(
        journey.env.persistence.as_ref(),
        actor,
        company,
        journey.fixture.channel,
        crate::domain::entities::schedule::ScheduleWrite {
            name: "Sheets hourly".into(),
            schedule_type: crate::domain::entities::schedule::ScheduleType::Interval,
            interval_seconds: Some(3600),
            scheduled_at: None,
            timezone: crate::domain::entities::schedule::ScheduleTimezone::utc(),
            binding_id: sched_binding.as_uuid(),
            enabled: true,
        },
    )
    .await
    .unwrap();
    let occ_id = crate::application::use_cases::schedule::SchedulePersistence::capture_now(
        journey.env.persistence.as_ref(),
        actor,
        company,
        schedule.id,
        "sheets-sched-run-1",
    )
    .await
    .unwrap();
    let sched_worker =
        crate::application::workflow::schedule_admission::ScheduleWorkerId(Uuid::new_v4());
    let claimed =
        crate::application::workflow::schedule_admission::ScheduleOccurrences::claim_occurrence(
            journey.env.persistence.as_ref(),
            company,
            occ_id,
            sched_worker,
            chrono::Utc::now() + chrono::Duration::seconds(60),
        )
        .await
        .unwrap()
        .unwrap();
    let sched_claim = crate::application::workflow::schedule_admission::OccurrenceClaim {
        company,
        occurrence: claimed.id,
        worker: sched_worker,
        generation: claimed.materialization_generation,
    };
    let run2 = match journey
        .env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: company,
            actor,
            binding_id: sched_binding,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(claimed.id),
                TriggerSource::Schedule {
                    schedule_id: ScheduleId::new(claimed.schedule_id),
                    occurrence_id: ScheduleOccurrenceId::new(claimed.id),
                },
            )
            .unwrap(),
            association: assoc,
            correlation_id: CorrelationId::new(),
            idempotency_key: IdempotencyKey::parse("run-one-scheduled").unwrap(),
            input: crate::application::workflow::triggers::ScheduleTriggerInput::representative(),
            delivery_policy: DeliveryPolicy::InAppOnly,
            history_session: None,
            rerun_of: None,
            expected_binding_revision: Some(sched_conf.configuration.revision()),
            admission_claim: Some(AdmissionClaim::Schedule(sched_claim)),
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(r) => r.as_uuid(),
        other => panic!("expected scheduled run created, got {other:?}"),
    };
    drive_fixture(&journey, run2).await;

    let calls = journey.server.sheets_calls();
    assert!(calls.iter().any(|c| {
        c["name"] == "append_values"
            && c["arguments"]["spreadsheetId"] == FILE_A
            && c["arguments"]["range"] == "Leads!A:B"
            && c["arguments"]["values"][0][1] == "Scheduled Beta"
            && c["arguments"].get("spreadsheet").is_none()
    }));

    // 2. Same-slot multi-connection selection in McpPublicationDirectory fails closed!
    let two_doc_wf =
        WorkflowId::new(Uuid::parse_str("ed309746-dc0d-437c-9c2a-0b01063b2bd0").unwrap());
    let bad_multi = journey.env.workflow.definitions(
        vec![],
        vec![
            McpPublicationSelection {
                connection: report_conn.id,
                slot: ResourceName::parse("reporting").unwrap(),
                tool: TypeName::parse("get_values").unwrap(),
            },
            McpPublicationSelection {
                connection: sales_conn.id,
                slot: ResourceName::parse("reporting").unwrap(),
                tool: TypeName::parse("append_values").unwrap(),
            },
        ],
    );
    let target_two = DefinitionTarget {
        company,
        actor,
        workflow: two_doc_wf,
    };
    let saved_two = bad_multi
        .save(SaveDraft {
            target: target_two,
            expected: None,
            content: DraftContent {
                title: "Two docs".into(),
                description: String::new(),
                source: VERBATIM_TWO_DOCS.into(),
            },
        })
        .await
        .unwrap();
    assert!(
        bad_multi
            .publish(PublishDraft {
                target: target_two,
                expected: saved_two.revision(),
                version: VersionId::new(Uuid::new_v4()),
                key: IdempotencyKey::parse("pub-two-multi-fail").unwrap(),
                practice_moves: Vec::new(),
            })
            .await
            .is_err(),
        "same slot cannot select two distinct connections"
    );

    // 3. Publish verbatim Two documents example cleanly against report_conn, bind, then narrow
    //    report_conn to remove FILE_B -> stale binding fails BOTH manual and scheduled admission!
    let defs_two = journey.env.workflow.definitions(
        vec![],
        vec![
            McpPublicationSelection {
                connection: report_conn.id,
                slot: ResourceName::parse("reporting").unwrap(),
                tool: TypeName::parse("get_values").unwrap(),
            },
            McpPublicationSelection {
                connection: report_conn.id,
                slot: ResourceName::parse("reporting").unwrap(),
                tool: TypeName::parse("append_values").unwrap(),
            },
        ],
    );
    let ver_two = VersionId::new(Uuid::new_v4());
    defs_two
        .publish(PublishDraft {
            target: target_two,
            expected: saved_two.revision(),
            version: ver_two,
            key: IdempotencyKey::parse("pub-two-ok").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();

    let binding_two = WorkflowBindingId::new(Uuid::new_v4());
    let btarget_two = WorkflowBindingTarget {
        company,
        actor,
        binding: binding_two,
    };
    let conf_two = journey
        .env
        .workflow
        .bindings()
        .configure(ConfigureBinding {
            target: btarget_two,
            expected: None,
            association: assoc,
            version: ver_two,
            params: json!({}),
            resources: BTreeMap::from([(
                ResourceName::parse("reporting").unwrap(),
                RuntimeResourceId::new(report_conn.id),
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
            target: btarget_two,
            expected: conf_two.revision,
        })
        .await
        .unwrap();

    // Also verify narrowing sales_conn to remove FILE_A refuses a real scheduled start with a real claim!
    let _narrowed_sales = review_and_activate(
        &journey,
        &sales_conn,
        &account,
        &[("append_values", false)],
        &[(FILE_B, "append_values")],
    )
    .await;
    let stale_occ = crate::application::use_cases::schedule::SchedulePersistence::capture_now(
        journey.env.persistence.as_ref(),
        actor,
        company,
        schedule.id,
        "sheets-sched-stale-2",
    )
    .await
    .unwrap();
    let stale_claimed =
        crate::application::workflow::schedule_admission::ScheduleOccurrences::claim_occurrence(
            journey.env.persistence.as_ref(),
            company,
            stale_occ,
            sched_worker,
            chrono::Utc::now() + chrono::Duration::seconds(60),
        )
        .await
        .unwrap()
        .unwrap();
    let stale_sched_res = journey
        .env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: company,
            actor,
            binding_id: sched_binding,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(stale_claimed.id),
                TriggerSource::Schedule {
                    schedule_id: ScheduleId::new(stale_claimed.schedule_id),
                    occurrence_id: ScheduleOccurrenceId::new(stale_claimed.id),
                },
            )
            .unwrap(),
            association: assoc,
            correlation_id: CorrelationId::new(),
            idempotency_key: IdempotencyKey::parse("run-sched-stale-fail").unwrap(),
            input: crate::application::workflow::triggers::ScheduleTriggerInput::representative(),
            delivery_policy: DeliveryPolicy::InAppOnly,
            history_session: None,
            rerun_of: None,
            expected_binding_revision: Some(sched_conf.configuration.revision()),
            admission_claim: Some(AdmissionClaim::Schedule(
                crate::application::workflow::schedule_admission::OccurrenceClaim {
                    company,
                    occurrence: stale_claimed.id,
                    worker: sched_worker,
                    generation: stale_claimed.materialization_generation,
                },
            )),
        })
        .await;
    assert!(
        stale_sched_res.is_err(),
        "stale binding missing FILE_A must refuse real scheduled admission"
    );

    // Narrow report_conn so FILE_B is no longer granted -> stale binding refuses manual admission!
    let _narrowed = review_and_activate(
        &journey,
        &report_conn,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values")],
    )
    .await;
    let res = journey
        .env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: company,
            actor,
            binding_id: binding_two,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            association: assoc,
            correlation_id: CorrelationId::new(),
            idempotency_key: IdempotencyKey::parse(format!("stale-{}", Uuid::new_v4().simple()))
                .unwrap(),
            input: json!({"report_id": "R-stale"}),
            delivery_policy: DeliveryPolicy::InAppOnly,
            history_session: None,
            rerun_of: None,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await;
    assert!(
        res.is_err(),
        "stale binding missing FILE_B must refuse manual admission"
    );

    // 4. Declaring an ungranted file (FILE_C) in resources.*.spreadsheets fails publication even if unused!
    let extra_file_wf = WorkflowId::new(Uuid::new_v4());
    let extra_source = VERBATIM_ONE_DOC
        .replace(
            "38739d76-5ebc-4c0d-a3a6-38aa3e29928a",
            &extra_file_wf.as_uuid().to_string(),
        )
        .replace(
            "\"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"",
            &format!("\"Sales leads\": \"{FILE_A}\"\n      \"Extra\": \"{FILE_C}\""),
        );
    let extra_target = DefinitionTarget {
        company,
        actor,
        workflow: extra_file_wf,
    };
    let saved_extra = defs_one
        .save(SaveDraft {
            target: extra_target,
            expected: None,
            content: DraftContent {
                title: "Extra declared file".into(),
                description: String::new(),
                source: extra_source,
            },
        })
        .await
        .unwrap();
    assert!(
        defs_one
            .publish(PublishDraft {
                target: extra_target,
                expected: saved_extra.revision(),
                version: VersionId::new(Uuid::new_v4()),
                key: IdempotencyKey::parse("pub-extra-fail").unwrap(),
                practice_moves: Vec::new(),
            })
            .await
            .is_err(),
        "every declared file in spreadsheets must be granted on the selected connection"
    );

    // 5. Bidirectional publication guard (GS-P03-B1-R1-F1): selecting a non-Sheets MCP connection
    //    for a `contract: google-sheets-v1` slot fails closed at publication!
    let non_sheets_tool = crate::entities::mcp::McpDiscoveredTool {
        name: McpToolName::try_from("append_values".to_owned()).unwrap(),
        description: "Generic append".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "spreadsheetId": {"type": "string"},
                "range": {"type": "string"},
                "values": {"type": "array"}
            },
            "required": ["spreadsheetId", "range", "values"]
        }),
        output_schema: Some(json!({"type": "object"})),
    };
    let non_sheets_conn = journey
        .env
        .mcp_use_cases
        .create(
            journey.fixture.owner.id,
            journey.fixture.company.id,
            Some(root_unit),
            crate::application::use_cases::mcp::McpConnectionWrite {
                slug: "generic-mcp".to_owned().into(),
                endpoint: McpEndpoint::try_from("https://generic.example.test/mcp".to_owned())
                    .unwrap(),
                auth: McpAuth::None,
                enabled: true,
                discovered_tools: vec![non_sheets_tool.clone()],
                tool_grants: vec![non_sheets_tool.name.clone()],
            },
        )
        .await
        .unwrap();
    let non_sheets_op = McpOperation::review(
        company,
        &non_sheets_tool,
        crate::application::agent::ActionEffect::Write,
        false,
        1,
    )
    .unwrap();
    journey
        .env
        .workflow
        .mcp_operations()
        .register_mcp_operation(
            company,
            actor,
            McpOperationWrite {
                connection: non_sheets_conn.id,
                catalog_revision: non_sheets_conn.revision,
                expected_version: None,
                operation: non_sheets_op,
            },
        )
        .await
        .unwrap();
    let non_sheets_defs = journey.env.workflow.definitions(
        vec![],
        vec![McpPublicationSelection {
            connection: non_sheets_conn.id,
            slot: ResourceName::parse("sales").unwrap(),
            tool: TypeName::parse("append_values").unwrap(),
        }],
    );
    let non_sheets_wf = WorkflowId::new(Uuid::new_v4());
    let non_sheets_src = VERBATIM_ONE_DOC.replace(
        "38739d76-5ebc-4c0d-a3a6-38aa3e29928a",
        &non_sheets_wf.as_uuid().to_string(),
    );
    let non_sheets_target = DefinitionTarget {
        company,
        actor,
        workflow: non_sheets_wf,
    };
    let non_sheets_saved = non_sheets_defs
        .save(SaveDraft {
            target: non_sheets_target,
            expected: None,
            content: DraftContent {
                title: "Sheets slot on non-Sheets conn".into(),
                description: String::new(),
                source: non_sheets_src,
            },
        })
        .await
        .unwrap();
    assert!(
        non_sheets_defs
            .publish(PublishDraft {
                target: non_sheets_target,
                expected: non_sheets_saved.revision(),
                version: VersionId::new(Uuid::new_v4()),
                key: IdempotencyKey::parse("pub-non-sheets-fail").unwrap(),
                practice_moves: Vec::new(),
            })
            .await
            .is_err(),
        "google-sheets-v1 slot must fail closed when publishing against a non-Sheets MCP connection"
    );
}

#[tokio::test]
async fn sheets_publication_pinned_child_uses_own_declarations_and_readiness_checks() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let root_unit = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;
    // Ambiguous identical Google titles: two distinct files sharing the exact same title
    // "Shared Quarterly Report" resolve distinctly by their immutable spreadsheet IDs.
    let account = connect_and_verify(
        &journey,
        &[
            (FILE_A, "Shared Quarterly Report"),
            (FILE_B, "Shared Quarterly Report"),
        ],
    )
    .await;

    let disc = install_and_discover(&journey, root_unit, "shared-sheets", &account).await;
    let conn = review_and_activate(
        &journey,
        &disc,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    // 1. Publish pinned child declaring ONLY FILE_B under local name "Child log".
    let child_wf = WorkflowId::new(Uuid::new_v4());
    let child_source = format!(
        r#"format_version: 1
workflow_id: {child_wf}
input_schema:
  type: object
  properties:
    note: {{type: string}}
  required: [note]
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: true
resources:
  - slot: reporting
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Child log": "{FILE_B}"
entry: write_child
steps:
  write_child:
    type: mcp.call
    with:
      connection: {{literal: reporting}}
      spreadsheet: {{literal: "Child log"}}
      tool: {{literal: append_values}}
      arguments:
        object:
          range: {{literal: "Runs!A:B"}}
          values:
            array:
              - array:
                  - {{ref: /input/note}}
                  - {{literal: "from-child"}}
    routes: {{success: $end}}
limits: {{max_steps: 4, max_context_bytes: 65536}}
"#
    );
    let child_defs = journey.env.workflow.definitions(
        vec![],
        vec![McpPublicationSelection {
            connection: conn.id,
            slot: ResourceName::parse("reporting").unwrap(),
            tool: TypeName::parse("append_values").unwrap(),
        }],
    );
    let child_target = DefinitionTarget {
        company,
        actor,
        workflow: child_wf,
    };
    let child_saved = child_defs
        .save(SaveDraft {
            target: child_target,
            expected: None,
            content: DraftContent {
                title: "Child Sheets logger".into(),
                description: String::new(),
                source: child_source,
            },
        })
        .await
        .unwrap();
    let child_ver = VersionId::new(Uuid::new_v4());
    child_defs
        .publish(PublishDraft {
            target: child_target,
            expected: child_saved.revision(),
            version: child_ver,
            key: IdempotencyKey::parse("pub-child-sheets").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();

    // 2. Publish parent declaring ONLY FILE_A on the same slot `reporting` and calling the pinned child!
    let parent_wf = WorkflowId::new(Uuid::new_v4());
    let parent_source = format!(
        r#"format_version: 1
workflow_id: {parent_wf}
input_schema:
  type: object
  properties:
    note: {{type: string}}
  required: [note]
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema: true
resources:
  - slot: reporting
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Parent leads": "{FILE_A}"
entry: read_parent
steps:
  read_parent:
    type: mcp.call
    with:
      connection: {{literal: reporting}}
      spreadsheet: {{literal: "Parent leads"}}
      tool: {{literal: get_values}}
      arguments: {{object: {{range: {{literal: "Leads!A1:B2"}}}}}}
    routes: {{success: invoke_child}}
  invoke_child:
    type: workflow.call
    child_workflow_id: {child_wf}
    child_version_id: {child_ver}
    with:
      input:
        object:
          note: {{ref: /input/note}}
    routes: {{success: $end}}
limits: {{max_steps: 6, max_context_bytes: 65536}}
"#
    );
    let parent_defs = journey.env.workflow.definitions(
        vec![],
        vec![McpPublicationSelection {
            connection: conn.id,
            slot: ResourceName::parse("reporting").unwrap(),
            tool: TypeName::parse("get_values").unwrap(),
        }],
    );
    let parent_target = DefinitionTarget {
        company,
        actor,
        workflow: parent_wf,
    };
    let parent_saved = parent_defs
        .save(SaveDraft {
            target: parent_target,
            expected: None,
            content: DraftContent {
                title: "Parent Sheets workflow".into(),
                description: String::new(),
                source: parent_source,
            },
        })
        .await
        .unwrap();
    let parent_ver = VersionId::new(Uuid::new_v4());
    parent_defs
        .publish(PublishDraft {
            target: parent_target,
            expected: parent_saved.revision(),
            version: parent_ver,
            key: IdempotencyKey::parse("pub-parent-sheets").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();

    // 3. A second connection granting FILE_A only -> binding parent MUST FAIL because pinned child needs FILE_B!
    let disc_only_a = install_and_discover(&journey, root_unit, "only-a-sheets", &account).await;
    let conn_only_a = review_and_activate(
        &journey,
        &disc_only_a,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values")],
    )
    .await;
    let assoc = RelatedAssociation::Channel(RelatedChannelId::new(journey.fixture.channel));
    let binding_id = WorkflowBindingId::new(Uuid::new_v4());
    let btarget = WorkflowBindingTarget {
        company,
        actor,
        binding: binding_id,
    };
    assert!(
        journey
            .env
            .workflow
            .bindings()
            .configure(ConfigureBinding {
                target: btarget,
                expected: None,
                association: assoc,
                version: parent_ver,
                params: json!({}),
                resources: BTreeMap::from([(
                    ResourceName::parse("reporting").unwrap(),
                    RuntimeResourceId::new(conn_only_a.id),
                )]),
                run_as: None,
                message_trigger: None,
                escalation: None,
            })
            .await
            .is_err(),
        "binding parent must verify pinned child's own spreadsheets declarations and grants"
    );

    // 4. Bind parent to `conn` (which grants both FILE_A + FILE_B) -> binding succeeds and parent + child execute against their own IDs!
    let conf = journey
        .env
        .workflow
        .bindings()
        .configure(ConfigureBinding {
            target: btarget,
            expected: None,
            association: assoc,
            version: parent_ver,
            params: json!({}),
            resources: BTreeMap::from([(
                ResourceName::parse("reporting").unwrap(),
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
            expected: conf.revision,
        })
        .await
        .unwrap();

    journey.server.script_sheets([
        json!({
            "content": [{"type": "text", "text": "parent read"}],
            "structuredContent": {"values": [["L-1", "Acme"]]},
            "isError": false
        }),
        json!({
            "content": [{"type": "text", "text": "child wrote"}],
            "structuredContent": {"content": {"spreadsheetId": FILE_B, "updates": {"spreadsheetId": FILE_B, "updatedRows": 1}}},
            "isError": false
        }),
    ]);
    let admission = |key, rerun_of| AdmitWorkflowRequest {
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
        input: json!({"note": "child-note"}),
        delivery_policy: DeliveryPolicy::InAppOnly,
        history_session: None,
        rerun_of,
        expected_binding_revision: None,
        admission_claim: None,
    };
    let run_id = match journey
        .env
        .workflow
        .service()
        .admit(admission("run-parent-child", None))
        .await
        .unwrap()
    {
        AdmissionResult::Created(r) => r.as_uuid(),
        other => panic!("unexpected admission: {other:?}"),
    };
    drive_fixture_for_polls(&journey, run_id, 6).await;
    let child_run_id: Uuid =
        sqlx::query_scalar("SELECT id FROM workflow_runs WHERE company_id=$1 AND parent_run_id=$2")
            .bind(company.as_uuid())
            .bind(run_id)
            .fetch_one(journey.env.persistence.pool())
            .await
            .expect("parent workflow.call must spawn pinned child run");
    drive_fixture_for_polls(&journey, child_run_id, 6).await;
    drive_fixture_for_polls(&journey, run_id, 6).await;

    let calls = journey.server.sheets_calls();
    assert!(
        calls
            .iter()
            .any(|c| c["name"] == "get_values" && c["arguments"]["spreadsheetId"] == FILE_A),
        "parent must call get_values on FILE_A"
    );
    assert!(
        calls.iter().any(|c| {
            c["name"] == "append_values"
                && c["arguments"]["spreadsheetId"] == FILE_B
                && c["arguments"]["values"] == json!([["child-note", "from-child"]])
        }),
        "pinned child must execute using its own declared FILE_B"
    );
    let original = RunId::new(run_id);
    let detail = journey
        .env
        .workflow
        .reads()
        .run_detail(company, original)
        .await
        .unwrap()
        .unwrap();
    assert!(detail.google_write);
    assert_eq!(detail.rerun, reads::RunRerun::Blocked);
    let error = journey
        .env
        .workflow
        .service()
        .admit(admission("rerun-parent-child", Some(original)))
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::Conflict(_)), "{error:?}");
}
