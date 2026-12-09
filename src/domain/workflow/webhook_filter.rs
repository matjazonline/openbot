//! Pure, bounded declarative JSON filter and input projection engine for inbound webhooks
//! (plan/.archive/07-external-event-triggers 02B, `ET-P02-D4`).
//!
//! Runs deterministically at $0 LLM cost before workflow admission, reusing
//! [`super::expression`] for exact decimal/JSON equality and ordering without `f64` coercion.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Comparison, expression};

/// Maximum declarative filter rules evaluated per webhook trigger.
pub const MAX_WEBHOOK_FILTER_RULES: usize = 32;
/// Maximum literal values allowed inside one `in` or `not_in` rule list.
pub const MAX_WEBHOOK_FILTER_LIST_ITEMS: usize = 64;
/// Maximum path segments permitted in a single JSON path expression.
pub const MAX_JSON_PATH_SEGMENTS: usize = 16;
/// Maximum byte length permitted for a single JSON path expression.
pub const MAX_JSON_PATH_BYTES: usize = 256;
/// Maximum recursive nesting depth for `input_mapping` projection.
pub const MAX_PROJECTION_DEPTH: usize = 8;
/// Maximum serialized byte size of the projected workflow input JSON.
///
/// At least the largest accepted payload (`max_payload_bytes` is at most 1 MiB) plus its
/// envelope, so a delivery acknowledged with 202 is never refused for its default projection
/// (finding 03 #7). It stays below the 4 MiB `workflow_runs.input` CHECK, which still fails any
/// larger input at insert. `webhook_filter::tests` pins both edges.
pub const MAX_PROJECTION_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebhookFilterError {
    #[error("filter_rules must be a JSON array")]
    InvalidFilterRulesContainer,
    #[error("filter_rules exceeds maximum of {MAX_WEBHOOK_FILTER_RULES} rules")]
    TooManyFilterRules,
    #[error("filter rule {index} is invalid: {reason}")]
    InvalidFilterRule { index: usize, reason: String },
    #[error("JSON path is invalid: {0}")]
    InvalidPath(String),
    #[error("input_mapping must be a JSON object")]
    InvalidInputMapping,
    #[error("input_mapping exceeds maximum nesting depth of {MAX_PROJECTION_DEPTH}")]
    ProjectionDepthExceeded,
    #[error("projected webhook input exceeds maximum size of {MAX_PROJECTION_OUTPUT_BYTES} bytes")]
    ProjectedOutputTooLarge,
}

/// Supported declarative filter operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookFilterOp {
    Eq,
    Ne,
    In,
    NotIn,
    Exists,
    Gt,
    Ge,
    Lt,
    Le,
    Contains,
    StartsWith,
}

/// One validated declarative filter predicate on an inbound webhook JSON payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookFilterRule {
    pub path: String,
    pub op: WebhookFilterOp,
    #[serde(default)]
    pub value: Option<Value>,
}

/// Safe metadata exposed to `input_mapping` via `$meta.*` without leaking secrets or headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDeliveryMeta {
    pub trigger_slug: String,
    pub received_at: String,
    pub delivery_id: String,
    pub idempotency_key: String,
}

