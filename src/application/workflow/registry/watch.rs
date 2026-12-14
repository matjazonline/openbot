//! Static compiler gate for `watch.skip_item` (`FXC-P03-D1`): ensures workflows containing
//! `watch.skip_item` declare an `input_schema` compatible with either `PerItem` or `Batched`
//! `ItemCollection` change-watcher payloads.
use super::*;

const MAX_SCHEMA_DEPTH: usize = 32;
const MAX_SCHEMA_VISITS: usize = 256;

struct WatcherModeSpec {
    allowed: &'static [&'static str],
    emitted: &'static [&'static str],
    typed: &'static [(&'static str, &'static str)],
}

const PER_ITEM_SPEC: WatcherModeSpec = WatcherModeSpec {
    allowed: &[
        "watcher_slug",
        "poll_id",
        "polled_at",
        "change_kind",
        "item_key",
        "content_digest",
        "item",
        "item_truncated",
        "diff_summary",
    ],
    emitted: &[
        "watcher_slug",
        "poll_id",
        "polled_at",
        "change_kind",
        "item_key",
        "content_digest",
        "item",
        "diff_summary",
    ],
    typed: &[
        ("watcher_slug", "string"),
        ("poll_id", "string"),
        ("polled_at", "string"),
        ("change_kind", "string"),
        ("item_key", "string"),
        ("content_digest", "string"),
        ("diff_summary", "object"),
    ],
};

const BATCHED_SPEC: WatcherModeSpec = WatcherModeSpec {
    allowed: &[
        "watcher_slug",
        "poll_id",
        "polled_at",
        "added",
        "updated",
        "removed",
        "items_truncated",
        "diff_summary",
    ],
    emitted: &[
        "watcher_slug",
        "poll_id",
        "polled_at",
        "added",
        "updated",
        "removed",
        "diff_summary",
    ],
    typed: &[
        ("watcher_slug", "string"),
        ("poll_id", "string"),
        ("polled_at", "string"),
        ("added", "array"),
        ("updated", "array"),
        ("removed", "array"),
        ("diff_summary", "object"),
    ],
};

/// Reject `watch.skip_item` in workflows whose `input_schema` cannot accept an `ItemCollection`
/// change-watcher payload (`PerItem` or `Batched`). Applies uniformly to root and child workflows.
pub(super) fn validate_watch_skip_inputs(parsed: &ParsedWorkflow) -> Result<(), Diagnostic> {
    let Some((first_step, _)) = parsed.definition.steps.iter().find(|(_, step)| {
        step.step_type.as_str() == crate::application::workflow::watch_skip::KIND
    }) else {
        return Ok(());
    };
    let raw_input = parsed
        .definition
        .input_schema
        .as_ref()
        .expect("required input_schema");
    let input_span = parsed
        .locations
        .get("/input_schema")
        .copied()
        .unwrap_or(parsed.locations[""]);
    let compiled_input = Schema::compile(raw_input.clone(), "/input_schema", input_span)?;
    if compiled_input.object_possible()
        && (mode_compatible(compiled_input.raw(), compiled_input.raw(), &PER_ITEM_SPEC)
            || mode_compatible(compiled_input.raw(), compiled_input.raw(), &BATCHED_SPEC))
    {
        return Ok(());
    }
    let path = format!("/steps/{first_step}/type");
    Err(Diagnostic::at(
        "registry.watch_only",
        "watch.skip_item requires an input_schema that accepts change-watcher item payloads",
        &path,
        parsed
            .locations
            .get(&path)
            .copied()
            .unwrap_or(parsed.locations[""]),
    ))
}

fn mode_compatible(schema: &Value, root: &Value, mode: &WatcherModeSpec) -> bool {
    let mut visits = 0;
    mode_compatible_inner(schema, root, mode, 0, &mut visits)
}

