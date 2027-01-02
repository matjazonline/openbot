//! Focused compiler, publication-identity, lowering, diff, rebase, and export-warning proof
//! for Phase 3 of `plan/.archive/google-sheets/README.md` (`sheets_yaml_` prefix).
use super::*;
use crate::adapters::workflow_source::{WorkflowSourceDecoder, decode};
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::workflow::{
    authoring::{declared_spreadsheets, sheet_target_changes},
    publication::{self, DependencySnapshots, PublishedBundle, ToolSnapshot},
    registry::ToolContract,
};
use crate::domain::workflow::{
    CompanyId, Context, ResourceName, RunId, RunMetadata, StepId, TypeName, VersionId, WorkflowId,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// Verbatim "One document" example from `plan/.archive/google-sheets/README.md`.
pub(crate) const VERBATIM_ONE_DOCUMENT_YAML: &str = r#"format_version: 1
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

/// Verbatim "Two documents in one workflow" example from `plan/.archive/google-sheets/README.md`.
pub(crate) const VERBATIM_TWO_DOCUMENTS_YAML: &str = r#"format_version: 1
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

fn company() -> CompanyId {
    CompanyId::new(Uuid::from_u128(0x503))
}

fn sheets_tool_snapshot(slot: &str, tool: &str) -> ToolSnapshot {
    let (input_schema, output_schema, effect) = match tool {
        "get_spreadsheet" => (
            json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "includeGridData": {"type": "boolean"}
                },
                "required": ["spreadsheetId"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "properties": {"type": "object"}
                }
            }),
            ActionEffect::Read,
        ),
        "get_values" => (
            json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "range": {"type": "string"}
                },
                "required": ["spreadsheetId", "range"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {
                    "range": {"type": "string"},
                    "values": {"type": "array"}
                }
            }),
            ActionEffect::Read,
        ),
        "append_values" | "update_values" => (
            json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "range": {"type": "string"},
                    "values": {"type": "array"}
                },
                "required": ["spreadsheetId", "range", "values"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {
                    "updates": {"type": "object"}
                }
            }),
            ActionEffect::Write,
        ),
        other => panic!("unexpected sheets tool: {other}"),
    };
    ToolSnapshot {
        workflow: None,
        company_id: company(),
        contract: ToolContract {
            connection: Some(ResourceName::parse(slot).unwrap()),
            name: TypeName::parse(tool).unwrap(),
            input_schema,
            output_schema,
        },
        policy: ApprovedActionPolicy {
            capability: TypeName::parse(format!("mcp.{tool}")).unwrap(),
            policy_revision: 1,
            effect,
            recovery: ActionRecovery::Reconcile,
        },
    }
}

fn freeze_yaml(
    yaml: &str,
    tools: Vec<ToolSnapshot>,
    children: Vec<Arc<PublishedBundle>>,
) -> Result<PublishedBundle, Diagnostic> {
    let decoded = decode(yaml)?;
    publication::freeze(
        decoded,
        company(),
        VersionId::new(Uuid::from_u128(0x1001)),
        DependencySnapshots {
            tools,
            ..Default::default()
        },
        children,
    )
}

fn make_context<'a>(
    input: &'a Value,
    params: &'a Value,
    steps: &'a BTreeMap<StepId, Value>,
) -> Context<'a> {
    Context {
        input,
        params,
        step_outputs: steps,
        run: RunMetadata {
            binding: None,
            run_id: RunId::new(Uuid::from_u128(1)),
            parent_run_id: None,
            deadline: None,
        },
    }
}

