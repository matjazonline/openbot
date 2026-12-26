//! Visual/structured Google Sheets YAML draft inspection and round-trip editing.
//! Operates purely on `SourceDecoder` / `SourceEncoder` without importing any YAML crate.
use super::{
    Diagnostic, LocatedNode, NodeValue, SourceDecoder, SourceEncoder, SourceNode, SourceSpan,
};
use crate::application::integrations::sheets::MAX_SHEETS_FILES_PER_CONNECTION;
use crate::domain::integrations::SpreadsheetId;
use crate::domain::workflow::{GOOGLE_SHEETS_CONTRACT, SpreadsheetName};
use serde_json::Value;
use std::collections::BTreeSet;

/// One `google-sheets-v1` resource slot found in the draft YAML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetsSlotDraft {
    pub slot: String,
    pub spreadsheets: Vec<(String, String)>,
}

/// One `mcp.call` step targeting a `google-sheets-v1` resource slot in the draft YAML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetsStepDraft {
    pub step_id: String,
    pub slot: String,
    pub tool: Option<String>,
    pub range: Option<String>,
    pub selected_spreadsheet: Option<String>,
    pub broken_reference: bool,
}

/// Inspected Google Sheets resources and steps from an arbitrary (possibly incomplete) draft.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SheetsDraftInspection {
    pub slots: Vec<SheetsSlotDraft>,
    pub steps: Vec<SheetsStepDraft>,
}

fn zero_span() -> SourceSpan {
    SourceSpan {
        start: 0,
        end: 0,
        line: 1,
        column: 1,
    }
}

fn diag(code: &'static str, message: &str, path: &str, span: SourceSpan) -> Diagnostic {
    Diagnostic::at(code, message, path, span)
}

fn as_str(node: &LocatedNode) -> Option<&str> {
    match &node.value {
        NodeValue::Scalar(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn map_entries(node: &LocatedNode) -> Option<&[(LocatedNode, LocatedNode)]> {
    match &node.value {
        NodeValue::Mapping(entries) => Some(entries.as_slice()),
        _ => None,
    }
}

fn map_get<'a>(node: &'a LocatedNode, key: &str) -> Option<&'a LocatedNode> {
    map_entries(node)?
        .iter()
        .find(|(k, _)| as_str(k) == Some(key))
        .map(|(_, v)| v)
}

fn literal_str(node: &LocatedNode) -> Option<&str> {
    map_get(node, "literal").and_then(as_str)
}

/// Inspects all `google-sheets-v1` resource slots and `mcp.call` steps in a draft YAML source,
/// surfacing broken `with.spreadsheet` references even before full compilation/publication.
pub fn inspect_sheets_draft(
    decoder: &impl SourceDecoder,
    source: &str,
) -> Result<SheetsDraftInspection, Diagnostic> {
    let decoded = decoder.decode(source)?;
    let mut slots = Vec::new();
    let mut slot_names: std::collections::BTreeMap<String, BTreeSet<String>> =
        std::collections::BTreeMap::new();

    if let Some(NodeValue::Sequence(resources)) =
        map_get(&decoded.root, "resources").map(|n| &n.value)
    {
        for res in resources {
            let kind = map_get(res, "kind").and_then(as_str);
            let contract = map_get(res, "contract").and_then(as_str);
            let Some(slot) = map_get(res, "slot").and_then(as_str) else {
                continue;
            };
            if kind != Some("mcp") || contract != Some(GOOGLE_SHEETS_CONTRACT) {
                continue;
            }
            let mut spreadsheets = Vec::new();
            let mut declared = BTreeSet::new();
            if let Some(entries) = map_get(res, "spreadsheets").and_then(map_entries) {
                for (k, v) in entries {
                    let Some(name) = as_str(k) else {
                        continue;
                    };
                    let id = as_str(v).unwrap_or_default().to_owned();
                    declared.insert(name.to_owned());
                    spreadsheets.push((name.to_owned(), id));
                }
            }
            slot_names.insert(slot.to_owned(), declared);
            slots.push(SheetsSlotDraft {
                slot: slot.to_owned(),
                spreadsheets,
            });
        }
    }

    let mut steps = Vec::new();
    if let Some(step_entries) = map_get(&decoded.root, "steps").and_then(map_entries) {
        for (step_key, step_node) in step_entries {
            let Some(step_id) = as_str(step_key) else {
                continue;
            };
            if map_get(step_node, "type").and_then(as_str) != Some("mcp.call") {
                continue;
            }
            let Some(with) = map_get(step_node, "with") else {
                continue;
            };
            let Some(slot) = map_get(with, "connection").and_then(literal_str) else {
                continue;
            };
            let Some(declared) = slot_names.get(slot) else {
                continue;
            };
            let tool = map_get(with, "tool")
                .and_then(literal_str)
                .map(str::to_owned);
            let range = map_get(with, "arguments")
                .and_then(|args| map_get(args, "object"))
                .and_then(|obj| map_get(obj, "range"))
                .and_then(literal_str)
                .map(str::to_owned);
            let selected_spreadsheet = map_get(with, "spreadsheet")
                .and_then(literal_str)
                .map(str::to_owned);
            let broken_reference = match selected_spreadsheet.as_deref() {
                Some(name) => !declared.contains(name),
                None => true,
            };
            steps.push(SheetsStepDraft {
                step_id: step_id.to_owned(),
                slot: slot.to_owned(),
                tool,
                range,
                selected_spreadsheet,
                broken_reference,
            });
        }
    }

    Ok(SheetsDraftInspection { slots, steps })
}

fn located_to_source_node(node: &LocatedNode) -> Result<SourceNode, Diagnostic> {
    match &node.value {
        NodeValue::Scalar(v) => Ok(SourceNode::Value(v.clone())),
        NodeValue::Sequence(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(located_to_json(item)?);
            }
            Ok(SourceNode::Value(Value::Array(out)))
        }
        NodeValue::Mapping(entries) => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let key = as_str(k)
                    .ok_or_else(|| diag("source.yaml", "Mapping key must be a string", "", k.span))?
                    .to_owned();
                out.push((key, located_to_source_node(v)?));
            }
            Ok(SourceNode::Mapping(out))
        }
    }
}

