//! Single shared resolver and lowering pass for `google-sheets-v1` `mcp.call` steps.
//! Runs inside `parse_workflow` so validation, preview, publication, bundle reload,
//! publication-needs inspection, and diff comparison all share one exact resolver.
use super::syntax::child;
use super::{Diagnostic, ParsedWorkflow, SourceSpan};
use crate::application::integrations::{
    manifests::GoogleMcpTool,
    sheets::{
        MAX_SHEETS_CELLS, MAX_SHEETS_COLUMNS, MAX_SHEETS_ROWS, MAX_SHEETS_WRITE_BYTES,
        SheetsA1Range, parse_a1_range, validate_arguments, validate_cell, validate_values_matrix,
    },
};
use crate::domain::integrations::{AppId, SpreadsheetId};
use crate::domain::workflow::{
    Binding, GOOGLE_SHEETS_CONTRACT, ResolvedSheetTarget, ResourceRequirement, SpreadsheetName,
    TypeName,
};
use serde_json::Value;
use std::collections::BTreeMap;

const ALLOWED_WITH_FIELDS: &[&str] = &[
    "connection",
    "spreadsheet",
    "tool",
    "arguments",
    "idempotency_key",
    "approval",
];

fn span_of(locations: &BTreeMap<String, SourceSpan>, path: &str) -> SourceSpan {
    super::input_span(locations, path)
}

pub(crate) fn is_sheets_resource(resource: &ResourceRequirement) -> bool {
    resource.kind.as_str() == "mcp"
        && resource.contract.as_ref().map(TypeName::as_str) == Some(GOOGLE_SHEETS_CONTRACT)
}