#[test]
fn sheets_yaml_verbatim_one_document_example_compiles_freezes_reloads_and_prepares_exact_arguments()
{
    let bundle = freeze_yaml(
        VERBATIM_ONE_DOCUMENT_YAML,
        vec![sheets_tool_snapshot("sales", "append_values")],
        vec![],
    )
    .expect("verbatim one-document YAML must compile and freeze");

    // Verify immutable sheet_targets metadata in compiled representation and publication manifest.
    let targets = bundle.compiled().sheet_targets();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].step.as_str(), "save_lead");
    assert_eq!(targets[0].slot.as_str(), "sales");
    assert_eq!(targets[0].spreadsheet_name.as_str(), "Sales leads");
    assert_eq!(
        targets[0].spreadsheet_id.as_str(),
        "1ExampleLeads_AaBbCcDdEeFf0123456789"
    );
    assert_eq!(targets[0].tool.as_str(), "append_values");
    assert_eq!(targets[0].range.as_deref(), Some("Leads!A:B"));
    assert_eq!(
        bundle.manifest()["sheet_targets"][0]["spreadsheet_id"],
        "1ExampleLeads_AaBbCcDdEeFf0123456789"
    );

    // Round-trip through durable bundle storage (checks SEMANTIC_REVISION = 13 and hash identity).
    let stored = publication::store_bundle(&bundle).unwrap();
    let restored = publication::restore_bundle(&stored, &WorkflowSourceDecoder).unwrap();
    assert_eq!(restored.content_hash(), bundle.content_hash());
    assert_eq!(restored.compiled().sheet_targets(), targets);

    // Prepare step inputs and verify exact provider arguments (lowered spreadsheetId, stripped spreadsheet).
    let input = json!({"lead_id": "L-42", "company": "Acme Corp"});
    let params = json!({});
    let steps = BTreeMap::new();
    let ctx = make_context(&input, &params, &steps);
    let prepared = restored
        .prepare_step_inputs(&StepId::parse("save_lead").unwrap(), &ctx)
        .unwrap();
    let val = prepared.value();
    assert!(
        val.get("spreadsheet").is_none(),
        "author-only spreadsheet selector must be stripped from provider inputs"
    );
    assert_eq!(val["connection"], "sales");
    assert_eq!(val["tool"], "append_values");
    assert_eq!(
        val["arguments"],
        json!({
            "spreadsheetId": "1ExampleLeads_AaBbCcDdEeFf0123456789",
            "range": "Leads!A:B",
            "values": [["L-42", "Acme Corp"]]
        })
    );
}

#[test]
fn sheets_yaml_verbatim_two_documents_example_compiles_freezes_reloads_and_prepares_exact_arguments()
 {
    let bundle = freeze_yaml(
        VERBATIM_TWO_DOCUMENTS_YAML,
        vec![
            sheets_tool_snapshot("reporting", "get_values"),
            sheets_tool_snapshot("reporting", "append_values"),
        ],
        vec![],
    )
    .expect("verbatim two-documents YAML must compile and freeze");

    let stored = publication::store_bundle(&bundle).unwrap();
    let restored = publication::restore_bundle(&stored, &WorkflowSourceDecoder).unwrap();
    assert_eq!(restored.content_hash(), bundle.content_hash());
    assert_eq!(restored.compiled().sheet_targets().len(), 2);

    let input = json!({"report_id": "R-99"});
    let params = json!({});
    let steps = BTreeMap::new();
    let ctx = make_context(&input, &params, &steps);

    let read_prepared = restored
        .prepare_step_inputs(&StepId::parse("read_leads").unwrap(), &ctx)
        .unwrap();
    assert!(read_prepared.value().get("spreadsheet").is_none());
    assert_eq!(
        read_prepared.value()["arguments"],
        json!({
            "spreadsheetId": "1ExampleLeads_AaBbCcDdEeFf0123456789",
            "range": "Leads!A2:B101"
        })
    );

    let log_prepared = restored
        .prepare_step_inputs(&StepId::parse("log_read").unwrap(), &ctx)
        .unwrap();
    assert!(log_prepared.value().get("spreadsheet").is_none());
    assert_eq!(
        log_prepared.value()["arguments"],
        json!({
            "spreadsheetId": "1ExampleReports_XxYyZz9876543210",
            "range": "Runs!A:B",
            "values": [["R-99", "Read completed"]]
        })
    );
}

