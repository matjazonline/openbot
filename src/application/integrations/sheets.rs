//! Google Sheets MCP argument, A1 range, rectangular value, and metadata validation.
//! https://developers.google.com/workspace/sheets/api/guides/configure-mcp-server
//! https://developers.google.com/workspace/sheets/api/reference/mcp
//! https://developers.google.com/workspace/sheets/api/scopes
use super::{manifests::GoogleMcpTool, screening};
use crate::{
    application::services::mcp_client::McpCallResult,
    domain::integrations::{
        AppPolicyDigest, IntegrationError, IntegrationResult, SpreadsheetId, VerifiedSpreadsheet,
    },
    entities::mcp::{McpDiscoveredTool, McpToolName},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(crate) const MAX_SHEETS_GRANTS_PER_CONNECTION: usize = 128;
pub(crate) const MAX_SHEETS_FILES_PER_CONNECTION: usize = 32;

/// One granted `(spreadsheet_id, tool)` permission on a company Google Sheets MCP connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoogleSheetGrant {
    pub spreadsheet_id: SpreadsheetId,
    pub tool: McpToolName,
}
impl PartialOrd for GoogleSheetGrant {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for GoogleSheetGrant {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.spreadsheet_id
            .as_str()
            .cmp(other.spreadsheet_id.as_str())
            .then_with(|| self.tool.as_str().cmp(other.tool.as_str()))
    }
}

/// Non-secret workflow selection evidence carried from the trusted host workflow boundary
/// to `AuthenticatedExecution::validate` and `PostgresVault::module_gate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetsInvocationEvidence {
    pub spreadsheet_id: SpreadsheetId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spreadsheet_name: Option<String>,
    pub tool: String,
    pub policy_digest: AppPolicyDigest,
    pub workflow_selection_digest: AppPolicyDigest,
}

/// Deterministic SHA-256 hex digest over the immutable Sheets consent policy revision.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sheets_policy_digest(
    company_id: uuid::Uuid,
    connection_id: uuid::Uuid,
    app_id: &str,
    app_policy: &str,
    destination: &str,
    unit_id: uuid::Uuid,
    connection_revision: i64,
    reviewed_tools: &[crate::application::use_cases::integration_binding::ReviewedGoogleTool],
    reviewed_sheets: &[GoogleSheetGrant],
) -> IntegrationResult<AppPolicyDigest> {
    let mut tools: Vec<_> = reviewed_tools.iter().collect();
    tools.sort_by(|a, b| a.name.as_str().cmp(b.name.as_str()));
    let mut sheets: Vec<_> = reviewed_sheets.iter().collect();
    sheets.sort();
    sheets.dedup();
    let canonical = json!({
        "v": 1,
        "company_id": company_id,
        "connection_id": connection_id,
        "app_id": app_id,
        "app_policy": app_policy,
        "destination": destination,
        "unit_id": unit_id,
        "connection_revision": connection_revision,
        "tools": tools.iter().map(|t| json!({
            "name": t.name.as_str(),
            "version": t.version,
            "policy_revision": t.policy_revision,
            "approval_required": t.approval_required,
        })).collect::<Vec<_>>(),
        "sheets": sheets.iter().map(|s| json!({
            "spreadsheet_id": s.spreadsheet_id.as_str(),
            "tool": s.tool.as_str(),
        })).collect::<Vec<_>>(),
    });
    let bytes = serde_json::to_vec(&canonical).map_err(|_| IntegrationError::Invalid)?;
    AppPolicyDigest::parse(format!("{:x}", Sha256::digest(&bytes)))
}

/// Deterministic SHA-256 hex digest over a verified workflow selection targeting a Sheets file.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sheets_workflow_selection_digest(
    company_id: uuid::Uuid,
    version_id: uuid::Uuid,
    slot_name: &str,
    connection_id: uuid::Uuid,
    tool_name: &str,
    spreadsheet_id: &SpreadsheetId,
    operation_version: uuid::Uuid,
    policy_digest: &AppPolicyDigest,
) -> IntegrationResult<AppPolicyDigest> {
    let canonical = json!({
        "v": 1,
        "company_id": company_id,
        "version_id": version_id,
        "slot_name": slot_name,
        "connection_id": connection_id,
        "tool_name": tool_name,
        "spreadsheet_id": spreadsheet_id.as_str(),
        "operation_version": operation_version,
        "policy_digest": policy_digest.as_str(),
    });
    let bytes = serde_json::to_vec(&canonical).map_err(|_| IntegrationError::Invalid)?;
    AppPolicyDigest::parse(format!("{:x}", Sha256::digest(&bytes)))
}