fn located_to_json(node: &LocatedNode) -> Result<Value, Diagnostic> {
    match &node.value {
        NodeValue::Scalar(v) => Ok(v.clone()),
        NodeValue::Sequence(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(located_to_json(item)?);
            }
            Ok(Value::Array(out))
        }
        NodeValue::Mapping(entries) => {
            let mut map = serde_json::Map::with_capacity(entries.len());
            for (k, v) in entries {
                let key = as_str(k)
                    .ok_or_else(|| diag("source.yaml", "Mapping key must be a string", "", k.span))?
                    .to_owned();
                map.insert(key, located_to_json(v)?);
            }
            Ok(Value::Object(map))
        }
    }
}

fn find_mapping_mut<'a>(
    entries: &'a mut [(String, SourceNode)],
    key: &str,
) -> Option<&'a mut SourceNode> {
    entries.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Adds or updates a `(name, spreadsheet_id)` declaration on a `google-sheets-v1` resource slot.
pub fn upsert_sheet_declaration(
    decoder: &impl SourceDecoder,
    encoder: &impl SourceEncoder,
    source: &str,
    slot: &str,
    name: &str,
    spreadsheet_id: &str,
) -> Result<String, Diagnostic> {
    let parsed_name = SpreadsheetName::parse(name).map_err(|_| {
        diag(
            "sheets.name",
            "Spreadsheet name must be 1–80 UTF-8 bytes with no control characters or outer whitespace",
            "/resources",
            zero_span(),
        )
    })?;
    let parsed_id = SpreadsheetId::parse(spreadsheet_id).map_err(|_| {
        diag(
            "sheets.spreadsheet_id",
            "Spreadsheet ID must be 1–256 ASCII letters, digits, underscores, or hyphens (not a URL)",
            "/resources",
            zero_span(),
        )
    })?;

    let decoded = decoder.decode(source)?;
    let mut root = located_to_source_node(&decoded.root)?;
    let SourceNode::Mapping(ref mut top) = root else {
        return Err(diag(
            "source.yaml",
            "Workflow root must be a mapping",
            "",
            zero_span(),
        ));
    };
    let Some(SourceNode::Value(Value::Array(resources))) = find_mapping_mut(top, "resources")
    else {
        return Err(diag(
            "sheets.slot",
            "No resources section found in workflow source",
            "/resources",
            zero_span(),
        ));
    };

    let mut found = false;
    for res in resources.iter_mut() {
        let Some(obj) = res.as_object_mut() else {
            continue;
        };
        if obj.get("slot").and_then(Value::as_str) != Some(slot)
            || obj.get("kind").and_then(Value::as_str) != Some("mcp")
            || obj.get("contract").and_then(Value::as_str) != Some(GOOGLE_SHEETS_CONTRACT)
        {
            continue;
        }
        found = true;
        let map = obj
            .entry("spreadsheets".to_owned())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        let Some(sheets_obj) = map.as_object_mut() else {
            return Err(diag(
                "sheets.spreadsheets",
                "spreadsheets must be a mapping of names to IDs",
                "/resources",
                zero_span(),
            ));
        };
        if sheets_obj
            .iter()
            .any(|(k, v)| k != parsed_name.as_str() && v.as_str() == Some(parsed_id.as_str()))
        {
            return Err(diag(
                "sheets.duplicate_id",
                "That spreadsheet ID is already declared under another name on this slot",
                "/resources",
                zero_span(),
            ));
        }
        if !sheets_obj.contains_key(parsed_name.as_str())
            && sheets_obj.len() >= MAX_SHEETS_FILES_PER_CONNECTION
        {
            return Err(diag(
                "sheets.limit",
                "A Sheets resource slot declares at most 32 spreadsheets",
                "/resources",
                zero_span(),
            ));
        }
        sheets_obj.insert(
            parsed_name.as_str().to_owned(),
            Value::String(parsed_id.as_str().to_owned()),
        );
        break;
    }
    if !found {
        return Err(diag(
            "sheets.slot",
            &format!("Google Sheets slot '{slot}' was not found in resources"),
            "/resources",
            zero_span(),
        ));
    }
    encoder.encode(&root)
}

