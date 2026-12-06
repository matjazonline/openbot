//! Bindings, schedules and carried procedures in the document (plan 10 p04).
use super::*;

/// D1.1 (plan 10 p04): a desk binding states exactly one form, custom steps are the builder's
/// and bounded, a desk holds at most the per-channel cap, and two entries of one key are
/// ambiguous.
#[test]
fn blueprint_binding_parse_enforces_one_form_builder_steps_the_cap_and_one_key() {
    let desk = |bindings: Value| {
        json!({"format_version": 1, "unit": {"slug": "team", "desks": [
            {"slug": "help", "bindings": bindings}
        ]}})
    };
    let at = "unit.desks[0].bindings";
    let responder = json!({"responder": {"agent": "scout", "reply": "autonomous"}});
    assert!(json_doc(&desk(json!([responder.clone()]))).is_ok());
    assert_invalid(
        json_doc(&desk(
            json!([{"responder": {"agent": "scout", "reply": "autonomous"},
            "template": {"name": "role-lead-response"}}]),
        )),
        &format!("{at}[0]"),
        "exactly one of",
    );
    assert_invalid(
        json_doc(&desk(json!([{"active": true}]))),
        &format!("{at}[0]"),
        "exactly one of",
    );
    let step = |kind: &str| json!({"id": "check", "slot": "before_draft", "type": kind});
    assert!(
        json_doc(&desk(
            json!([{"responder": {"agent": "scout", "reply": "autonomous",
            "steps": [step("decision.rule")]}}])
        ))
        .is_ok()
    );
    assert_invalid(
        json_doc(&desk(
            json!([{"responder": {"agent": "scout", "reply": "autonomous",
            "steps": [step("http.request")]}}]),
        )),
        &format!("{at}[0].responder.steps[0].type"),
        "one of",
    );
    let many: Vec<Value> = (0..=crate::application::workflow::templates::MAX_CUSTOM_STEPS)
        .map(|_| step("decision.rule"))
        .collect();
    assert_invalid(
        json_doc(&desk(
            json!([{"responder": {"agent": "scout", "reply": "autonomous",
            "steps": many}}]),
        )),
        &format!("{at}[0].responder.steps"),
        "at most",
    );
    let over: Vec<Value> = (0..=crate::domain::workflow::MAX_MESSAGE_BINDINGS_PER_CHANNEL)
        .map(|_| json!({"procedure": {"id": uuid::Uuid::new_v4()}}))
        .collect();
    assert_invalid(json_doc(&desk(json!(over))), at, "at most");
    let message = refusal(json_doc(&desk(json!([responder.clone(), responder]))));
    assert!(
        message.starts_with(&format!("blueprint.ambiguous_binding: {at}[1]")),
        "{message}"
    );
}

fn scheduled(schedules: Value) -> Value {
    json!({"format_version": 1, "unit": {"slug": "team", "desks": [{
        "slug": "team-help", "name": "Help",
        "bindings": [{"template": {"name": "role-lead-response"}, "schedules": schedules}]
    }]}})
}

#[test]
fn blueprint_schedule_parse_refuses_the_use_cases_shapes_duplicates_and_the_bound() {
    let at = "unit.desks[0].bindings[0].schedules";
    let ok = json_doc(&scheduled(json!([
        {"name": "b", "every": 60, "timezone": "UTC"},
        {"name": "a", "at": "2099-01-01T00:00:00Z", "timezone": "Europe/Ljubljana", "enabled": false}
    ])))
    .unwrap();
    let names: Vec<&str> = ok.unit.desks[0].bindings.as_ref().unwrap()[0]
        .schedules
        .as_ref()
        .unwrap()
        .iter()
        .map(|schedule| schedule.name.as_str())
        .collect();
    assert_eq!(names, vec!["a", "b"], "a set, sorted by name");
    assert_invalid(
        json_doc(&scheduled(
            json!([{"name": "x", "every": 59, "timezone": "UTC"}]),
        )),
        &format!("{at}[0].every"),
        "60",
    );
    assert_invalid(
        json_doc(&scheduled(json!([{
            "name": "x",
            "every": crate::application::blueprint::parse::MAX_SCHEDULE_INTERVAL_SECONDS + 1,
            "timezone": "UTC"
        }]))),
        &format!("{at}[0].every"),
        "seconds",
    );
    assert_invalid(
        json_doc(&scheduled(json!([{"name": "x", "timezone": "UTC"}]))),
        &format!("{at}[0]"),
        "exactly one",
    );
    assert_invalid(
        json_doc(&scheduled(json!([{
            "name": "x", "every": 60, "at": "2099-01-01T00:00:00Z", "timezone": "UTC"
        }]))),
        &format!("{at}[0]"),
        "exactly one",
    );
    assert_invalid(
        json_doc(&scheduled(json!([
            {"name": "x", "every": 60, "timezone": "UTC"},
            {"name": " x ", "every": 120, "timezone": "UTC"}
        ]))),
        &format!("{at}[1].name"),
        "already",
    );
    assert_invalid(
        json_doc(&scheduled(
            json!([{"name": "  ", "every": 60, "timezone": "UTC"}]),
        )),
        &format!("{at}[0].name"),
        "empty",
    );
    let unknown = json_doc(&scheduled(
        json!([{"name": "x", "every": 60, "timezone": "Mars/Base"}]),
    ));
    assert!(refusal(unknown).contains("timezone"));
    let many: Vec<Value> = (0..=crate::application::blueprint::parse::MAX_BINDING_SCHEDULES)
        .map(|index| json!({"name": format!("s{index}"), "every": 60, "timezone": "UTC"}))
        .collect();
    assert_invalid(json_doc(&scheduled(json!(many))), at, "at most");
}