/// Validates that a discovered Google Sheets MCP tool matches Google's expected parameter and
/// object output schema structure so schema drift is rejected before review.
pub(crate) fn validate_discovered_tool_schema(
    policy: GoogleMcpTool,
    discovered: &McpDiscoveredTool,
) -> IntegrationResult<()> {
    let input = discovered
        .input_schema
        .as_object()
        .ok_or(IntegrationError::Denied)?;
    if input.get("type").and_then(Value::as_str) != Some("object") {
        return Err(IntegrationError::Denied);
    }
    let props = input
        .get("properties")
        .and_then(Value::as_object)
        .ok_or(IntegrationError::Denied)?;
    let required_arr = input
        .get("required")
        .and_then(Value::as_array)
        .ok_or(IntegrationError::Denied)?;
    let mut required = Vec::with_capacity(required_arr.len());
    for item in required_arr {
        required.push(item.as_str().ok_or(IntegrationError::Denied)?);
    }
    let expected_keys: &[&str] = match policy {
        GoogleMcpTool::GetSpreadsheet => &["spreadsheetId"],
        GoogleMcpTool::GetValues => &["spreadsheetId", "range"],
        GoogleMcpTool::AppendValues | GoogleMcpTool::UpdateValues => {
            &["spreadsheetId", "range", "values"]
        }
        _ => return Err(IntegrationError::Denied),
    };
    for &key in expected_keys {
        if !props.contains_key(key) || !required.contains(&key) {
            return Err(IntegrationError::Denied);
        }
    }
    for &req in &required {
        if !expected_keys.contains(&req) {
            return Err(IntegrationError::Denied);
        }
    }
    let output = discovered
        .output_schema
        .as_ref()
        .and_then(Value::as_object)
        .ok_or(IntegrationError::Denied)?;
    if output.get("type").and_then(Value::as_str) != Some("object") {
        return Err(IntegrationError::Denied);
    }
    Ok(())
}

pub(crate) const MAX_SHEETS_RANGE_BYTES: usize = 256;
pub(crate) const MAX_SHEETS_TAB_BYTES: usize = 100;
pub(crate) const MAX_SHEETS_COLUMNS: usize = 26;
pub(crate) const MAX_SHEETS_ROWS: usize = 500;
pub(crate) const MAX_SHEETS_CELLS: usize = 5_000;
pub(crate) const MAX_SHEETS_CELL_BYTES: usize = 4_096;
pub(crate) const MAX_SHEETS_WRITE_BYTES: usize = 65_536;
pub(crate) const MAX_SHEETS_COL_INDEX: usize = 18_278; // ZZZ
pub(crate) const MAX_SHEETS_ROW_INDEX: usize = 10_000_000;

/// Parsed tab-qualified A1 notation for Google Sheets value operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SheetsA1Range {
    /// Finite rectangle (`Tab!A1:B10` or single cell `Tab!A1`).
    Rectangle {
        start_col: usize,
        start_row: usize,
        end_col: usize,
        end_row: usize,
    },
    /// Bounded column span (`Tab!A:B` or `Tab!A2:B`, allowed for `append_values` only).
    Columns { start_col: usize, end_col: usize },
}

impl SheetsA1Range {
    pub(crate) fn width(&self) -> usize {
        match *self {
            Self::Rectangle {
                start_col, end_col, ..
            }
            | Self::Columns { start_col, end_col } => end_col - start_col + 1,
        }
    }

    pub(crate) fn height(&self) -> Option<usize> {
        match *self {
            Self::Rectangle {
                start_row, end_row, ..
            } => Some(end_row - start_row + 1),
            Self::Columns { .. } => None,
        }
    }
}