/// Resolves every `google-sheets-v1` `mcp.call` step in `parsed`:
/// - rejects `with.spreadsheet` on unrelated steps;
/// - requires literal `with.spreadsheet`, supported Sheets `with.tool`, explicit `arguments.object`,
///   tab-qualified literal A1 `range` for value tools, and statically valid `values` structure;
/// - rejects user-supplied `spreadsheetId`, extra target fields, and unsupported tools;
/// - lowers `with.spreadsheet` into literal `arguments.object.spreadsheetId`, strips `spreadsheet`
///   from provider inputs, preserves source spans for both `/arguments/object/spreadsheetId` and
///   `/arguments/spreadsheetId`, and records immutable `ResolvedSheetTarget` entries.
pub(crate) fn resolve_and_lower(
    parsed: &mut ParsedWorkflow,
) -> Result<Vec<ResolvedSheetTarget>, Diagnostic> {
    let sheets_slots: BTreeMap<String, ResourceRequirement> = parsed
        .definition
        .resources
        .iter()
        .filter(|r| is_sheets_resource(r))
        .map(|r| (r.slot.as_str().to_owned(), r.clone()))
        .collect();

    let mut targets = Vec::new();
    let mut extra_spans: Vec<(String, SourceSpan)> = Vec::new();
    let locations = &parsed.locations;

    for (step_id, step) in &mut parsed.definition.steps {
        let root = format!("/steps/{step_id}/with");
        let matched_slot = if step.step_type.as_str() == "mcp.call" {
            match step.inputs.get("connection") {
                Some(Binding::Literal(Value::String(slot))) => sheets_slots.get(slot.as_str()),
                _ => None,
            }
        } else {
            None
        };

        let Some(resource) = matched_slot else {
            if step.inputs.contains_key("spreadsheet") {
                let path = child(&root, "spreadsheet");
                return Err(Diagnostic::at(
                    "sheets.unexpected_selector",
                    "with.spreadsheet is only allowed on mcp.call steps targeting a google-sheets-v1 slot",
                    &path,
                    span_of(locations, &path),
                ));
            }
            continue;
        };

        // 1. Reject any unexpected target or extra field on `with`.
        for key in step.inputs.keys() {
            if !ALLOWED_WITH_FIELDS.contains(&key.as_str()) {
                let path = child(&root, key);
                return Err(Diagnostic::at(
                    "sheets.extra_field",
                    &format!("Unexpected field '{key}' on Google Sheets mcp.call step"),
                    &path,
                    span_of(locations, &path),
                ));
            }
        }

        // 2. Require literal supported Sheets tool name.
        let tool_path = child(&root, "tool");
        let tool_raw = match step.inputs.get("tool") {
            Some(Binding::Literal(Value::String(name))) => name.clone(),
            _ => {
                return Err(Diagnostic::at(
                    "sheets.tool",
                    "Google Sheets step requires a literal supported tool name",
                    &tool_path,
                    span_of(locations, &tool_path),
                ));
            }
        };
        let sheets_app = AppId::parse("sheets_mcp").expect("static app id");
        let policy = GoogleMcpTool::for_app(&sheets_app, &tool_raw).map_err(|_| {
            Diagnostic::at(
                "sheets.unsupported_tool",
                &format!("Unsupported Google Sheets tool '{tool_raw}'"),
                &tool_path,
                span_of(locations, &tool_path),
            )
        })?;
        let tool_type = TypeName::parse(&tool_raw).map_err(|_| {
            Diagnostic::at(
                "sheets.tool",
                "Invalid Google Sheets tool name",
                &tool_path,
                span_of(locations, &tool_path),
            )
        })?;

        // 3. Require literal local spreadsheet name declared on this exact slot.
        let selector_path = child(&root, "spreadsheet");
        let selector_span = span_of(locations, &selector_path);
        let name_raw = match step.inputs.get("spreadsheet") {
            Some(Binding::Literal(Value::String(raw))) => raw.clone(),
            Some(_) => {
                return Err(Diagnostic::at(
                    "sheets.selector_literal",
                    "with.spreadsheet must be a literal string matching a declared spreadsheet name",
                    &selector_path,
                    selector_span,
                ));
            }
            None => {
                return Err(Diagnostic::at(
                    "sheets.selector_required",
                    "Google Sheets step requires a literal with.spreadsheet selector",
                    &root,
                    span_of(locations, &root),
                ));
            }
        };
        let spreadsheet_name = SpreadsheetName::parse(&name_raw).map_err(|_| {
            Diagnostic::at(
                "sheets.invalid_name",
                "Invalid spreadsheet name in with.spreadsheet",
                &selector_path,
                selector_span,
            )
        })?;
        let spreadsheet_id: SpreadsheetId = resource
            .spreadsheets
            .get(&spreadsheet_name)
            .cloned()
            .ok_or_else(|| {
            Diagnostic::at(
                "sheets.unknown_name",
                &format!(
                    "Spreadsheet '{}' is not declared on slot '{}'",
                    spreadsheet_name, resource.slot
                ),
                &selector_path,
                selector_span,
            )
        })?;

        // 4. Require explicit `arguments.object` and forbid user-supplied `spreadsheetId`.
        let args_path = child(&root, "arguments");
        let args_obj_path = child(&args_path, "object");
        let Some(Binding::Object(args_map)) = step.inputs.get_mut("arguments") else {
            return Err(Diagnostic::at(
                "sheets.arguments_object",
                "Google Sheets step requires an explicit arguments.object binding",
                &args_path,
                span_of(locations, &args_path),
            ));
        };
        for forbidden in ["spreadsheetId", "spreadsheet_id"] {
            if args_map.contains_key(forbidden) {
                let bad_path = child(&args_obj_path, forbidden);
                return Err(Diagnostic::at(
                    "sheets.forbidden_spreadsheet_id",
                    "Do not supply spreadsheetId in arguments; select a declared name via with.spreadsheet",
                    &bad_path,
                    span_of(locations, &bad_path),
                ));
            }
        }

        // 5. Tool-specific argument & A1 range & static values validation.
        let resolved_range = validate_tool_arguments(policy, args_map, &args_obj_path, locations)?;

        // 6. Lower `with.spreadsheet` into literal `arguments.object.spreadsheetId`
        //    and strip the author-only `spreadsheet` selector from provider inputs.
        args_map.insert(
            "spreadsheetId".to_owned(),
            Binding::Literal(Value::String(spreadsheet_id.as_str().to_owned())),
        );
        step.inputs.remove("spreadsheet");

        // Preserve source spans through lowering (both `/arguments/object/spreadsheetId`
        // and `/arguments/spreadsheetId` point back to `with.spreadsheet`).
        extra_spans.push((child(&args_obj_path, "spreadsheetId"), selector_span));
        extra_spans.push((child(&args_path, "spreadsheetId"), selector_span));

        targets.push(ResolvedSheetTarget {
            step: step_id.clone(),
            slot: resource.slot.clone(),
            spreadsheet_name,
            spreadsheet_id,
            tool: tool_type,
            range: resolved_range,
        });
    }

    for (path, span) in extra_spans {
        parsed.locations.entry(path).or_insert(span);
    }

    Ok(targets)
}