impl WebhookDeliveryMeta {
    fn to_json(&self) -> Value {
        serde_json::json!({
            "trigger_slug": self.trigger_slug,
            "received_at": self.received_at,
            "delivery_id": self.delivery_id,
            "idempotency_key": self.idempotency_key,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PathSegment {
    Field(String),
    Index(usize),
}

fn parse_json_path(path: &str) -> Result<Vec<PathSegment>, WebhookFilterError> {
    if path.is_empty() || path.len() > MAX_JSON_PATH_BYTES || path.chars().any(char::is_control) {
        return Err(WebhookFilterError::InvalidPath(
            "path must be 1..=256 bytes without control characters".into(),
        ));
    }
    let trimmed = if path == "$" {
        ""
    } else if let Some(rest) = path.strip_prefix("$.") {
        if rest.is_empty() {
            return Err(WebhookFilterError::InvalidPath(
                "trailing dot after '$' is not allowed".into(),
            ));
        }
        rest
    } else if let Some(rest) = path.strip_prefix('$') {
        if !rest.starts_with('[') {
            return Err(WebhookFilterError::InvalidPath(
                "root '$' must be followed by '.' or '['".into(),
            ));
        }
        rest
    } else {
        path
    };

    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let mut segments = Vec::new();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if segments.len() >= MAX_JSON_PATH_SEGMENTS {
            return Err(WebhookFilterError::InvalidPath(format!(
                "path exceeds maximum of {MAX_JSON_PATH_SEGMENTS} segments"
            )));
        }
        if bytes[i] == b'.' {
            return Err(WebhookFilterError::InvalidPath("empty path segment".into()));
        }
        if bytes[i] == b'[' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b']' {
                i += 1;
            }
            if i >= bytes.len() || i == start {
                return Err(WebhookFilterError::InvalidPath(
                    "unterminated or empty array index".into(),
                ));
            }
            let idx_str = &trimmed[start..i];
            if idx_str.len() > 1 && idx_str.starts_with('0') {
                return Err(WebhookFilterError::InvalidPath(
                    "leading zeros are not permitted in array index".into(),
                ));
            }
            let idx: usize = idx_str.parse().map_err(|_| {
                WebhookFilterError::InvalidPath("array index must be a non-negative integer".into())
            })?;
            segments.push(PathSegment::Index(idx));
            i += 1; // skip ']'
            if i < bytes.len() {
                if bytes[i] == b'.' {
                    i += 1;
                    if i == bytes.len() {
                        return Err(WebhookFilterError::InvalidPath(
                            "trailing dot in path".into(),
                        ));
                    }
                } else if bytes[i] != b'[' {
                    return Err(WebhookFilterError::InvalidPath(
                        "array index must be followed by '.' or '['".into(),
                    ));
                }
            }
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'[' {
                i += 1;
            }
            let field = &trimmed[start..i];
            if field.is_empty() {
                return Err(WebhookFilterError::InvalidPath(
                    "empty field segment".into(),
                ));
            }
            segments.push(PathSegment::Field(field.to_owned()));
            if i < bytes.len() && bytes[i] == b'.' {
                i += 1;
                if i == bytes.len() {
                    return Err(WebhookFilterError::InvalidPath(
                        "trailing dot in path".into(),
                    ));
                }
            }
        }
    }
    Ok(segments)
}

/// Safely extract a nested JSON value using a bounded dot/index JSON path (e.g. `$.data.object.id`
/// or `$.items[0].sku`). Returns `Ok(None)` if any intermediate field or index is missing.
pub fn extract_json_path<'a>(
    root: &'a Value,
    path: &str,
) -> Result<Option<&'a Value>, WebhookFilterError> {
    let segments = parse_json_path(path)?;
    let mut current = root;
    for segment in segments {
        match (current, segment) {
            (Value::Object(map), PathSegment::Field(name)) => {
                let Some(next) = map.get(&name) else {
                    return Ok(None);
                };
                current = next;
            }
            (Value::Array(items), PathSegment::Index(index)) => {
                let Some(next) = items.get(index) else {
                    return Ok(None);
                };
                current = next;
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(current))
}

/// Extract a scalar idempotency key from a JSON payload at `path`, returning `Ok(None)` if absent
/// or non-scalar/blank/oversized.
pub fn extract_idempotency_key_at(
    root: &Value,
    path: &str,
    max_bytes: usize,
) -> Result<Option<String>, WebhookFilterError> {
    let Some(value) = extract_json_path(root, path)? else {
        return Ok(None);
    };
    let candidate = match value {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => return Ok(None),
    };
    if candidate.is_empty()
        || candidate.len() > max_bytes
        || candidate.chars().any(char::is_control)
    {
        return Ok(None);
    }
    Ok(Some(candidate))
}

/// Parse and validate a trigger's `filter_rules` JSON array against all structural bounds.
pub fn parse_filter_rules(raw: &Value) -> Result<Vec<WebhookFilterRule>, WebhookFilterError> {
    let Some(items) = raw.as_array() else {
        return Err(WebhookFilterError::InvalidFilterRulesContainer);
    };
    if items.len() > MAX_WEBHOOK_FILTER_RULES {
        return Err(WebhookFilterError::TooManyFilterRules);
    }
    let mut rules = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let rule: WebhookFilterRule = serde_json::from_value(item.clone()).map_err(|err| {
            WebhookFilterError::InvalidFilterRule {
                index,
                reason: err.to_string(),
            }
        })?;
        parse_json_path(&rule.path).map_err(|err| WebhookFilterError::InvalidFilterRule {
            index,
            reason: err.to_string(),
        })?;
        match rule.op {
            WebhookFilterOp::In | WebhookFilterOp::NotIn => {
                let Some(Value::Array(list)) = &rule.value else {
                    return Err(WebhookFilterError::InvalidFilterRule {
                        index,
                        reason: "in/not_in requires an array value".into(),
                    });
                };
                if list.len() > MAX_WEBHOOK_FILTER_LIST_ITEMS {
                    return Err(WebhookFilterError::InvalidFilterRule {
                        index,
                        reason: format!(
                            "in/not_in exceeds maximum of {MAX_WEBHOOK_FILTER_LIST_ITEMS} items"
                        ),
                    });
                }
            }
            WebhookFilterOp::Exists => {
                if let Some(value) = &rule.value
                    && !value.is_boolean()
                {
                    return Err(WebhookFilterError::InvalidFilterRule {
                        index,
                        reason: "exists expects an optional boolean value".into(),
                    });
                }
            }
            WebhookFilterOp::StartsWith => {
                if !matches!(&rule.value, Some(Value::String(_))) {
                    return Err(WebhookFilterError::InvalidFilterRule {
                        index,
                        reason: "starts_with requires a string value".into(),
                    });
                }
            }
            WebhookFilterOp::Eq
            | WebhookFilterOp::Ne
            | WebhookFilterOp::Gt
            | WebhookFilterOp::Ge
            | WebhookFilterOp::Lt
            | WebhookFilterOp::Le
            | WebhookFilterOp::Contains => {
                if rule.value.is_none() {
                    return Err(WebhookFilterError::InvalidFilterRule {
                        index,
                        reason: "operator requires a comparison value".into(),
                    });
                }
            }
        }
        rules.push(rule);
    }
    Ok(rules)
}

/// Evaluate all declarative filter rules (logical AND) against a parsed webhook JSON payload.
pub fn evaluate_filter_rules(
    rules: &[WebhookFilterRule],
    payload: &Value,
) -> Result<bool, WebhookFilterError> {
    if rules.len() > MAX_WEBHOOK_FILTER_RULES {
        return Err(WebhookFilterError::TooManyFilterRules);
    }
    for (index, rule) in rules.iter().enumerate() {
        let actual = extract_json_path(payload, &rule.path)?;
        let matched = match rule.op {
            WebhookFilterOp::Exists => {
                let expected = match &rule.value {
                    None => true,
                    Some(Value::Bool(b)) => *b,
                    Some(_) => {
                        return Err(WebhookFilterError::InvalidFilterRule {
                            index,
                            reason: "exists expects an optional boolean value".into(),
                        });
                    }
                };
                actual.is_some() == expected
            }
            WebhookFilterOp::Eq => {
                let expected = require_value(index, &rule.value)?;
                actual.is_some_and(|v| expression::equal(v, expected))
            }
            WebhookFilterOp::Ne => {
                let expected = require_value(index, &rule.value)?;
                actual.is_none_or(|v| !expression::equal(v, expected))
            }
            WebhookFilterOp::In => {
                let list = require_list(index, &rule.value)?;
                actual.is_some_and(|v| list.iter().any(|item| expression::equal(v, item)))
            }
            WebhookFilterOp::NotIn => {
                let list = require_list(index, &rule.value)?;
                actual.is_none_or(|v| list.iter().all(|item| !expression::equal(v, item)))
            }
            WebhookFilterOp::Gt => {
                compare_optional(Comparison::Gt, actual, require_value(index, &rule.value)?)
            }
            WebhookFilterOp::Ge => {
                compare_optional(Comparison::Ge, actual, require_value(index, &rule.value)?)
            }
            WebhookFilterOp::Lt => {
                compare_optional(Comparison::Lt, actual, require_value(index, &rule.value)?)
            }
            WebhookFilterOp::Le => {
                compare_optional(Comparison::Le, actual, require_value(index, &rule.value)?)
            }
            WebhookFilterOp::Contains => {
                let expected = require_value(index, &rule.value)?;
                match (actual, expected) {
                    (Some(Value::String(haystack)), Value::String(needle)) => {
                        haystack.contains(needle.as_str())
                    }
                    (Some(Value::Array(items)), target) => {
                        items.iter().any(|item| expression::equal(item, target))
                    }
                    _ => false,
                }
            }
            WebhookFilterOp::StartsWith => {
                let Some(Value::String(prefix)) = &rule.value else {
                    return Err(WebhookFilterError::InvalidFilterRule {
                        index,
                        reason: "starts_with requires a string value".into(),
                    });
                };
                matches!(actual, Some(Value::String(text)) if text.starts_with(prefix.as_str()))
            }
        };
        if !matched {
            return Ok(false);
        }
    }
    Ok(true)
}

fn require_value(index: usize, value: &Option<Value>) -> Result<&Value, WebhookFilterError> {
    value
        .as_ref()
        .ok_or_else(|| WebhookFilterError::InvalidFilterRule {
            index,
            reason: "operator requires a comparison value".into(),
        })
}

fn require_list(index: usize, value: &Option<Value>) -> Result<&[Value], WebhookFilterError> {
    let Some(Value::Array(items)) = value else {
        return Err(WebhookFilterError::InvalidFilterRule {
            index,
            reason: "in/not_in requires an array value".into(),
        });
    };
    if items.len() > MAX_WEBHOOK_FILTER_LIST_ITEMS {
        return Err(WebhookFilterError::InvalidFilterRule {
            index,
            reason: format!("in/not_in exceeds maximum of {MAX_WEBHOOK_FILTER_LIST_ITEMS} items"),
        });
    }
    Ok(items)
}

fn compare_optional(op: Comparison, actual: Option<&Value>, expected: &Value) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    expression::compare(op, actual, expected).unwrap_or(false)
}