/// Parses a literal tab-qualified A1 range, handling quoted sheet names (`'Q1 ''26'!A1:B10`).
/// Rejects named ranges, external workbook references, control characters, and unbounded spans.
pub(crate) fn parse_a1_range(
    raw: &str,
    allow_column_span: bool,
) -> IntegrationResult<SheetsA1Range> {
    if raw.is_empty()
        || raw.len() > MAX_SHEETS_RANGE_BYTES
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
    {
        return Err(IntegrationError::Invalid);
    }
    let (tab_part, cell_part) = split_tab_and_cells(raw)?;
    validate_tab_name(tab_part)?;
    let parsed = parse_cell_span(cell_part)?;
    match parsed {
        SheetsA1Range::Rectangle {
            start_col,
            start_row,
            end_col,
            end_row,
        } => {
            let width = end_col
                .checked_sub(start_col)
                .and_then(|d| d.checked_add(1))
                .ok_or(IntegrationError::Invalid)?;
            let height = end_row
                .checked_sub(start_row)
                .and_then(|d| d.checked_add(1))
                .ok_or(IntegrationError::Invalid)?;
            if width > MAX_SHEETS_COLUMNS
                || height > MAX_SHEETS_ROWS
                || width.saturating_mul(height) > MAX_SHEETS_CELLS
            {
                return Err(IntegrationError::Limit);
            }
            Ok(parsed)
        }
        SheetsA1Range::Columns { start_col, end_col } => {
            if !allow_column_span {
                return Err(IntegrationError::Invalid);
            }
            let width = end_col
                .checked_sub(start_col)
                .and_then(|d| d.checked_add(1))
                .ok_or(IntegrationError::Invalid)?;
            if width > MAX_SHEETS_COLUMNS {
                return Err(IntegrationError::Limit);
            }
            Ok(parsed)
        }
    }
}

fn split_tab_and_cells(raw: &str) -> IntegrationResult<(&str, &str)> {
    if let Some(after_quote) = raw.strip_prefix('\'') {
        let bytes = after_quote.as_bytes();
        let mut i = 0;
        let mut close_pos = None;
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                close_pos = Some(i);
                break;
            }
            i += 1;
        }
        let end = close_pos.ok_or(IntegrationError::Invalid)?;
        let tab = &after_quote[..end];
        let rest = &after_quote[end + 1..];
        let cells = rest.strip_prefix('!').ok_or(IntegrationError::Invalid)?;
        if cells.is_empty() || cells.contains('!') {
            return Err(IntegrationError::Invalid);
        }
        Ok((tab, cells))
    } else {
        let (tab, cells) = raw.split_once('!').ok_or(IntegrationError::Invalid)?;
        if tab.is_empty()
            || cells.is_empty()
            || cells.contains('!')
            || tab.contains(['\'', '[', ']', '\\', '?', '*', ':', '/'])
            || tab.chars().any(char::is_whitespace)
        {
            return Err(IntegrationError::Invalid);
        }
        Ok((tab, cells))
    }
}

fn validate_tab_name(tab: &str) -> IntegrationResult<()> {
    let unescaped = tab.replace("''", "'");
    if unescaped.is_empty()
        || unescaped.len() > MAX_SHEETS_TAB_BYTES
        || unescaped.chars().any(char::is_control)
        || unescaped.contains(['[', ']', '*', '?', ':', '/', '\\'])
    {
        return Err(IntegrationError::Invalid);
    }
    Ok(())
}