fn validate_tool_arguments(
    policy: GoogleMcpTool,
    args_map: &BTreeMap<String, Binding>,
    args_obj_path: &str,
    locations: &BTreeMap<String, SourceSpan>,
) -> Result<Option<String>, Diagnostic> {
    match policy {
        GoogleMcpTool::GetSpreadsheet => {
            for (key, binding) in args_map {
                let key_path = child(args_obj_path, key);
                match key.as_str() {
                    "includeGridData"
                        if matches!(binding, Binding::Literal(Value::Bool(false))) => {}
                    "includeGridData" => {
                        return Err(Diagnostic::at(
                            "sheets.metadata_only",
                            "get_spreadsheet only permits literal includeGridData: false",
                            &key_path,
                            span_of(locations, &key_path),
                        ));
                    }
                    _ => {
                        return Err(Diagnostic::at(
                            "sheets.unexpected_argument",
                            &format!("Unsupported argument '{key}' for get_spreadsheet"),
                            &key_path,
                            span_of(locations, &key_path),
                        ));
                    }
                }
            }
            Ok(None)
        }
        GoogleMcpTool::GetValues => {
            for key in args_map.keys() {
                if key != "range" {
                    let key_path = child(args_obj_path, key);
                    return Err(Diagnostic::at(
                        "sheets.unexpected_argument",
                        &format!("Unsupported argument '{key}' for get_values"),
                        &key_path,
                        span_of(locations, &key_path),
                    ));
                }
            }
            let range = require_literal_range(args_map, args_obj_path, locations, false)?;
            Ok(Some(range.0))
        }
        GoogleMcpTool::AppendValues | GoogleMcpTool::UpdateValues => {
            let allow_column_span = policy == GoogleMcpTool::AppendValues;
            for key in args_map.keys() {
                if !matches!(key.as_str(), "range" | "values") {
                    let key_path = child(args_obj_path, key);
                    return Err(Diagnostic::at(
                        "sheets.unexpected_argument",
                        &format!("Unsupported argument '{key}' for {}", policy.name()),
                        &key_path,
                        span_of(locations, &key_path),
                    ));
                }
            }
            let (range_raw, parsed_range) =
                require_literal_range(args_map, args_obj_path, locations, allow_column_span)?;
            let values_path = child(args_obj_path, "values");
            let values_binding = args_map.get("values").ok_or_else(|| {
                Diagnostic::at(
                    "sheets.values_required",
                    "Write operation requires arguments.object.values",
                    args_obj_path,
                    span_of(locations, args_obj_path),
                )
            })?;
            validate_static_values_binding(
                values_binding,
                &parsed_range,
                !allow_column_span,
                &values_path,
                locations,
            )?;
            Ok(Some(range_raw))
        }
        _ => Err(Diagnostic::at(
            "sheets.unsupported_tool",
            "Unsupported Google Sheets tool",
            args_obj_path,
            span_of(locations, args_obj_path),
        )),
    }
}

fn require_literal_range(
    args_map: &BTreeMap<String, Binding>,
    args_obj_path: &str,
    locations: &BTreeMap<String, SourceSpan>,
    allow_column_span: bool,
) -> Result<(String, SheetsA1Range), Diagnostic> {
    let range_path = child(args_obj_path, "range");
    let raw = match args_map.get("range") {
        Some(Binding::Literal(Value::String(raw))) => raw,
        Some(_) => {
            return Err(Diagnostic::at(
                "sheets.range_literal",
                "Google Sheets range must be a literal tab-qualified A1 string",
                &range_path,
                span_of(locations, &range_path),
            ));
        }
        None => {
            return Err(Diagnostic::at(
                "sheets.range_required",
                "Google Sheets value operation requires a literal arguments.object.range",
                args_obj_path,
                span_of(locations, args_obj_path),
            ));
        }
    };
    let parsed = parse_a1_range(raw, allow_column_span).map_err(|_| {
        let msg = if allow_column_span {
            "Invalid Google Sheets range; use a literal tab-qualified finite rectangle or bounded column span (e.g. Leads!A:B)"
        } else {
            "Invalid Google Sheets range; use a literal tab-qualified finite rectangle (e.g. Leads!A2:B101)"
        };
        Diagnostic::at("sheets.range_invalid", msg, &range_path, span_of(locations, &range_path))
    })?;
    Ok((raw.clone(), parsed))
}