/// Deterministically project a webhook payload and safe delivery metadata into the workflow's
/// `input` JSON object, bounded by depth ([`MAX_PROJECTION_DEPTH`]) and serialized size
/// ([`MAX_PROJECTION_OUTPUT_BYTES`]).
///
/// When `input_mapping` is `{}` (empty object), the default projection emits
/// `{"payload": <payload>, "meta": <meta>}` if within the output bound.
pub fn project_webhook_input(
    input_mapping: &Value,
    payload: &Value,
    meta: &WebhookDeliveryMeta,
) -> Result<Value, WebhookFilterError> {
    let Some(mapping) = input_mapping.as_object() else {
        return Err(WebhookFilterError::InvalidInputMapping);
    };
    let meta_json = meta.to_json();
    let projected = if mapping.is_empty() {
        serde_json::json!({
            "payload": payload,
            "meta": meta_json,
        })
    } else {
        project_value(input_mapping, payload, &meta_json, 0)?
    };
    let encoded_len = serde_json::to_vec(&projected)
        .map_err(|_| WebhookFilterError::InvalidInputMapping)?
        .len();
    if encoded_len > MAX_PROJECTION_OUTPUT_BYTES {
        return Err(WebhookFilterError::ProjectedOutputTooLarge);
    }
    Ok(projected)
}

