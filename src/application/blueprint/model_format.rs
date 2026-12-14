//! Compact blueprint format outline, example document, and parse-refusal shape hints for the
//! model (`plan/.archive/agent-builder-debugging/01-blueprint-format-for-the-model.md`).
//!
//! One source drives both `PLAN_BLUEPRINT_DESCRIPTION` and the expected-shape suffixes appended by
//! `parse.rs`, and unit/DB tests keep the outline fields and example aligned with the parser and
//! planner.

/// Byte cap on `PLAN_BLUEPRINT_DESCRIPTION` so the tool declaration stays compact.
pub const MAX_PLAN_DESCRIPTION_BYTES: usize = 2048;

/// Top-level document and unit outline.
pub const DOCUMENT_SHAPE: &str = r#"{"format_version": 1, "unit": {slug, name?, kind?, agents[], desks[], units[], ...}} (nested units under units)"#;

/// Desk shape: a desk never names an agent directly; responders belong in `bindings[]`.
pub const DESK_SHAPE: &str = r#"desk: {slug, name?, access?, bindings[]} (a desk names no agent itself; put responders in bindings)"#;

/// Binding form rule: exactly one of the three binding keys.
pub const BINDING_SHAPE: &str =
    r#"binding: state exactly one of responder, template, or procedure"#;

/// Responder binding shape.
pub const RESPONDER_SHAPE: &str =
    r#"responder: {"agent": "<agent slug>", "reply": "autonomous" | "reviewed", "steps"?: [...]}"#;

/// Template binding shape.
pub const TEMPLATE_SHAPE: &str = r#"template: {"name": "<id from available.templates>", "parameters"?: {...}, "trigger"?: "direct" | "any" | "mentioned" | "mentioned_or_reply"}"#;

/// Procedure binding shape.
pub const PROCEDURE_SHAPE: &str = r#"procedure: {"id": "<uuid>", "parameters"?: {...}, "trigger"?: "direct" | "any" | "mentioned" | "mentioned_or_reply"}"#;

/// Compact valid example: a new child unit with one agent and one desk whose binding is a
/// responder. Formatted directly into `PLAN_BLUEPRINT_DESCRIPTION` and verified by parser,
/// canonical round-trip, and DB-backed plan tests.
pub const EXAMPLE_DOCUMENT: &str = r#"{"format_version":1,"unit":{"kind":"standing","slug":"ops","name":"Operations","agents":[{"slug":"triage","name":"Triage","prompt":"Answer incoming requests concisely.","model":{"provider":"openai","model":"gpt-4o"}}],"desks":[{"slug":"ops-desk","name":"Operations Desk","access":"members","bindings":[{"responder":{"agent":"triage","reply":"autonomous"}}]}]}}"#;

/// Build the full `plan_blueprint` tool description from the outline constants and example.
pub fn plan_blueprint_description() -> String {
    format!(
        "Plan changes for a blueprint document against a target unit within or below this run's unit. \
         Returns plan_digest, operations and refusals without writing anything.\n\
         Document shape: {DOCUMENT_SHAPE}\n\
         - {DESK_SHAPE}\n\
         - {BINDING_SHAPE}\n\
           - {RESPONDER_SHAPE}\n\
           - {TEMPLATE_SHAPE}\n\
           - {PROCEDURE_SHAPE}\n\
         Example (new child unit with one agent and one responder desk): {EXAMPLE_DOCUMENT}"
    )
}

/// Expected-shape hint for a failing blueprint parse path, when the error lands on a desk, a
/// binding, or one of a binding's three forms (`responder`, `template`, `procedure`).
///
/// When serde rejects an unknown field inside one of those structs, `serde_path_to_error` appends
/// the rejected key to `path`; stripping that final segment matches the enclosing struct.
pub fn shape_hint(path: &str, message: &str) -> Option<&'static str> {
    let segments: Vec<&str> = path.split('.').collect();
    let target = if message.starts_with("unknown field ") && segments.len() >= 2 {
        &segments[..segments.len() - 1]
    } else {
        segments.as_slice()
    };
    match target {
        [.., parent, "responder"] if is_indexed(parent, "bindings") => Some(RESPONDER_SHAPE),
        [.., parent, "template"] if is_indexed(parent, "bindings") => Some(TEMPLATE_SHAPE),
        [.., parent, "procedure"] if is_indexed(parent, "bindings") => Some(PROCEDURE_SHAPE),
        [.., last] if is_indexed(last, "bindings") => Some(BINDING_SHAPE),
        [.., "desk"] => Some(DESK_SHAPE),
        [.., last] if is_indexed(last, "desks") => Some(DESK_SHAPE),
        _ => None,
    }
}