fn parse_cell_span(cells: &str) -> IntegrationResult<SheetsA1Range> {
    if cells.contains(['$', '[', ']', '!', ' ', '\t']) {
        return Err(IntegrationError::Invalid);
    }
    let (start_raw, end_raw) = match cells.split_once(':') {
        Some((a, b)) => {
            if a.is_empty() || b.is_empty() || b.contains(':') {
                return Err(IntegrationError::Invalid);
            }
            (a, Some(b))
        }
        None => (cells, None),
    };
    let (start_col, start_row) = parse_endpoint(start_raw)?;
    match (start_row, end_raw) {
        (Some(sr), None) => Ok(SheetsA1Range::Rectangle {
            start_col,
            start_row: sr,
            end_col: start_col,
            end_row: sr,
        }),
        (None, None) => Ok(SheetsA1Range::Columns {
            start_col,
            end_col: start_col,
        }),
        (Some(sr), Some(end_raw)) => {
            let (end_col, end_row) = parse_endpoint(end_raw)?;
            if end_col < start_col {
                return Err(IntegrationError::Invalid);
            }
            match end_row {
                Some(er) => {
                    if er < sr {
                        return Err(IntegrationError::Invalid);
                    }
                    Ok(SheetsA1Range::Rectangle {
                        start_col,
                        start_row: sr,
                        end_col,
                        end_row: er,
                    })
                }
                None => Ok(SheetsA1Range::Columns { start_col, end_col }),
            }
        }
        (None, Some(end_raw)) => {
            let (end_col, end_row) = parse_endpoint(end_raw)?;
            if end_row.is_some() || end_col < start_col {
                return Err(IntegrationError::Invalid);
            }
            Ok(SheetsA1Range::Columns { start_col, end_col })
        }
    }
}

fn parse_endpoint(raw: &str) -> IntegrationResult<(usize, Option<usize>)> {
    let split = raw
        .bytes()
        .position(|b| b.is_ascii_digit())
        .unwrap_or(raw.len());
    let (col_str, row_str) = raw.split_at(split);
    if col_str.is_empty() || col_str.len() > 3 || !col_str.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(IntegrationError::Invalid);
    }
    let mut col = 0usize;
    for b in col_str.bytes() {
        col = col * 26 + usize::from(b - b'A') + 1;
    }
    if col == 0 || col > MAX_SHEETS_COL_INDEX {
        return Err(IntegrationError::Invalid);
    }
    let row = if row_str.is_empty() {
        None
    } else {
        if row_str.starts_with('0') || !row_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err(IntegrationError::Invalid);
        }
        let parsed: usize = row_str.parse().map_err(|_| IntegrationError::Invalid)?;
        if parsed == 0 || parsed > MAX_SHEETS_ROW_INDEX {
            return Err(IntegrationError::Invalid);
        }
        Some(parsed)
    };
    Ok((col, row))
}