#[test]
fn blueprint_procedure_parse_refuses_duplicate_ids_empty_titles_and_oversized_sources() {
    let id = uuid::Uuid::new_v4();
    let procedure =
        |title: &str, source: String| json!({"id": id, "title": title, "source": source});
    let document = |procedures: Value| json!({"format_version": 1, "unit": {"slug": "team", "procedures": procedures}});
    json_doc(&document(json!([procedure(
        "Acknowledge",
        "format_version: 1".into()
    )])))
    .unwrap();
    let child = json!({"format_version": 1, "unit": {"slug": "team",
        "procedures": [procedure("A", "x".into())],
        "units": [{"slug": "lab", "procedures": [procedure("B", "y".into())]}]}});
    assert_invalid(json_doc(&child), "unit.units[0].procedures[0].id", "twice");
    assert_invalid(
        json_doc(&document(json!([procedure("", "x".into())]))),
        "unit.procedures[0].title",
        "title",
    );
    let bound = crate::application::workflow::compiler::MAX_SOURCE_BYTES;
    let refused = json_doc(&document(json!([procedure("A", "x".repeat(bound + 1))])));
    // Over the source bound is also over the document bound, which is checked first.
    assert!(
        matches!(refused, Err(AppError::BadRequest(_))),
        "{refused:?}"
    );
}