/// Removes a declared spreadsheet `name` from a `google-sheets-v1` resource slot.
pub fn remove_sheet_declaration(
    decoder: &impl SourceDecoder,
    encoder: &impl SourceEncoder,
    source: &str,
    slot: &str,
    name: &str,
) -> Result<String, Diagnostic> {
    let decoded = decoder.decode(source)?;
    let mut root = located_to_source_node(&decoded.root)?;
    let SourceNode::Mapping(ref mut top) = root else {
        return Err(diag(
            "source.yaml",
            "Workflow root must be a mapping",
            "",
            zero_span(),
        ));
    };
    let Some(SourceNode::Value(Value::Array(resources))) = find_mapping_mut(top, "resources")
    else {
        return Err(diag(
            "sheets.slot",
            "No resources section found in workflow source",
            "/resources",
            zero_span(),
        ));
    };
    let mut removed = false;
    for res in resources.iter_mut() {
        let Some(obj) = res.as_object_mut() else {
            continue;
        };
        if obj.get("slot").and_then(Value::as_str) != Some(slot)
            || obj.get("kind").and_then(Value::as_str) != Some("mcp")
            || obj.get("contract").and_then(Value::as_str) != Some(GOOGLE_SHEETS_CONTRACT)
        {
            continue;
        }
        if let Some(sheets_obj) = obj.get_mut("spreadsheets").and_then(Value::as_object_mut)
            && sheets_obj.remove(name).is_some()
        {
            removed = true;
            break;
        }
    }
    if !removed {
        return Err(diag(
            "sheets.name",
            &format!("Spreadsheet '{name}' was not found on slot '{slot}'"),
            "/resources",
            zero_span(),
        ));
    }
    encoder.encode(&root)
}