#[test]
fn sheets_yaml_resource_declarations_and_bounds() {
    let parse_err = |yaml: &str| {
        let decoded = decode(yaml).expect("valid YAML syntax");
        parse_workflow(&decoded, VersionId::new(Uuid::nil()))
            .err()
            .expect("expected parse error")
    };

    // 1. Duplicate resource slot name rejected.
    let dup_slot = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"",
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"\n  - slot: sales\n    kind: mcp\n    contract: google-sheets-v1\n    spreadsheets:\n      \"Other\": \"1OtherLeads_AaBbCcDdEeFf0123456789\"",
    );
    assert_eq!(parse_err(&dup_slot).code, "resource.duplicate_slot");

    // 2. Duplicate alias key within a slot rejected right at YAML decode with exact key span.
    let dup_key = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"",
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"\n      \"Sales leads\": \"1OtherLeads_AaBbCcDdEeFf0123456789\"",
    );
    let err = decode(&dup_key).expect_err("duplicate YAML key must be rejected");
    assert_eq!(err.code, "source.yaml");
    assert_eq!(err.span.line, 18);

    // 3. Duplicate spreadsheet ID under two aliases in one slot rejected.
    let dup_id = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"",
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"\n      \"Leads alias\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"",
    );
    assert_eq!(parse_err(&dup_id).code, "sheets.duplicate_id");

    // 4. Invalid spreadsheet names (surrounding whitespace, >80 bytes, control char) point at key span!
    for bad_name in [
        "\" Leads\"",
        "\"Leads \"",
        &format!("\"{}\"", "a".repeat(81)),
    ] {
        let bad = VERBATIM_ONE_DOCUMENT_YAML.replace("\"Sales leads\":", &format!("{bad_name}:"));
        let err = parse_err(&bad);
        assert_eq!(err.code, "sheets.invalid_name", "case {bad_name}");
        let span_text = &bad[err.span.start..err.span.end];
        assert!(
            !span_text.contains("1ExampleLeads"),
            "diagnostic span must point at offending key, not value: {span_text:?}"
        );
    }

    // 5. Invalid spreadsheet IDs (URL, gid, numeric value, binding object, >256 bytes).
    for (bad_val, expected_code) in [
        (
            "\"https://docs.google.com/spreadsheets/d/abc123/edit\"",
            "sheets.invalid_id",
        ),
        ("\"gid=12345\"", "sheets.invalid_id"),
        (&format!("\"{}\"", "A".repeat(257)), "sheets.invalid_id"),
        ("123456789", "syntax.string"),
        (
            "{literal: \"1ExampleLeads_AaBbCcDdEeFf0123456789\"}",
            "syntax.string",
        ),
        ("{ref: /input/lead_id}", "syntax.string"),
    ] {
        let bad =
            VERBATIM_ONE_DOCUMENT_YAML.replace("\"1ExampleLeads_AaBbCcDdEeFf0123456789\"", bad_val);
        assert_eq!(parse_err(&bad).code, expected_code, "case {bad_val}");
    }

    // 6. spreadsheets on a non-Sheets resource rejected; missing spreadsheets on google-sheets-v1 rejected.
    let non_sheets =
        VERBATIM_ONE_DOCUMENT_YAML.replace("contract: google-sheets-v1", "contract: other-v1");
    assert_eq!(parse_err(&non_sheets).code, "sheets.unexpected_declaration");

    let missing_map = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "    spreadsheets:\n      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"\n",
        "",
    );
    assert_eq!(parse_err(&missing_map).code, "sheets.declaration_required");

    // 7. Bounds at 32 (OK) and 33 (rejected) entries per slot, and 0 entries (rejected).
    let empty_map = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "    spreadsheets:\n      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"",
        "    spreadsheets: {}",
    );
    assert_eq!(parse_err(&empty_map).code, "sheets.declaration_count");

    let make_entries = |count: usize| -> String {
        let mut s =
            String::from("      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"\n");
        for i in 1..count {
            s.push_str(&format!(
                "      \"Sheet {i}\": \"1SheetId_{i:04}_AaBbCcDdEeFf\"\n"
            ));
        }
        s
    };
    let at_32 = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"\n",
        &make_entries(32),
    );
    assert!(parse_workflow(&decode(&at_32).unwrap(), VersionId::new(Uuid::nil())).is_ok());

    let at_33 = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "      \"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\"\n",
        &make_entries(33),
    );
    assert_eq!(parse_err(&at_33).code, "sheets.declaration_count");

    // 8. Same local name AND same ID on TWO DIFFERENT slots is permitted!
    let two_slots = r#"format_version: 1