/// Validates a non-empty bounded rectangular 2D value array for `append_values` / `update_values`.
/// Rejects formula-leading strings unless literal storage is proven.
pub(crate) fn validate_values_matrix(
    value: &Value,
    range: &SheetsA1Range,
    exact_rectangle: bool,
) -> IntegrationResult<()> {
    let rows = value.as_array().ok_or(IntegrationError::Invalid)?;
    if rows.is_empty() || rows.len() > MAX_SHEETS_ROWS {
        return Err(IntegrationError::Invalid);
    }
    let encoded_bytes = serde_json::to_vec(value)
        .map_err(|_| IntegrationError::Invalid)?
        .len();
    if encoded_bytes > MAX_SHEETS_WRITE_BYTES {
        return Err(IntegrationError::Limit);
    }
    let first_width = rows[0]
        .as_array()
        .map(Vec::len)
        .ok_or(IntegrationError::Invalid)?;
    if first_width == 0
        || first_width > MAX_SHEETS_COLUMNS
        || first_width > range.width()
        || rows.len().saturating_mul(first_width) > MAX_SHEETS_CELLS
    {
        return Err(IntegrationError::Invalid);
    }
    if exact_rectangle {
        let Some(max_rows) = range.height() else {
            return Err(IntegrationError::Invalid);
        };
        if rows.len() > max_rows {
            return Err(IntegrationError::Invalid);
        }
    }
    for row in rows {
        let cells = row.as_array().ok_or(IntegrationError::Invalid)?;
        if cells.len() != first_width {
            return Err(IntegrationError::Invalid);
        }
        for cell in cells {
            validate_cell(cell)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_cell(cell: &Value) -> IntegrationResult<()> {
    match cell {
        Value::Bool(_) => Ok(()),
        Value::Number(n) => {
            if n.as_f64().is_some_and(f64::is_finite) {
                Ok(())
            } else {
                Err(IntegrationError::Invalid)
            }
        }
        Value::String(text) => {
            if text.len() > MAX_SHEETS_CELL_BYTES
                || text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(IntegrationError::Invalid);
            }
            if is_formula_like(text) {
                return Err(IntegrationError::Denied);
            }
            Ok(())
        }
        _ => Err(IntegrationError::Invalid),
    }
}

/// Fail closed on strings Google Sheets could evaluate as formulas (`=`, `+`, `-`, `@`, `\t`, `\r`).
pub(crate) fn is_formula_like(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|ch| matches!(ch, '=' | '+' | '-' | '@' | '\t' | '\r'))
}

pub(crate) fn metadata_arguments(spreadsheet_id: &SpreadsheetId) -> Value {
    serde_json::json!({
        "spreadsheetId": spreadsheet_id.as_str(),
        "includeGridData": false,
    })
}

pub(crate) fn validate_arguments(tool: GoogleMcpTool, arguments: &Value) -> IntegrationResult<()> {
    let obj = arguments.as_object().ok_or(IntegrationError::Denied)?;
    let spreadsheet_id = obj
        .get("spreadsheetId")
        .and_then(Value::as_str)
        .ok_or(IntegrationError::Denied)?;
    SpreadsheetId::parse(spreadsheet_id).map_err(|_| IntegrationError::Denied)?;
    match tool {
        GoogleMcpTool::GetSpreadsheet => {
            // Strictly metadata only: allow only spreadsheetId and optional includeGridData=false.
            // Reject includeGridData=true, commentsIncluded, includeComments, ranges, or any unknown key.
            for (key, val) in obj {
                match key.as_str() {
                    "spreadsheetId" => {}
                    "includeGridData" if val.as_bool() == Some(false) => {}
                    _ => return Err(IntegrationError::Denied),
                }
            }
            Ok(())
        }
        GoogleMcpTool::GetValues => {
            if obj.len() != 2 {
                return Err(IntegrationError::Denied);
            }
            let range = obj
                .get("range")
                .and_then(Value::as_str)
                .ok_or(IntegrationError::Denied)?;
            parse_a1_range(range, false).map_err(|_| IntegrationError::Denied)?;
            Ok(())
        }
        GoogleMcpTool::AppendValues => {
            if obj.len() != 3 {
                return Err(IntegrationError::Denied);
            }
            let range = obj
                .get("range")
                .and_then(Value::as_str)
                .ok_or(IntegrationError::Denied)?;
            let parsed = parse_a1_range(range, true).map_err(|_| IntegrationError::Denied)?;
            let values = obj.get("values").ok_or(IntegrationError::Denied)?;
            validate_values_matrix(values, &parsed, false).map_err(|_| IntegrationError::Denied)?;
            Ok(())
        }
        GoogleMcpTool::UpdateValues => {
            if obj.len() != 3 {
                return Err(IntegrationError::Denied);
            }
            let range = obj
                .get("range")
                .and_then(Value::as_str)
                .ok_or(IntegrationError::Denied)?;
            let parsed = parse_a1_range(range, false).map_err(|_| IntegrationError::Denied)?;
            let values = obj.get("values").ok_or(IntegrationError::Denied)?;
            validate_values_matrix(values, &parsed, true).map_err(|_| IntegrationError::Denied)?;
            Ok(())
        }
        _ => Err(IntegrationError::Denied),
    }
}

/// Validate Google's full structuredContent before selecting the tool-specific payload.
/// get_values returns ValueRange directly. GetContentResponse, AppendValuesResponse and
/// UpdateValuesResponse carry the REST resource under content, separate from MCP content.
/// https://developers.google.com/workspace/sheets/api/reference/mcp/tools_list/get_spreadsheet
/// https://developers.google.com/workspace/sheets/api/reference/mcp/tools_list/append_values
/// https://developers.google.com/workspace/sheets/api/reference/mcp/tools_list/update_values
fn result_payload<'a>(
    tool: GoogleMcpTool,
    output_schema: &Value,
    structured: &'a Value,
) -> IntegrationResult<&'a serde_json::Map<String, Value>> {
    let compiled = crate::application::services::tool_schema::compile(output_schema)
        .map_err(|_| IntegrationError::Invalid)?;
    if !compiled.is_valid(structured) {
        return Err(IntegrationError::Invalid);
    }
    let payload = match tool {
        GoogleMcpTool::GetValues => structured,
        GoogleMcpTool::GetSpreadsheet
        | GoogleMcpTool::AppendValues
        | GoogleMcpTool::UpdateValues => {
            structured.get("content").ok_or(IntegrationError::Invalid)?
        }
        _ => return Err(IntegrationError::Denied),
    };
    payload.as_object().ok_or(IntegrationError::Invalid)
}