/// Sets `with.spreadsheet: {literal: <spreadsheet_name>}` on an `mcp.call` step targeting a
/// `google-sheets-v1` slot, validating that `spreadsheet_name` is declared on THAT slot.
pub fn set_step_spreadsheet(
    decoder: &impl SourceDecoder,
    encoder: &impl SourceEncoder,
    source: &str,
    step_id: &str,
    spreadsheet_name: &str,
) -> Result<String, Diagnostic> {
    let inspection = inspect_sheets_draft(decoder, source)?;
    let Some(step) = inspection.steps.iter().find(|s| s.step_id == step_id) else {
        return Err(diag(
            "sheets.step",
            &format!("Step '{step_id}' does not target a google-sheets-v1 resource slot"),
            "/steps",
            zero_span(),
        ));
    };
    let Some(slot_draft) = inspection.slots.iter().find(|s| s.slot == step.slot) else {
        return Err(diag(
            "sheets.slot",
            "Target slot was not found",
            "/resources",
            zero_span(),
        ));
    };
    if !slot_draft
        .spreadsheets
        .iter()
        .any(|(name, _)| name == spreadsheet_name)
    {
        return Err(diag(
            "sheets.unknown_spreadsheet",
            &format!(
                "Spreadsheet '{spreadsheet_name}' is not declared on slot '{}'",
                step.slot
            ),
            &format!("/steps/{step_id}/with/spreadsheet"),
            zero_span(),
        ));
    }

    let decoded = decoder.decode(source)?;
    let mut root = located_to_source_node(&decoded.root)?;
    let SourceNode::Mapping(ref mut top) = root else {
        return Err(diag(
            "source.yaml",
            "Workflow root must be a mapping",
            "",
            zero_span(),
        ));
    };
    let Some(SourceNode::Mapping(steps_map)) = find_mapping_mut(top, "steps") else {
        return Err(diag(
            "sheets.step",
            "No steps section found",
            "/steps",
            zero_span(),
        ));
    };
    let Some(SourceNode::Mapping(step_map)) = find_mapping_mut(steps_map, step_id) else {
        return Err(diag("sheets.step", "Step not found", "/steps", zero_span()));
    };
    let Some(SourceNode::Mapping(with_map)) = find_mapping_mut(step_map, "with") else {
        return Err(diag(
            "sheets.step",
            "Step has no with block",
            "/steps",
            zero_span(),
        ));
    };
    let replacement = SourceNode::Mapping(vec![(
        "literal".to_owned(),
        SourceNode::Value(Value::String(spreadsheet_name.to_owned())),
    )]);
    if let Some(existing) = find_mapping_mut(with_map, "spreadsheet") {
        *existing = replacement;
    } else {
        with_map.push(("spreadsheet".to_owned(), replacement));
    }
    encoder.encode(&root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::workflow_source::WorkflowSourceDecoder;

    const SAMPLE: &str = r#"format_version: 1
workflow_id: 38739d76-5ebc-4c0d-a3a6-38aa3e29928a
input_schema: {type: object, additionalProperties: false}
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
      tool: {literal: get_values}
      arguments: {object: {range: {literal: "Leads!A2:B10"}}}
    routes: {success: $end}
limits: {max_steps: 4, max_context_bytes: 65536}
"#;

    #[test]
    fn sheets_edit_round_trip_broken_refs_and_validation() {
        let dec = WorkflowSourceDecoder;
        let insp = inspect_sheets_draft(&dec, SAMPLE).unwrap();
        assert_eq!(insp.slots.len(), 1);
        assert_eq!(insp.slots[0].slot, "sales");
        assert_eq!(insp.slots[0].spreadsheets.len(), 1);
        assert_eq!(insp.steps.len(), 1);
        assert!(!insp.steps[0].broken_reference);

        // Add second spreadsheet row, switch step to it, remove old row, verify clean round-trip.
        let added = upsert_sheet_declaration(
            &dec,
            &dec,
            SAMPLE,
            "sales",
            "Archive",
            "1ArchiveFile_99887766554433221100",
        )
        .unwrap();
        let retargeted = set_step_spreadsheet(&dec, &dec, &added, "save_lead", "Archive").unwrap();
        let insp2 = inspect_sheets_draft(&dec, &retargeted).unwrap();
        assert_eq!(insp2.slots[0].spreadsheets.len(), 2);
        assert_eq!(
            insp2.steps[0].selected_spreadsheet.as_deref(),
            Some("Archive")
        );
        assert!(!insp2.steps[0].broken_reference);

        // Removing the referenced spreadsheet surfaces broken_reference BEFORE publication!
        let broken = remove_sheet_declaration(&dec, &dec, &retargeted, "sales", "Archive").unwrap();
        let insp3 = inspect_sheets_draft(&dec, &broken).unwrap();
        assert!(insp3.steps[0].broken_reference);

        // Selecting an undeclared name on a step is refused; duplicate ID under another name is refused; URL is refused.
        assert!(set_step_spreadsheet(&dec, &dec, &broken, "save_lead", "Archive").is_err());
        assert!(
            upsert_sheet_declaration(
                &dec,
                &dec,
                SAMPLE,
                "sales",
                "Alias",
                "1ExampleLeads_AaBbCcDdEeFf0123456789"
            )
            .is_err()
        );
        assert!(
            upsert_sheet_declaration(
                &dec,
                &dec,
                SAMPLE,
                "sales",
                "BadUrl",
                "https://docs.google.com/spreadsheets/d/abc"
            )
            .is_err()
        );
    }
}