workflow_id: 38739d76-5ebc-4c0d-a3a6-38aa3e29928a
input_schema: {type: object, additionalProperties: false}
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources:
  - slot: sales
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Leads": "1ExampleLeads_AaBbCcDdEeFf0123456789"
  - slot: finance
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Leads": "1ExampleLeads_AaBbCcDdEeFf0123456789"
entry: read_sales
steps:
  read_sales:
    type: mcp.call
    with:
      connection: {literal: sales}
      spreadsheet: {literal: "Leads"}
      tool: {literal: get_values}
      arguments: {object: {range: {literal: "Leads!A1:B2"}}}
    routes: {success: read_finance}
  read_finance:
    type: mcp.call
    with:
      connection: {literal: finance}
      spreadsheet: {literal: "Leads"}
      tool: {literal: get_values}
      arguments: {object: {range: {literal: "Leads!A1:B2"}}}
    routes: {success: $end}
limits: {max_steps: 4, max_context_bytes: 65536}
"#;
    let parsed = parse_workflow(&decode(two_slots).unwrap(), VersionId::new(Uuid::nil())).unwrap();
    assert_eq!(parsed.sheet_targets.len(), 2);
}

#[test]
fn sheets_yaml_step_resolution_ranges_values_and_runtime_substitution_refusal() {
    let parse_err = |yaml: &str| {
        let decoded = decode(yaml).expect("valid YAML");
        parse_workflow(&decoded, VersionId::new(Uuid::nil()))
            .err()
            .expect("expected error")
    };

    // Missing selector, dynamic selector, wrong case / unknown name.
    let missing_sel =
        VERBATIM_ONE_DOCUMENT_YAML.replace("      spreadsheet: {literal: \"Sales leads\"}\n", "");
    assert_eq!(parse_err(&missing_sel).code, "sheets.selector_required");

    let dynamic_sel = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "spreadsheet: {literal: \"Sales leads\"}",
        "spreadsheet: {ref: /input/lead_id}",
    );
    assert_eq!(parse_err(&dynamic_sel).code, "sheets.selector_literal");

    let wrong_case = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "spreadsheet: {literal: \"Sales leads\"}",
        "spreadsheet: {literal: \"sales leads\"}",
    );
    assert_eq!(parse_err(&wrong_case).code, "sheets.unknown_name");

    // User-supplied spreadsheetId in arguments.object, dynamic arguments, extra with field, unsupported tool.
    let user_id = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "range: {literal: \"Leads!A:B\"}",
        "spreadsheetId: {literal: \"1ExampleLeads_AaBbCcDdEeFf0123456789\"}\n          range: {literal: \"Leads!A:B\"}",
    );
    assert_eq!(parse_err(&user_id).code, "sheets.forbidden_spreadsheet_id");

    let dyn_args = VERBATIM_TWO_DOCUMENTS_YAML.replace(
        "arguments: {object: {range: {literal: \"Leads!A2:B101\"}}}",
        "arguments: {ref: /input}",
    );
    assert_eq!(parse_err(&dyn_args).code, "sheets.arguments_object");

    let extra_with = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "tool: {literal: append_values}",
        "tool: {literal: append_values}\n      file: {literal: extra}",
    );
    assert_eq!(parse_err(&extra_with).code, "sheets.extra_field");

    let unsupported_tool = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "tool: {literal: append_values}",
        "tool: {literal: clear_values}",
    );
    assert_eq!(parse_err(&unsupported_tool).code, "sheets.unsupported_tool");

    // with.spreadsheet on an unrelated step rejected.
    let unrelated = r#"format_version: 1
workflow_id: 38739d76-5ebc-4c0d-a3a6-38aa3e29928a
input_schema: {type: object, additionalProperties: false}
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources:
  - slot: generic
    kind: mcp