fn metadata_payload<'a>(
    expected_id: &SpreadsheetId,
    output_schema: &Value,
    structured: &'a Value,
) -> IntegrationResult<&'a serde_json::Map<String, Value>> {
    let obj = result_payload(GoogleMcpTool::GetSpreadsheet, output_schema, structured)?;
    if contains_disallowed_metadata_field(structured, 0)
        || obj.get("spreadsheetId").and_then(Value::as_str) != Some(expected_id.as_str())
    {
        return Err(IntegrationError::Denied);
    }
    Ok(obj)
}

/// Validates a `get_spreadsheet` MCP response for owner setup verification:
/// requires non-error structuredContent matching `output_schema`, rejects grid dumps and comments,
/// screens against prompt/markup injection, and verifies the returned spreadsheetId matches.
pub(crate) fn verify_metadata_result(
    expected_id: &SpreadsheetId,
    output_schema: &Value,
    result: &McpCallResult,
) -> IntegrationResult<VerifiedSpreadsheet> {
    if result.is_error {
        return Err(IntegrationError::Denied);
    }
    let structured = result
        .structured_content
        .as_ref()
        .ok_or(IntegrationError::Invalid)?;
    let obj = metadata_payload(expected_id, output_schema, structured)?;
    screening::inspect(structured)?;
    let title = obj
        .get("properties")
        .and_then(Value::as_object)
        .and_then(|props| props.get("title"))
        .and_then(Value::as_str)
        .ok_or(IntegrationError::Invalid)?;
    VerifiedSpreadsheet::new(expected_id.clone(), title.to_owned(), Utc::now())
}

fn contains_disallowed_metadata_field(value: &Value, depth: usize) -> bool {
    if depth > 32 {
        return true;
    }
    match value {
        Value::Object(map) => map.iter().any(|(key, val)| {
            matches!(key.as_str(), "data" | "rowData" | "comments")
                || contains_disallowed_metadata_field(val, depth + 1)
        }),
        Value::Array(items) => items
            .iter()
            .any(|item| contains_disallowed_metadata_field(item, depth + 1)),
        _ => false,
    }
}