/// Statically checks `values` bindings for structural bounds, rectangularity across known rows,
/// range width/height fit (aligned with `validate_values_matrix`), and literal cell safety
/// (scalar types, byte caps, formula-leading strings). Handles both `Binding::Literal` and
/// mixed `Binding::Array` (e.g. `{array: [{array: [{ref: /input/lead_id}, {literal: "Acme"}]}]}`).
fn validate_static_values_binding(
    binding: &Binding,
    range: &SheetsA1Range,
    exact_rectangle: bool,
    values_path: &str,
    locations: &BTreeMap<String, SourceSpan>,
) -> Result<(), Diagnostic> {
    let err = |code: &'static str, msg: &str, path: &str| {
        Diagnostic::at(code, msg, path, span_of(locations, path))
    };
    match binding {
        Binding::Literal(val) => {
            validate_values_matrix(val, range, exact_rectangle).map_err(|_| {
                err(
                    "sheets.values_invalid",
                    "Static values payload violates Google Sheets matrix bounds, range width/height, or formula safety",
                    values_path,
                )
            })
        }
        Binding::Array(rows) => {
            if rows.is_empty() || rows.len() > MAX_SHEETS_ROWS {
                return Err(err(
                    "sheets.values_invalid",
                    "values must contain between 1 and 500 rows",
                    values_path,
                ));
            }
            if exact_rectangle
                && let Some(max_rows) = range.height()
                && rows.len() > max_rows
            {
                return Err(err(
                    "sheets.values_invalid",
                    "values row count exceeds the target update_values range height",
                    values_path,
                ));
            }
            let mut expected_width: Option<usize> = None;
            let mut static_bytes: usize = 2; // outer []
            let array_path = child(values_path, "array");
            for (row_idx, row) in rows.iter().enumerate() {
                let row_path = child(&array_path, &row_idx.to_string());
                static_bytes = static_bytes.saturating_add(2 + usize::from(row_idx > 0));
                match row {
                    Binding::Array(cells) => {
                        check_row_width(
                            cells.len(),
                            rows.len(),
                            range.width(),
                            &mut expected_width,
                            &row_path,
                            locations,
                        )?;
                        let row_arr_path = child(&row_path, "array");
                        for (col_idx, cell) in cells.iter().enumerate() {
                            let cell_path = child(&row_arr_path, &col_idx.to_string());
                            if let Binding::Literal(val) = cell {
                                validate_cell(val).map_err(|_| {
                                    err(
                                        "sheets.cell_invalid",
                                        "Static cell value must be a safe scalar (no formulas, nulls, objects, arrays, or oversized strings)",
                                        &cell_path,
                                    )
                                })?;
                                let cell_bytes = serde_json::to_vec(val)
                                    .map_err(|_| err("sheets.values_invalid", "Invalid static cell payload", &cell_path))?
                                    .len();
                                static_bytes = static_bytes.saturating_add(cell_bytes + usize::from(col_idx > 0));
                            }
                        }
                    }
                    Binding::Literal(Value::Array(cells)) => {
                        check_row_width(
                            cells.len(),
                            rows.len(),
                            range.width(),
                            &mut expected_width,
                            &row_path,
                            locations,
                        )?;
                        for (col_idx, cell) in cells.iter().enumerate() {
                            validate_cell(cell).map_err(|_| {
                                err(
                                    "sheets.cell_invalid",
                                    "Static cell value must be a safe scalar (no formulas, nulls, objects, arrays, or oversized strings)",
                                    &row_path,
                                )
                            })?;
                            let cell_bytes = serde_json::to_vec(cell)
                                .map_err(|_| err("sheets.values_invalid", "Invalid static cell payload", &row_path))?
                                .len();
                            static_bytes = static_bytes.saturating_add(cell_bytes + usize::from(col_idx > 0));
                        }
                    }
                    Binding::Literal(_) | Binding::Object(_) => {
                        return Err(err(
                            "sheets.values_invalid",
                            "Each row in values must be an array of cells",
                            &row_path,
                        ));
                    }
                    // Dynamic row reference/expression is validated at runtime in prepare_step_inputs.
                    _ => {}
                }
                if static_bytes > MAX_SHEETS_WRITE_BYTES {
                    return Err(err(
                        "sheets.values_invalid",
                        "Static values payload exceeds 64 KiB Google Sheets write limit",
                        values_path,
                    ));
                }
            }
            Ok(())
        }
        Binding::Object(_) => Err(err(
            "sheets.values_invalid",
            "values must be a 2D array of rows, not an object",
            values_path,
        )),
        // Dynamic top-level reference/expression is validated at runtime in prepare_step_inputs.
        _ => Ok(()),
    }
}