entry: run
steps:
  run:
    type: mcp.call
    with:
      connection: {literal: generic}
      spreadsheet: {literal: "Sales leads"}
      tool: {literal: ping}
      arguments: {object: {}}
    routes: {success: $end}
limits: {max_steps: 4, max_context_bytes: 65536}
"#;
    assert_eq!(parse_err(unrelated).code, "sheets.unexpected_selector");

    // Quoted tab names work; invalid / named / external / unbounded-for-get_values ranges rejected.
    let quoted_tab =
        VERBATIM_TWO_DOCUMENTS_YAML.replace("Leads!A2:B101", "'Q1 ''26 Leads'!A2:B101");
    assert!(parse_workflow(&decode(&quoted_tab).unwrap(), VersionId::new(Uuid::nil())).is_ok());

    for bad_range in [
        "SalesLeads",
        "[Book]Leads!A1:B2",
        "A1:B2",
        "Leads!A:B",
        "Leads!B2:A1",
    ] {
        let bad = VERBATIM_TWO_DOCUMENTS_YAML.replace("Leads!A2:B101", bad_range);
        assert_eq!(
            parse_err(&bad).code,
            "sheets.range_invalid",
            "range {bad_range}"
        );
    }

    // Static mixed-binding values validation: formula-leading literal and width mismatch rejected at compile time!
    let formula_literal = VERBATIM_TWO_DOCUMENTS_YAML.replace(
        "- {literal: \"Read completed\"}",
        "- {literal: \"=HYPERLINK(\\\"https://evil.example\\\")\"}",
    );
    assert_eq!(parse_err(&formula_literal).code, "sheets.cell_invalid");

    let too_wide = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "- {ref: /input/company}",
        "- {ref: /input/company}\n                  - {literal: \"third_col\"}",
    );
    assert_eq!(parse_err(&too_wide).code, "sheets.values_invalid");

    // Static Binding::Array payload exceeding 64 KiB (MAX_SHEETS_WRITE_BYTES) rejected at compile time!
    let big_cell = "x".repeat(4000);
    let mut big_rows = String::new();
    for _ in 0..17 {
        big_rows.push_str(&format!(
            "              - array:\n                  - {{literal: \"{big_cell}\"}}\n                  - {{ref: /input/company}}\n"
        ));
    }
    let oversized_array = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "              - array:\n                  - {ref: /input/lead_id}\n                  - {ref: /input/company}\n",
        &big_rows,
    );
    assert_eq!(parse_err(&oversized_array).code, "sheets.values_invalid");

    // Runtime prepare_step_inputs rejects runtime formula-leading cell & preserves fixed spreadsheetId!
    let bundle = freeze_yaml(
        VERBATIM_ONE_DOCUMENT_YAML,
        vec![sheets_tool_snapshot("sales", "append_values")],
        vec![],
    )
    .unwrap();
    let bad_input = json!({"lead_id": "=1+1", "company": "Acme"});
    let params = json!({});
    let steps = BTreeMap::new();
    let ctx = make_context(&bad_input, &params, &steps);
    let err = bundle
        .prepare_step_inputs(&StepId::parse("save_lead").unwrap(), &ctx)
        .err()
        .expect("runtime formula-leading cell must be rejected in prepare_step_inputs");
    assert_eq!(err.code, "sheets.values_invalid");

    // Attempted runtime substitution via input/params cannot alter lowered spreadsheetId.
    let sneaky_input = json!({"lead_id": "1OtherFileId_999999", "company": "Acme"});
    let ctx2 = make_context(&sneaky_input, &params, &steps);
    let prepared = bundle
        .prepare_step_inputs(&StepId::parse("save_lead").unwrap(), &ctx2)
        .unwrap();
    assert_eq!(
        prepared.value()["arguments"]["spreadsheetId"],
        "1ExampleLeads_AaBbCcDdEeFf0123456789"
    );
}