fn mode_compatible_inner(
    schema: &Value,
    root: &Value,
    mode: &WatcherModeSpec,
    depth: usize,
    visits: &mut usize,
) -> bool {
    if depth > MAX_SCHEMA_DEPTH || *visits >= MAX_SCHEMA_VISITS {
        return false;
    }
    *visits += 1;

    match schema {
        Value::Bool(true) => return true,
        Value::Bool(false) => return false,
        Value::Object(_) => {}
        _ => return false,
    }

    if !schema_allows_type(schema, root, "object", 0) {
        return false;
    }

    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let Some(target) = reference
            .strip_prefix('#')
            .and_then(|ptr| root.pointer(ptr))
        else {
            return false;
        };
        if !mode_compatible_inner(target, root, mode, depth + 1, visits) {
            return false;
        }
    }

    if let Some(branches) = schema.get("allOf").and_then(Value::as_array) {
        for branch in branches {
            if !mode_compatible_inner(branch, root, mode, depth + 1, visits) {
                return false;
            }
        }
    }

    for union_key in ["anyOf", "oneOf"] {
        if let Some(branches) = schema.get(union_key).and_then(Value::as_array)
            && !branches
                .iter()
                .any(|branch| mode_compatible_inner(branch, root, mode, depth + 1, visits))
        {
            return false;
        }
    }

    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for key in required {
            let Some(name) = key.as_str() else {
                return false;
            };
            if !mode.allowed.contains(&name) {
                return false;
            }
        }
    }

    let properties = schema.get("properties").and_then(Value::as_object);
    let has_pattern_props = schema
        .get("patternProperties")
        .and_then(Value::as_object)
        .is_some_and(|map| !map.is_empty());

    if let Some(additional) = schema.get("additionalProperties")
        && !has_pattern_props
        && schema_forbids_all(additional, root, 0)
    {
        let Some(props) = properties else {
            return false;
        };
        for &key in mode.emitted {
            let Some(prop_schema) = props.get(key) else {
                return false;
            };
            if schema_forbids_all(prop_schema, root, 0) {
                return false;
            }
        }
    }

    if let Some(props) = properties {
        for &(key, expected_type) in mode.typed {
            if let Some(prop_schema) = props.get(key)
                && !schema_allows_type(prop_schema, root, expected_type, 0)
            {
                return false;
            }
        }
    }

    true
}

fn schema_forbids_all(schema: &Value, root: &Value, depth: usize) -> bool {
    if depth > MAX_SCHEMA_DEPTH {
        return true;
    }
    match schema {
        Value::Bool(false) => true,
        Value::Bool(true) => false,
        Value::Object(_) => {
            if let Some(reference) = schema.get("$ref").and_then(Value::as_str)
                && let Some(target) = reference
                    .strip_prefix('#')
                    .and_then(|ptr| root.pointer(ptr))
                && schema_forbids_all(target, root, depth + 1)
            {
                return true;
            }
            if let Some(branches) = schema.get("allOf").and_then(Value::as_array)
                && branches
                    .iter()
                    .any(|branch| schema_forbids_all(branch, root, depth + 1))
            {
                return true;
            }
            false
        }
        _ => true,
    }
}

fn schema_allows_type(schema: &Value, root: &Value, expected: &str, depth: usize) -> bool {
    if depth > MAX_SCHEMA_DEPTH {
        return false;
    }
    match schema {
        Value::Bool(true) => return true,
        Value::Bool(false) => return false,
        Value::Object(_) => {}
        _ => return false,
    }

    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let Some(target) = reference
            .strip_prefix('#')
            .and_then(|ptr| root.pointer(ptr))
        else {
            return false;
        };
        if !schema_allows_type(target, root, expected, depth + 1) {
            return false;
        }
    }

    if let Some(branches) = schema.get("allOf").and_then(Value::as_array)
        && !branches
            .iter()
            .all(|branch| schema_allows_type(branch, root, expected, depth + 1))
    {
        return false;
    }

    if let Some(kind) = schema.get("type") {
        let matched = match kind {
            Value::String(s) => s == expected,
            Value::Array(list) => list.iter().any(|entry| entry.as_str() == Some(expected)),
            _ => false,
        };
        if !matched {
            return false;
        }
    }

    if let Some(constant) = schema.get("const")
        && value_json_type(constant) != expected
    {
        return false;
    }

    if let Some(values) = schema.get("enum").and_then(Value::as_array)
        && !values.iter().any(|v| value_json_type(v) == expected)
    {
        return false;
    }

    true
}