#[test]
fn blueprint_doc_operations_parse_validate_and_canonicalize() {
    let id = uuid::Uuid::new_v4();
    let doc = |operations: Value| {
        json!({
            "format_version": 1,
            "unit": {
                "slug": "team",
                "procedures": [{
                    "id": id,
                    "title": "Sync",
                    "source": "format_version: 1\n",
                    "operations": operations
                }]
            }
        })
    };
    let at = "unit.procedures[0].operations";

    // Valid YAML + JSON round-trip and canonical order independent of input order.
    let a = json_doc(&doc(json!([
        {"slot": "crm", "mcp": {"connection": "hubspot", "operation": "lookup_customer"}},
        {"http": {"connection": "stripe-eu", "operation": "http.request"}},
        {"slot": "billing", "http": {"connection": "stripe-eu", "operation": "http.request"}}
    ])))
    .unwrap();
    let b = json_doc(&doc(json!([
        {"slot": "billing", "http": {"connection": "stripe-eu", "operation": "http.request"}},
        {"http": {"connection": "stripe-eu", "operation": "http.request"}},
        {"slot": "crm", "mcp": {"connection": "hubspot", "operation": "lookup_customer"}}
    ])))
    .unwrap();
    assert_eq!(document_digest(&a).unwrap(), document_digest(&b).unwrap());
    let yaml = serde_yaml::to_string(&a).unwrap();
    let reparsed = parse(yaml.as_bytes(), Encoding::Yaml).unwrap();
    assert_eq!(
        document_digest(&a).unwrap(),
        document_digest(&reparsed).unwrap()
    );

    // Explicit null refused on operations and nested fields.
    assert_invalid(json_doc(&doc(Value::Null)), at, "null");
    assert_invalid(
        json_doc(&doc(
            json!([{"slot": null, "http": {"connection": "stripe-eu", "operation": "http.request"}}]),
        )),
        &format!("{at}[0].slot"),
        "null",
    );
    assert_invalid(
        json_doc(&doc(json!([{"slot": "api", "http": null}]))),
        &format!("{at}[0].http"),
        "null",
    );
    // Both http & mcp or neither refused.
    assert_invalid(
        json_doc(&doc(json!([{
            "slot": "api",
            "http": {"connection": "stripe-eu", "operation": "http.request"},
            "mcp": {"connection": "hubspot", "operation": "lookup_customer"}
        }]))),
        &format!("{at}[0]"),
        "exactly one",
    );
    assert_invalid(
        json_doc(&doc(json!([{"slot": "api"}]))),
        &format!("{at}[0]"),
        "exactly one",
    );
    // MCP requires slot.
    assert_invalid(
        json_doc(&doc(
            json!([{"mcp": {"connection": "hubspot", "operation": "lookup_customer"}}]),
        )),
        &format!("{at}[0]"),
        "requires `slot`",
    );
    // Duplicate (slot, operation) refused.
    assert_invalid(
        json_doc(&doc(json!([
            {"slot": "billing", "http": {"connection": "stripe-eu", "operation": "http.request"}},
            {"slot": "billing", "http": {"connection": "stripe-us", "operation": "http.request"}}
        ]))),
        &format!("{at}[1]"),
        "already states",
    );
    // Invalid HTTP slug refused.
    assert_invalid(
        json_doc(&doc(
            json!([{"http": {"connection": "Bad_Slug", "operation": "http.request"}}]),
        )),
        &format!("{at}[0].http.connection"),
        "",
    );
    // Bounds > 32 refused.
    let over: Vec<Value> = (0..=crate::application::blueprint::parse::MAX_PROCEDURE_OPERATIONS)
        .map(|i| json!({"slot": format!("s{i}"), "http": {"connection": "stripe-eu", "operation": "http.request"}}))
        .collect();
    assert_invalid(json_doc(&doc(json!(over))), at, "at most");
}

#[test]
fn blueprint_doc_resources_parse_validate_and_canonicalize() {
    let id = uuid::Uuid::new_v4();
    let doc = |resources: Value| {
        json!({
            "format_version": 1,
            "unit": {
                "slug": "team",
                "desks": [{
                    "slug": "billing-eu",
                    "bindings": [{
                        "procedure": {"id": id},
                        "resources": resources
                    }]
                }]
            }
        })
    };
    let at = "unit.desks[0].bindings[0].resources";

    // Valid YAML + JSON round-trip and canonical digest stability.
    let a = json_doc(&doc(json!({
        "crm": {"mcp": "hubspot"},
        "billing": {"http": "stripe-eu"}
    })))
    .unwrap();
    let b = json_doc(&doc(json!({
        "billing": {"http": "stripe-eu"},
        "crm": {"mcp": "hubspot"}
    })))
    .unwrap();
    assert_eq!(document_digest(&a).unwrap(), document_digest(&b).unwrap());
    let yaml = serde_yaml::to_string(&a).unwrap();
    let reparsed = parse(yaml.as_bytes(), Encoding::Yaml).unwrap();
    assert_eq!(
        document_digest(&a).unwrap(),
        document_digest(&reparsed).unwrap()
    );

    // Explicit null refused.
    assert_invalid(json_doc(&doc(Value::Null)), at, "null");
    assert_invalid(
        json_doc(&doc(json!({"billing": {"http": null}}))),
        &format!("{at}.billing.http"),
        "null",
    );
    // Both http & mcp or neither refused.
    assert_invalid(
        json_doc(&doc(
            json!({"billing": {"http": "stripe-eu", "mcp": "hubspot"}}),
        )),
        &format!("{at}.billing"),
        "exactly one",
    );
    assert_invalid(
        json_doc(&doc(json!({"billing": {}}))),
        &format!("{at}.billing"),
        "exactly one",
    );
    // Invalid HTTP slug refused.
    assert_invalid(
        json_doc(&doc(json!({"billing": {"http": "Invalid Slug"}}))),
        &format!("{at}.billing.http"),
        "",
    );
    // Bounds > 16 refused.
    let mut over = serde_json::Map::new();
    for i in 0..=crate::application::blueprint::parse::MAX_BINDING_RESOURCES {
        over.insert(format!("slot{i}"), json!({"http": "stripe-eu"}));
    }
    assert_invalid(json_doc(&doc(Value::Object(over))), at, "at most");
}