fn check_row_width(
    width: usize,
    row_count: usize,
    range_width: usize,
    expected_width: &mut Option<usize>,
    row_path: &str,
    locations: &BTreeMap<String, SourceSpan>,
) -> Result<(), Diagnostic> {
    if width == 0
        || width > MAX_SHEETS_COLUMNS
        || width > range_width
        || row_count.saturating_mul(width) > MAX_SHEETS_CELLS
    {
        return Err(Diagnostic::at(
            "sheets.values_invalid",
            "values row width exceeds allowed column, range, or cell limits",
            row_path,
            span_of(locations, row_path),
        ));
    }
    if let Some(prev) = *expected_width {
        if prev != width {
            return Err(Diagnostic::at(
                "sheets.values_invalid",
                "values must be rectangular (every row must have the same number of cells)",
                row_path,
                span_of(locations, row_path),
            ));
        }
    } else {
        *expected_width = Some(width);
    }
    Ok(())
}

/// Runtime validation called inside `CompiledWorkflow::prepare_step_inputs` for every
/// compiled `google-sheets-v1` step before inputs are frozen into an action snapshot.
pub(crate) fn validate_prepared_inputs(
    target: &ResolvedSheetTarget,
    value: &Value,
    root: &str,
    locations: &BTreeMap<String, SourceSpan>,
) -> Result<(), Diagnostic> {
    let err = |code: &'static str, msg: &str, field: &str| {
        let path = child(root, field);
        Diagnostic::at(code, msg, &path, span_of(locations, &path))
    };
    if value.get("connection").and_then(Value::as_str) != Some(target.slot.as_str()) {
        return Err(err(
            "sheets.target_mismatch",
            "Prepared connection does not match compiled Google Sheets slot",
            "connection",
        ));
    }
    if value.get("tool").and_then(Value::as_str) != Some(target.tool.as_str()) {
        return Err(err(
            "sheets.target_mismatch",
            "Prepared tool does not match compiled Google Sheets tool",
            "tool",
        ));
    }
    if value.get("spreadsheet").is_some() {
        return Err(err(
            "sheets.unexpected_selector",
            "Author-only spreadsheet selector must not appear in prepared provider inputs",
            "spreadsheet",
        ));
    }
    let Some(args) = value.get("arguments") else {
        return Err(err(
            "sheets.arguments_object",
            "Prepared Google Sheets step is missing arguments",
            "arguments",
        ));
    };
    if args.get("spreadsheetId").and_then(Value::as_str) != Some(target.spreadsheet_id.as_str()) {
        return Err(err(
            "sheets.target_mismatch",
            "Prepared spreadsheetId does not match compiled Google Sheets target",
            "spreadsheet",
        ));
    }
    if target.range.as_deref() != args.get("range").and_then(Value::as_str) {
        return Err(err(
            "sheets.range_mismatch",
            "Prepared range does not match compiled Google Sheets range",
            "arguments",
        ));
    }
    let sheets_app = AppId::parse("sheets_mcp").expect("static app id");
    let policy = GoogleMcpTool::for_app(&sheets_app, target.tool.as_str()).map_err(|_| {
        err(
            "sheets.unsupported_tool",
            "Unsupported Google Sheets tool",
            "tool",
        )
    })?;
    validate_arguments(policy, args).map_err(|_| {
        let values_path = child(&child(root, "arguments"), "object");
        Diagnostic::at(
            "sheets.values_invalid",
            "Evaluated Google Sheets arguments violate matrix bounds, range fit, or formula safety",
            &values_path,
            span_of(locations, &values_path),
        )
    })
}