fn project_value(
    template: &Value,
    payload: &Value,
    meta_json: &Value,
    depth: usize,
) -> Result<Value, WebhookFilterError> {
    if depth > MAX_PROJECTION_DEPTH {
        return Err(WebhookFilterError::ProjectionDepthExceeded);
    }
    match template {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), project_value(v, payload, meta_json, depth + 1)?);
            }
            Ok(Value::Object(out))
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(project_value(item, payload, meta_json, depth + 1)?);
            }
            Ok(Value::Array(out))
        }
        Value::String(expr) => resolve_template_string(expr, payload, meta_json),
        other => Ok(other.clone()),
    }
}

fn resolve_template_string(
    expr: &str,
    payload: &Value,
    meta_json: &Value,
) -> Result<Value, WebhookFilterError> {
    if expr == "$" || expr == "$payload" {
        return Ok(payload.clone());
    }
    if expr == "$meta" {
        return Ok(meta_json.clone());
    }
    if let Some(meta_path) = expr.strip_prefix("$meta.") {
        return Ok(extract_json_path(meta_json, meta_path)?
            .cloned()
            .unwrap_or(Value::Null));
    }
    if let Some(payload_path) = expr.strip_prefix("$payload.") {
        return Ok(extract_json_path(payload, payload_path)?
            .cloned()
            .unwrap_or(Value::Null));
    }
    if expr.starts_with("$.") || expr.starts_with("$[") {
        return Ok(extract_json_path(payload, expr)?
            .cloned()
            .unwrap_or(Value::Null));
    }
    Ok(Value::String(expr.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn webhook_trigger_verifier_filter_rules_exact_decimal_and_operators() {
        let payload = json!({
            "type": "invoice.payment_failed",
            "data": {
                "object": {
                    "id": "in_123",
                    "amount_due": 50000,
                    "currency": "usd",
                    "tags": ["enterprise", "priority"]
                }
            },
            "items": [{"sku": "pro-plan"}]
        });
        let raw_rules = json!([
            {"path": "$.type", "op": "eq", "value": "invoice.payment_failed"},
            {"path": "$.data.object.amount_due", "op": "ge", "value": 50000.0},
            {"path": "$.data.object.currency", "op": "in", "value": ["usd", "eur"]},
            {"path": "$.data.object.tags", "op": "contains", "value": "enterprise"},
            {"path": "$.items[0].sku", "op": "starts_with", "value": "pro-"},
            {"path": "$.data.object.missing_field", "op": "exists", "value": false}
        ]);
        let rules = parse_filter_rules(&raw_rules).expect("rules parse");
        assert!(evaluate_filter_rules(&rules, &payload).expect("evaluate"));

        let failing_rules = parse_filter_rules(&json!([
            {"path": "$.data.object.amount_due", "op": "gt", "value": 50000}
        ]))
        .expect("rules parse");
        assert!(!evaluate_filter_rules(&failing_rules, &payload).expect("evaluate"));
    }

    #[test]
    fn webhook_trigger_verifier_filter_bounds_and_projection() {
        let too_many = Value::Array(
            (0..=MAX_WEBHOOK_FILTER_RULES)
                .map(|_| json!({"path": "$.a", "op": "exists"}))
                .collect(),
        );
        assert_eq!(
            parse_filter_rules(&too_many),
            Err(WebhookFilterError::TooManyFilterRules)
        );

        let too_long_list = json!([{
            "path": "$.a",
            "op": "in",
            "value": (0..=MAX_WEBHOOK_FILTER_LIST_ITEMS).collect::<Vec<_>>()
        }]);
        assert!(matches!(
            parse_filter_rules(&too_long_list),
            Err(WebhookFilterError::InvalidFilterRule { .. })
        ));

        let meta = WebhookDeliveryMeta {
            trigger_slug: "stripe-billing".into(),
            received_at: "2026-12-07T20:00:00Z".into(),
            delivery_id: "evt_001".into(),
            idempotency_key: "evt_001".into(),
        };
        let payload = json!({"data": {"object": {"id": "in_99", "amount": 1200}}});
        let mapping = json!({
            "invoice_id": "$.data.object.id",
            "amount": "$payload.data.object.amount",
            "source_slug": "$meta.trigger_slug",
            "delivery": "$meta.delivery_id",
            "constant": "billing"
        });
        let projected = project_webhook_input(&mapping, &payload, &meta).expect("project");
        assert_eq!(
            projected,
            json!({
                "invoice_id": "in_99",
                "amount": 1200,
                "source_slug": "stripe-billing",
                "delivery": "evt_001",
                "constant": "billing"
            })
        );

        // Finding 03 #7: a payload at the largest `max_payload_bytes` (1 MiB) projects with the
        // default mapping; past the cap is still refused.
        let largest = json!({"blob": "x".repeat(1024 * 1024 - 16)});
        assert!(project_webhook_input(&json!({}), &largest, &meta).is_ok());
        let huge = json!({"blob": "x".repeat(MAX_PROJECTION_OUTPUT_BYTES + 100)});
        assert_eq!(
            project_webhook_input(&json!({}), &huge, &meta),
            Err(WebhookFilterError::ProjectedOutputTooLarge)
        );
    }
}