fn value_json_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{changed, compile_example};
    use super::*;

    #[test]
    fn watch_skip_item_compiler_gate_accepts_per_item_and_batched_and_rejects_non_watcher_schemas()
    {
        // Default `input_schema: true` compiles.
        let base = example("watch.skip_item").unwrap();
        compile_example(&base).unwrap();

        // Open PerItem schema with domain-specific `item` object requirements compiles.
        let mut per_item = example("watch.skip_item").unwrap();
        changed(&mut per_item, |src| {
            src["input_schema"] = json!({
                "type": "object",
                "required": ["item_key", "content_digest", "item"],
                "properties": {
                    "item_key": {"type": "string"},
                    "content_digest": {"type": "string"},
                    "item": {"type": "object", "required": ["id", "title"]}
                }
            });
        });
        compile_example(&per_item).unwrap();

        // Closed PerItem schema listing all 8 emitted fields compiles.
        let mut closed_per_item = example("watch.skip_item").unwrap();
        changed(&mut closed_per_item, |src| {
            src["input_schema"] = json!({
                "type": "object",
                "required": ["watcher_slug", "item_key", "content_digest"],
                "properties": {
                    "watcher_slug": {"type": "string"},
                    "poll_id": {"type": "string"},
                    "polled_at": {"type": "string"},
                    "change_kind": {"type": "string"},
                    "item_key": {"type": "string"},
                    "content_digest": {"type": "string"},
                    "item": true,
                    "diff_summary": {"type": "object"}
                },
                "additionalProperties": false
            });
        });
        compile_example(&closed_per_item).unwrap();

        // Closed Batched schema listing all 7 emitted fields compiles.
        let mut closed_batched = example("watch.skip_item").unwrap();
        changed(&mut closed_batched, |src| {
            src["input_schema"] = json!({
                "type": "object",
                "required": ["added", "updated", "removed"],
                "properties": {
                    "watcher_slug": {"type": "string"},
                    "poll_id": {"type": "string"},
                    "polled_at": {"type": "string"},
                    "added": {"type": "array"},
                    "updated": {"type": "array"},
                    "removed": {"type": "array"},
                    "diff_summary": {"type": "object"}
                },
                "additionalProperties": false
            });
        });
        compile_example(&closed_batched).unwrap();

        // Non-watcher schemas are rejected with `registry.watch_only`.
        let rejected = [
            // Message workflow
            json!({"type": "object", "required": ["source_message", "message"]}),
            // Snapshot watcher (not item_collection)
            json!({"type": "object", "required": ["snapshot_digest", "payload"]}),
            // Custom manual/webhook input
            json!({"type": "object", "required": ["invoice_id"]}),
            // `allOf` wrapper around message schema (FXC-P03-G1-F4)
            json!({"allOf": [{"type": "object"}, {"required": ["source_message", "message"]}]}),
            // Closed PerItem schema missing `content_digest` and `item` (FXC-P03-G1-F4)
            json!({
                "type": "object",
                "properties": {
                    "watcher_slug": {"type": "string"},
                    "poll_id": {"type": "string"},
                    "polled_at": {"type": "string"},
                    "change_kind": {"type": "string"},
                    "item_key": {"type": "string"},
                    "diff_summary": {"type": "object"}
                },
                "additionalProperties": false
            }),
            // Incompatible property type
            json!({"type": "object", "properties": {"watcher_slug": {"type": "integer"}}}),
            // Non-object schema
            json!({"type": "string"}),
            json!(false),
        ];

        for schema in rejected {
            let mut bad = example("watch.skip_item").unwrap();
            changed(&mut bad, |src| {
                src["input_schema"] = schema.clone();
            });
            let err = compile_example(&bad)
                .err()
                .unwrap_or_else(|| panic!("must reject {schema}"));
            assert_eq!(err.code, "registry.watch_only", "schema: {schema}");
        }
    }
}