/// Validates a non-error Google Sheets MCP tool result envelope against the reviewed
/// `output_schema`, expected target `spreadsheetId`, bounded scalar value-matrix shape,
/// and required write proof.
pub(crate) fn validate_tool_result(
    tool: GoogleMcpTool,
    arguments: &Value,
    output_schema: &Value,
    envelope: &Value,
) -> IntegrationResult<()> {
    let expected_id = arguments
        .get("spreadsheetId")
        .and_then(Value::as_str)
        .ok_or(IntegrationError::Invalid)?;
    let expected_id = SpreadsheetId::parse(expected_id)?;
    let structured = envelope
        .get("structuredContent")
        .ok_or(IntegrationError::Invalid)?;
    if tool == GoogleMcpTool::GetSpreadsheet {
        return metadata_payload(&expected_id, output_schema, structured).map(|_| ());
    }
    let obj = result_payload(tool, output_schema, structured)?;
    match tool {
        GoogleMcpTool::GetValues => {
            if let Some(values) = obj.get("values") {
                let rows = values.as_array().ok_or(IntegrationError::Invalid)?;
                if rows.len() > MAX_SHEETS_ROWS {
                    return Err(IntegrationError::Invalid);
                }
                let mut total_cells: usize = 0;
                for row in rows {
                    let cols = row.as_array().ok_or(IntegrationError::Invalid)?;
                    if cols.len() > MAX_SHEETS_COLUMNS {
                        return Err(IntegrationError::Invalid);
                    }
                    total_cells = total_cells
                        .checked_add(cols.len())
                        .ok_or(IntegrationError::Invalid)?;
                    if total_cells > MAX_SHEETS_CELLS {
                        return Err(IntegrationError::Invalid);
                    }
                    for cell in cols {
                        match cell {
                            Value::String(_) | Value::Bool(_) | Value::Null => {}
                            Value::Number(n) if n.is_f64() || n.is_i64() || n.is_u64() => {}
                            _ => return Err(IntegrationError::Invalid),
                        }
                    }
                }
            }
            Ok(())
        }
        GoogleMcpTool::AppendValues | GoogleMcpTool::UpdateValues => {
            let proof = if tool == GoogleMcpTool::AppendValues {
                obj.get("updates")
                    .and_then(Value::as_object)
                    .ok_or(IntegrationError::Invalid)?
            } else {
                obj
            };
            let mut found_id = false;
            for id in [obj.get("spreadsheetId"), proof.get("spreadsheetId")]
                .into_iter()
                .flatten()
            {
                if id.as_str() != Some(expected_id.as_str()) {
                    return Err(IntegrationError::Denied);
                }
                found_id = true;
            }
            if !found_id
                || !["updatedRows", "updatedCells"].iter().any(|key| {
                    proof
                        .get(*key)
                        .and_then(Value::as_u64)
                        .is_some_and(|count| count > 0)
                })
            {
                return Err(IntegrationError::Invalid);
            }
            Ok(())
        }
        _ => Err(IntegrationError::Denied),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sheets_oauth_value_range_and_formula_validators() {
        let id = "1ExampleLeads_AaBbCcDdEeFf0123456789";

        // get_values: finite rectangles (including quoted tab names) pass; column spans & named ranges fail.
        for ok_range in ["Leads!A2:B101", "'Q1 ''26 Sales'!A1:C5", "Runs!A1"] {
            assert!(
                validate_arguments(
                    GoogleMcpTool::GetValues,
                    &json!({"spreadsheetId": id, "range": ok_range})
                )
                .is_ok(),
                "{ok_range}"
            );
        }
        for bad_range in [
            "Leads!A:B",
            "NamedRangeOnly",
            "[Other.xlsx]Leads!A1:B2",
            "Leads!B2:A1",
            "Leads!A1:AA10",
            "Leads!A1:A501",
            "Leads!$A$1:$B$2",
        ] {
            assert!(
                validate_arguments(
                    GoogleMcpTool::GetValues,
                    &json!({"spreadsheetId": id, "range": bad_range})
                )
                .is_err(),
                "{bad_range}"
            );
        }

        // append_values: bounded column span passes; jagged rows, formula-leading cells, and oversized widths fail.
        assert!(
            validate_arguments(
                GoogleMcpTool::AppendValues,
                &json!({
                    "spreadsheetId": id,
                    "range": "Leads!A:B",
                    "values": [["L-1", "Acme"], ["L-2", 42]]
                })
            )
            .is_ok()
        );
        for bad_values in [
            json!([]),
            json!([[]]),
            json!([["a"], ["a", "b"]]),
            json!([["a", "b", "c"]]),
            json!([["=HYPERLINK(\"https://evil.example\")", "Acme"]]),
            json!([["+1+1", "Acme"]]),
            json!([["-1+1", "Acme"]]),
            json!([["@SUM(A1:A2)", "Acme"]]),
            json!([[null, "Acme"]]),
        ] {
            assert!(
                validate_arguments(
                    GoogleMcpTool::AppendValues,
                    &json!({"spreadsheetId": id, "range": "Leads!A:B", "values": bad_values})
                )
                .is_err(),
                "{bad_values}"
            );
        }

        // update_values: finite rectangle bounds row count and column width; column spans rejected.
        assert!(
            validate_arguments(
                GoogleMcpTool::UpdateValues,
                &json!({
                    "spreadsheetId": id,
                    "range": "'Report log'!A2:B3",
                    "values": [["R-1", true], ["R-2", 3.5]]
                })
            )
            .is_ok()
        );
        assert!(
            validate_arguments(
                GoogleMcpTool::UpdateValues,
                &json!({
                    "spreadsheetId": id,
                    "range": "Runs!A:B",
                    "values": [["R-1", "ok"]]
                })
            )
            .is_err()
        );
        assert!(
            validate_arguments(
                GoogleMcpTool::UpdateValues,
                &json!({
                    "spreadsheetId": id,
                    "range": "Runs!A2:B2",
                    "values": [["R-1", "ok"], ["R-2", "overflow"]]
                })
            )
            .is_err()
        );
    }

    #[test]
    fn sheets_validate_tool_result_enforces_schema_scalars_and_write_proof() {
        let id = "1ExampleLeads_AaBbCcDdEeFf0123456789";
        let other = "1ExampleReports_XxYyZz9876543210";
        let get_schema = json!({"type": "object", "properties": {"values": {"type": "array"}}});
        let append_schema = json!({"type": "object", "properties": {"content": {"type": "object"}}, "required": ["content"]});
        let update_schema = json!({"type": "object"});

        // A flat REST result cannot stand in for the MCP wrapper even with a loose schema.
        assert!(
            validate_tool_result(
                GoogleMcpTool::UpdateValues,
                &json!({"spreadsheetId": id}),
                &update_schema,
                &json!({"structuredContent": {"spreadsheetId": id, "updatedCells": 1}}),
            )
            .is_err()
        );
        assert!(validate_tool_result(
            GoogleMcpTool::AppendValues,
            &json!({"spreadsheetId": id}),
            &append_schema,
            &json!({"structuredContent": {"content": {"spreadsheetId": id, "updates": {"spreadsheetId": other, "updatedRows": 1}}}}),
        ).is_err());
        // Valid empty range (Google omits `values`) passes.
        assert!(
            validate_tool_result(
                GoogleMcpTool::GetValues,
                &json!({"spreadsheetId": id, "range": "Leads!A2:B10"}),
                &get_schema,
                &json!({"content": [], "structuredContent": {"range": "Leads!A2:B10"}, "isError": false}),
            )
            .is_ok()
        );
        // Nested object inside a cell is rejected.
        assert!(
            validate_tool_result(
                GoogleMcpTool::GetValues,
                &json!({"spreadsheetId": id, "range": "Leads!A2:B10"}),
                &get_schema,
                &json!({"content": [], "structuredContent": {"values": [[{"bad": 1}]]}, "isError": false}),
            )
            .is_err()
        );
        // AppendValues requires positive updatedRows/updatedCells AND matching spreadsheetId.
        assert!(
            validate_tool_result(
                GoogleMcpTool::AppendValues,
                &json!({"spreadsheetId": id, "range": "Leads!A:B", "values": [["L-1", "Acme"]]}),
                &append_schema,
                &json!({"content": [], "structuredContent": {"content": {"updates": {"spreadsheetId": id, "updatedRows": 1}}}, "isError": false}),
            )
            .is_ok()
        );
        assert!(
            validate_tool_result(
                GoogleMcpTool::AppendValues,
                &json!({"spreadsheetId": id, "range": "Leads!A:B", "values": [["L-1", "Acme"]]}),
                &append_schema,
                &json!({"content": [], "structuredContent": {"content": {"updates": {"spreadsheetId": id, "updatedRows": 0}}}, "isError": false}),
            )
            .is_err()
        );
        assert!(
            validate_tool_result(
                GoogleMcpTool::AppendValues,
                &json!({"spreadsheetId": id, "range": "Leads!A:B", "values": [["L-1", "Acme"]]}),
                &append_schema,
                &json!({"content": [], "structuredContent": {"content": {"updates": {"spreadsheetId": other, "updatedRows": 1}}}, "isError": false}),
            )
            .is_err()
        );
        // UpdateValues requires positive updatedCells/updatedRows AND matching spreadsheetId.
        assert!(
            validate_tool_result(
                GoogleMcpTool::UpdateValues,
                &json!({"spreadsheetId": id, "range": "Leads!A2:B2", "values": [["L-1", "Acme"]]}),
                &update_schema,
                &json!({"content": [], "structuredContent": {"content": {"spreadsheetId": id, "updatedCells": 2}}, "isError": false}),
            )
            .is_ok()
        );
        assert!(
            validate_tool_result(
                GoogleMcpTool::UpdateValues,
                &json!({"spreadsheetId": id, "range": "Leads!A2:B2", "values": [["L-1", "Acme"]]}),
                &update_schema,
                &json!({"content": [], "structuredContent": {"content": {"spreadsheetId": id, "updatedCells": 0}}, "isError": false}),
            )
            .is_err()
        );
    }
}