fn is_indexed(segment: &str, prefix: &str) -> bool {
    segment
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('['))
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;
    use crate::app_error::AppError;
    use crate::application::blueprint::canonical;
    use crate::application::blueprint::document::{
        BindingSpec, Blueprint, DeskAccess, DeskSpec, ProcedureBindingSpec, ReplySpec,
        ResponderSpec, TemplateBindingSpec, TriggerSpec, UnitSpec,
    };
    use crate::application::blueprint::parse::{Encoding, parse};
    use crate::application::workflow::provisioning::PLAN_BLUEPRINT_DESCRIPTION;
    use crate::entities::department::DepartmentKind;

    const UNKNOWN: &str = "zz_not_a_field";

    fn accepted<T: DeserializeOwned + std::fmt::Debug>() -> BTreeSet<String> {
        let error = serde_json::from_str::<T>(&format!(r#"{{"{UNKNOWN}": 0}}"#))
            .expect_err("document type refuses an unknown field")
            .to_string();
        assert!(
            error.contains(&format!("unknown field `{UNKNOWN}`")),
            "{error}"
        );
        let (_, list) = error
            .split_once("expected")
            .unwrap_or_else(|| panic!("no expected list in {error}"));
        list.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    }

    /// Extract object field names from an outline fragment like `{slug, name?, access?, bindings[]}`
    /// or `{"agent": "...", "reply": "...", "steps"?: [...]}`.
    fn extract_brace_fields(fragment: &str) -> BTreeSet<String> {
        let mut fields = BTreeSet::new();
        let inner = fragment
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or_else(|| panic!("expected braced object fragment: {fragment}"));
        for part in inner.split(',') {
            let token = part.trim();
            if token == "..." || token == "…" || token.is_empty() {
                continue;
            }
            let key = token.split(':').next().unwrap().trim();
            let key = key
                .trim_end_matches("[]")
                .trim_end_matches('?')
                .trim_matches('"');
            assert!(
                !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "unexpected outline key `{key}` in `{fragment}`"
            );
            fields.insert(key.to_owned());
        }
        fields
    }

    /// Extract the outer-level keys of a JSON-like fragment containing one nested `{...}` block,
    /// returning `(outer_keys, inner_block)`.
    fn split_document_shape(shape: &str) -> (BTreeSet<String>, &str) {
        let end = shape.find(" (").unwrap_or(shape.len());
        let body = &shape[..end];
        let inner_start = body.find("\"unit\": ").expect("unit key in DOCUMENT_SHAPE") + 8;
        let inner_end = body.rfind('}').expect("closing brace");
        let inner = &body[inner_start..inner_end];
        // Outer keys are everything outside the nested unit `{...}`.
        let outer_repr = format!("{}\"placeholder\"}}", &body[..inner_start]);
        (extract_brace_fields(&outer_repr), inner)
    }

    fn extract_shape_object(shape: &str) -> &str {
        let start = shape.find('{').expect("opening brace in shape");
        let mut depth = 0usize;
        for (offset, ch) in shape[start..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &shape[start..=start + offset];
                    }
                }
                _ => {}
            }
        }
        panic!("unbalanced braces in shape: {shape}");
    }

    #[test]
    fn builder_blueprint_format_example_parses_and_round_trips_canonical() {
        let description = PLAN_BLUEPRINT_DESCRIPTION.as_str();
        let (_, embedded) = description
            .rsplit_once("Example (new child unit with one agent and one responder desk): ")
            .expect("description carries the formatted example");
        assert_eq!(embedded, EXAMPLE_DOCUMENT);

        let parsed =
            parse(embedded.as_bytes(), Encoding::Json).expect("example document parses cleanly");
        let canonical_bytes = canonical::canonical_json(&parsed).unwrap();
        let digest = canonical::document_digest(&parsed).unwrap();
        let reparsed = parse(&canonical_bytes, Encoding::Json)
            .expect("canonical JSON round-trips through parse");
        assert_eq!(parsed, reparsed);
        assert_eq!(
            canonical::canonical_json(&reparsed).unwrap(),
            canonical_bytes
        );
        assert_eq!(canonical::document_digest(&reparsed).unwrap(), digest);
    }

    #[test]
    fn builder_blueprint_format_description_stays_under_size_bound() {
        let plan_desc = PLAN_BLUEPRINT_DESCRIPTION.as_str();
        assert!(
            plan_desc.len() <= MAX_PLAN_DESCRIPTION_BYTES,
            "plan_blueprint description is {} bytes (cap {MAX_PLAN_DESCRIPTION_BYTES})",
            plan_desc.len()
        );
        for part in [
            DOCUMENT_SHAPE,
            DESK_SHAPE,
            BINDING_SHAPE,
            RESPONDER_SHAPE,
            TEMPLATE_SHAPE,
            PROCEDURE_SHAPE,
            EXAMPLE_DOCUMENT,
        ] {
            assert!(plan_desc.contains(part), "missing outline part: {part}");
        }
    }

    #[test]
    fn builder_blueprint_format_outline_fields_are_all_accepted_by_parser() {
        let (doc_fields, unit_fragment) = split_document_shape(DOCUMENT_SHAPE);
        let unit_fields = extract_brace_fields(unit_fragment);
        let desk_fields = extract_brace_fields(extract_shape_object(DESK_SHAPE));
        let responder_fields = extract_brace_fields(extract_shape_object(RESPONDER_SHAPE));
        let template_fields = extract_brace_fields(extract_shape_object(TEMPLATE_SHAPE));
        let procedure_fields = extract_brace_fields(extract_shape_object(PROCEDURE_SHAPE));
        let binding_fields: BTreeSet<String> = BINDING_SHAPE
            .strip_prefix("binding: state exactly one of ")
            .expect("BINDING_SHAPE prefix")
            .split([',', ' '])
            .filter(|token| !token.is_empty() && *token != "or")
            .map(str::to_owned)
            .collect();

        let checks: Vec<(&str, BTreeSet<String>, BTreeSet<String>)> = vec![
            ("document", doc_fields, accepted::<Blueprint>()),
            ("unit", unit_fields, accepted::<UnitSpec>()),
            ("desk", desk_fields, accepted::<DeskSpec>()),
            ("binding", binding_fields, accepted::<BindingSpec>()),
            ("responder", responder_fields, accepted::<ResponderSpec>()),
            (
                "template",
                template_fields,
                accepted::<TemplateBindingSpec>(),
            ),
            (
                "procedure",
                procedure_fields,
                accepted::<ProcedureBindingSpec>(),
            ),
        ];
        for (name, outlined, parser) in checks {
            assert!(!outlined.is_empty(), "{name}: outline extracted no fields");
            let unparsed: Vec<_> = outlined.difference(&parser).collect();
            assert!(
                unparsed.is_empty(),
                "{name}: outline names {unparsed:?} which the parser refuses (parser accepts {parser:?})"
            );
        }

        // Enum values named in the outline and example deserialize cleanly.
        for reply in ["autonomous", "reviewed"] {
            assert!(RESPONDER_SHAPE.contains(&format!("\"{reply}\"")));
            serde_json::from_value::<ReplySpec>(json!(reply)).unwrap();
        }
        for trigger in ["direct", "any", "mentioned", "mentioned_or_reply"] {
            assert!(TEMPLATE_SHAPE.contains(&format!("\"{trigger}\"")));
            assert!(PROCEDURE_SHAPE.contains(&format!("\"{trigger}\"")));
            serde_json::from_value::<TriggerSpec>(json!(trigger)).unwrap();
        }
        serde_json::from_value::<DepartmentKind>(json!("standing")).unwrap();
        serde_json::from_value::<DeskAccess>(json!("members")).unwrap();
    }

    fn failed_run_doc(desk: Value) -> Value {
        json!({
            "format_version": 1,
            "unit": {
                "slug": "company",
                "units": [{
                    "kind": "standing",
                    "slug": "test",
                    "name": "Test",
                    "agents": [{
                        "slug": "date-teller",
                        "name": "Date Teller",
                        "prompt": "Tell the current date.",
                        "model": {"provider": "openai", "model": "gpt-4o"}
                    }],
                    "desks": [desk]
                }]
            }
        })
    }

    fn parse_refusal(doc: &Value) -> String {
        let bytes = serde_json::to_vec(doc).unwrap();
        match parse(&bytes, Encoding::Json) {
            Err(AppError::BadRequest(message)) => message,
            other => panic!("expected BadRequest refusal, got {other:?}"),
        }
    }

    #[test]
    fn builder_blueprint_format_failed_run_documents_refuse_with_expected_shape() {
        // 1. desks[0].agent — desk names an agent directly.
        let m1 = parse_refusal(&failed_run_doc(json!({
            "slug": "test-desk",
            "name": "Test Desk",
            "agent": "date-teller"
        })));
        assert!(
            m1.starts_with("blueprint.invalid: unit.units[0].desks[0].agent:"),
            "{m1}"
        );
        assert!(m1.contains(DESK_SHAPE), "{m1}");

        // 2. bindings[0].agent — agent placed directly on binding.
        let m2 = parse_refusal(&failed_run_doc(json!({
            "slug": "test-desk",
            "name": "Test Desk",
            "bindings": [{"agent": "date-teller"}]
        })));
        assert!(
            m2.starts_with("blueprint.invalid: unit.units[0].desks[0].bindings[0].agent:"),
            "{m2}"
        );
        assert!(m2.contains(BINDING_SHAPE), "{m2}");

        // 3. responder: "date-teller" — string where ResponderSpec object is expected.
        let m3 = parse_refusal(&failed_run_doc(json!({
            "slug": "test-desk",
            "name": "Test Desk",
            "bindings": [{"responder": "date-teller"}]
        })));
        assert!(
            m3.starts_with("blueprint.invalid: unit.units[0].desks[0].bindings[0].responder:"),
            "{m3}"
        );
        assert!(m3.contains(RESPONDER_SHAPE), "{m3}");

        // 4. responder missing reply.
        let m4 = parse_refusal(&failed_run_doc(json!({
            "slug": "test-desk",
            "name": "Test Desk",
            "bindings": [{"responder": {"agent": "date-teller"}}]
        })));
        assert!(
            m4.starts_with("blueprint.invalid: unit.units[0].desks[0].bindings[0].responder:"),
            "{m4}"
        );
        assert!(m4.contains(RESPONDER_SHAPE), "{m4}");

        // 5. template: "autonomous-response" — string where {name} is expected (as in the 5th call).
        let m5 = parse_refusal(&failed_run_doc(json!({
            "slug": "test-desk",
            "name": "Test Desk",
            "bindings": [{
                "responder": {"agent": "date-teller", "reply": "autonomous"},
                "template": "autonomous-response"
            }]
        })));
        assert!(
            m5.starts_with("blueprint.invalid: unit.units[0].desks[0].bindings[0].template:"),
            "{m5}"
        );
        assert!(m5.contains(TEMPLATE_SHAPE), "{m5}");

        // 5b. Naming both responder and template as valid objects refuses with the one-form rule
        // and binding shape.
        let m5b = parse_refusal(&failed_run_doc(json!({
            "slug": "test-desk",
            "name": "Test Desk",
            "bindings": [{
                "responder": {"agent": "date-teller", "reply": "autonomous"},
                "template": {"name": "autonomous-response"}
            }]
        })));
        assert!(
            m5b.starts_with("blueprint.invalid: unit.units[0].desks[0].bindings[0]:"),
            "{m5b}"
        );
        assert!(m5b.contains("exactly one of"), "{m5b}");
        assert!(m5b.contains(BINDING_SHAPE), "{m5b}");

        // Additional coverage: procedure shape hint and own-desk (`unit.desk`) shape hint.
        let m_proc = parse_refusal(&failed_run_doc(json!({
            "slug": "test-desk",
            "name": "Test Desk",
            "bindings": [{"procedure": "not-an-object"}]
        })));
        assert!(
            m_proc.starts_with("blueprint.invalid: unit.units[0].desks[0].bindings[0].procedure:"),
            "{m_proc}"
        );
        assert!(m_proc.contains(PROCEDURE_SHAPE), "{m_proc}");

        let m_own_desk = parse_refusal(&json!({
            "format_version": 1,
            "unit": {"slug": "test", "desk": {"agent": "date-teller"}}
        }));
        assert!(
            m_own_desk.starts_with("blueprint.invalid: unit.desk.agent:"),
            "{m_own_desk}"
        );
        assert!(m_own_desk.contains(DESK_SHAPE), "{m_own_desk}");
    }
}