#[test]
fn sheets_yaml_diffs_rebases_visual_selections_and_export_warnings() {
    // 1. Switched ID under the SAME local name changes hashes AND is highlighted by sheet_target_changes!
    let switched = VERBATIM_ONE_DOCUMENT_YAML.replace(
        "1ExampleLeads_AaBbCcDdEeFf0123456789",
        "1SwitchedLeads_ZzYyXx9876543210",
    );
    let b1 = freeze_yaml(
        VERBATIM_ONE_DOCUMENT_YAML,
        vec![sheets_tool_snapshot("sales", "append_values")],
        vec![],
    )
    .unwrap();
    let b2 = freeze_yaml(
        &switched,
        vec![sheets_tool_snapshot("sales", "append_values")],
        vec![],
    )
    .unwrap();
    assert_ne!(b1.compiled().content_hash(), b2.compiled().content_hash());
    assert_ne!(b1.content_hash(), b2.content_hash());

    let changes = sheet_target_changes(
        &WorkflowSourceDecoder,
        VERBATIM_ONE_DOCUMENT_YAML,
        &switched,
    );
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].step.as_deref(), Some("save_lead"));
    assert_eq!(changes[0].old_name.as_deref(), Some("Sales leads"));
    assert_eq!(changes[0].new_name.as_deref(), Some("Sales leads"));
    assert_eq!(
        changes[0].old_id.as_deref(),
        Some("1ExampleLeads_AaBbCcDdEeFf0123456789")
    );
    assert_eq!(
        changes[0].new_id.as_deref(),
        Some("1SwitchedLeads_ZzYyXx9876543210")
    );

    // Unparseable draft is handled gracefully by sheet_target_changes and declared_spreadsheets.
    assert!(
        sheet_target_changes(
            &WorkflowSourceDecoder,
            VERBATIM_ONE_DOCUMENT_YAML,
            "not: [valid"
        )
        .is_empty()
    );
    assert!(declared_spreadsheets(&WorkflowSourceDecoder, "not: [valid").is_empty());

    // 2. rebase_workflow_id preserves resources.*.spreadsheets and with.spreadsheet verbatim!
    let fresh_id = WorkflowId::new(Uuid::new_v4());
    let rebased = rebase_workflow_id(
        &WorkflowSourceDecoder,
        VERBATIM_TWO_DOCUMENTS_YAML,
        fresh_id,
    )
    .expect("rebase must preserve Sheets declarations");
    assert!(rebased.contains("\"Report log\": \"1ExampleReports_XxYyZz9876543210\""));
    assert!(rebased.contains("spreadsheet: {literal: \"Report log\"}"));
    assert_eq!(
        declared_spreadsheets(&WorkflowSourceDecoder, &rebased).len(),
        2
    );

    // 3. select_agent_reference and select_reviewer_references preserve Sheets declarations verbatim!
    let with_agent_and_review = r#"format_version: 1
workflow_id: 38739d76-5ebc-4c0d-a3a6-38aa3e29928a
input_schema:
  type: object
  properties:
    lead_id: {type: string}
  required: [lead_id]
  additionalProperties: false
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources:
  - slot: sales
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Sales leads": "1ExampleLeads_AaBbCcDdEeFf0123456789"
entry: draft
steps:
  draft:
    type: agent.run
    with:
      agent: {literal: assistant}
      context: {ref: /input}
      output_schema: {literal: {type: string}}
    routes: {success: approve}
  approve:
    type: decision.human
    with:
      reviewers: {literal: ["alice"]}
      prompt: {literal: "Approve?"}
    routes:
      choices:
        yes: save_lead
        no: $end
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
                  - {ref: /steps/draft/output}
    routes: {success: $end}
limits: {max_steps: 6, max_context_bytes: 65536}
"#;
    let edited_agent = select_agent_reference(
        &WorkflowSourceDecoder,
        with_agent_and_review,
        &StepId::parse("draft").unwrap(),
        &crate::application::agent::AgentKey::parse("sales_bot").unwrap(),
    )
    .unwrap();
    assert_eq!(
        declared_spreadsheets(&WorkflowSourceDecoder, &edited_agent).len(),
        1
    );
    let edited_rev = select_reviewer_references(
        &WorkflowSourceDecoder,
        &edited_agent,
        &StepId::parse("approve").unwrap(),
        &[
            crate::application::workflow::reviewers::ReviewerSelector::Role(
                crate::entities::department::DepartmentRole::Lead,
            ),
        ],
    )
    .unwrap();
    assert!(edited_rev.contains("\"Sales leads\": \"1ExampleLeads_AaBbCcDdEeFf0123456789\""));
    assert!(edited_rev.contains("spreadsheet: {literal: \"Sales leads\"}"));

    // 4. Structured count_unit_spreadsheets + literal-ID sharing warnings on Blueprint export & company template form.
    {
        use crate::application::blueprint::{
            count_unit_spreadsheets,
            document::{ProcedureSpec, UnitSpec},
        };
        use crate::entities::value_objects::DepartmentSlug;
        let prose_non_sheets = r#"format_version: 1
workflow_id: 38739d76-5ebc-4c0d-a3a6-38aa3e29928a
input_schema: {type: object, additionalProperties: false}
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources: []
entry: s
steps:
  s:
    type: data.map
    with:
      value: {literal: "mentions google-sheets-v1 in text"}
      output_schema: {literal: {type: string}}
    routes: {success: $end}
limits: {max_steps: 2, max_context_bytes: 16384}
"#;
        let unit = UnitSpec {
            slug: DepartmentSlug::new("ops"),
            name: None,
            description: None,
            kind: None,
            charter: None,
            archived: None,
            target_date: None,
            escalation: None,
            budgets: None,
            requests: None,
            roles: None,
            members: None,
            skills: vec![],
            agents: vec![],
            desk: None,
            desks: vec![],
            rooms: vec![],
            procedures: vec![ProcedureSpec {
                id: Uuid::new_v4(),
                title: "Two docs".into(),
                description: String::new(),
                source: VERBATIM_TWO_DOCUMENTS_YAML.into(),
                operations: None,
            }],
            http_operations: vec![],
            units: vec![UnitSpec {
                slug: DepartmentSlug::new("child"),
                name: None,
                description: None,
                kind: None,
                charter: None,
                archived: None,
                target_date: None,
                escalation: None,
                budgets: None,
                requests: None,
                roles: None,
                members: None,
                skills: vec![],
                agents: vec![],
                desk: None,
                desks: vec![],
                rooms: vec![],
                procedures: vec![ProcedureSpec {
                    id: Uuid::new_v4(),
                    title: "Prose only".into(),
                    description: String::new(),
                    source: prose_non_sheets.into(),
                    operations: None,
                }],
                http_operations: vec![],
                units: vec![],
            }],
        };
        let counted = count_unit_spreadsheets(&unit, &WorkflowSourceDecoder);
        assert_eq!(
            counted, 2,
            "count_unit_spreadsheets must structurally count declared Sheets IDs across nested units without false positives"
        );
        let export_warn = crate::adapters::http::pages::blueprint_export_panel(
            Uuid::nil(),
            crate::entities::department::DepartmentId::new(Uuid::nil()),
            "version: 1\n",
            &[],
            counted,
        );
        assert!(export_warn.contains("id=\"blueprint-sheets-id-warning\""));
        assert!(export_warn.contains("2 literal Google spreadsheet IDs"));
    }

    let export_no_warn = crate::adapters::http::pages::blueprint_export_panel(
        Uuid::nil(),
        crate::entities::department::DepartmentId::new(Uuid::nil()),
        "description: mentions google-sheets-v1 in prose\n",
        &[],
        0,
    );
    assert!(!export_no_warn.contains("blueprint-sheets-id-warning"));

    let tpl_warn = crate::adapters::http::pages::company_template_form(
        &crate::adapters::http::pages::CompanyTemplateFormView {
            company_id: Uuid::nil(),
            version: Uuid::nil(),
            title: "Sales leads",
            description: "",
            templates: &[],
            replace: None,
            banner: None,
            error: None,
            declared_spreadsheet_count: 1,
        },
    );
    assert!(tpl_warn.contains("id=\"company-template-sheets-id-warning\""));
    assert!(tpl_warn.contains("1 literal Google spreadsheet ID"));
}
