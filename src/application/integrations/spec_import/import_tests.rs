//! Finding 02 #6: each operation of a specification compiles on its own, so one unsupported
//! construct costs that operation and the common constructs that used to fail a whole spec
//! import.
use super::*;
use serde_json::json;

const ORIGIN: &str = "https://api.example.com";

fn openapi(paths: Value, extra: Value) -> ParsedSpecPreview {
    try_openapi(paths, extra).unwrap()
}

fn try_openapi(paths: Value, extra: Value) -> IntegrationResult<ParsedSpecPreview> {
    let mut document = json!({
        "openapi": "3.0.3",
        "info": {"title": "T", "version": "1"},
        "paths": paths,
    });
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        document[key] = value;
    }
    parse_spec(document.to_string().as_bytes(), None, ORIGIN, None)
}

fn ok() -> Value {
    json!({"200": {"description": "ok"}})
}

fn slugs(preview: &ParsedSpecPreview) -> Vec<&str> {
    preview
        .operations
        .iter()
        .map(|op| op.operation_slug.as_str())
        .collect()
}

#[test]
fn servers_on_other_origins_are_ignored_and_variables_take_their_defaults() {
    let paths = json!({"/users": {"get": {"operationId": "users.list", "responses": ok()}}});
    let both = openapi(
        paths.clone(),
        json!({"servers": [
            {"url": "https://sandbox.example.com/v2"},
            {"url": "https://api.example.com/v2"}
        ]}),
    );
    assert_eq!(both.operations[0].path_template, "/v2/users");

    let templated = openapi(
        paths.clone(),
        json!({"servers": [{
            "url": "https://{host}.example.com/{version}",
            "variables": {"host": {"default": "api"}, "version": {"default": "v3"}}
        }]}),
    );
    assert_eq!(templated.operations[0].path_template, "/v3/users");

    assert_eq!(
        try_openapi(
            paths,
            json!({"servers": [{"url": "https://elsewhere.example.com"}]})
        )
        .unwrap_err(),
        IntegrationError::Denied,
        "a spec with no server on the pinned origin is refused"
    );
}

#[test]
fn operation_parameters_override_path_parameters_and_query_names_may_be_bracketed() {
    let preview = openapi(
        json!({"/items/{id}": {
            "parameters": [
                {"name": "id", "in": "path", "required": true, "schema": {"type": "string"}},
                {"name": "$top", "in": "query", "schema": {"type": "integer"}}
            ],
            "get": {
                "operationId": "items.get",
                "parameters": [
                    {"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}},
                    {"name": "filter[status]", "in": "query", "schema": {"type": "string"}}
                ],
                "responses": ok()
            }
        }}),
        json!({}),
    );
    let op = &preview.operations[0];
    assert_eq!(op.input_schema["properties"]["id"]["type"], "integer");
    // FC-P02-S3: arguments get safe property names; the request uses the spec's names.
    let properties = op.input_schema["properties"].as_object().unwrap();
    let mut names: Vec<&str> = properties.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["filter_status", "id", "top"]);
    let request =
        compile_operation_request(op, &json!({"id": 7, "top": 5, "filter_status": "open"}))
            .unwrap();
    assert!(request.path.starts_with("/items/7?"), "{}", request.path);
    assert!(request.path.contains("%24top=5"), "{}", request.path);
    assert!(
        request.path.contains("filter%5Bstatus%5D=open"),
        "{}",
        request.path
    );
    // Two spec names that map to one argument name cannot both be exposed.
    let clash = openapi(
        json!({"/x": {"get": {"operationId": "x.list", "parameters": [
            {"name": "$top", "in": "query"}, {"name": "top", "in": "query"}
        ], "responses": ok()}}, "/y": {"get": {"operationId": "y.list", "responses": ok()}}}),
        json!({}),
    );
    assert_eq!(slugs(&clash), ["y.list"]);
}

#[test]
fn unsupported_patterns_are_dropped_and_recursive_schemas_accept_any_value() {
    let preview = openapi(
        json!({
            "/codes": {"post": {
                "operationId": "codes.create",
                "requestBody": {"content": {"application/json": {"schema": {
                    "type": "object",
                    "properties": {"code": {"type": "string", "pattern": "^(?=.*[0-9])[a-z0-9]+$"}}
                }}}},
                "responses": ok()
            }},
            "/tree": {"post": {
                "operationId": "tree.create",
                "requestBody": {"content": {"application/json": {"schema": {
                    "$ref": "#/components/schemas/Node"
                }}}},
                "responses": ok()
            }}
        }),
        json!({"components": {"schemas": {"Node": {
            "type": "object",
            "properties": {
                "name": {"type": "string"},
                "children": {"type": "array", "items": {"$ref": "#/components/schemas/Node"}}
            }
        }}}}),
    );
    assert_eq!(slugs(&preview), ["codes.create", "tree.create"]);
    let code = &preview.operations[0].input_schema["properties"]["body"]["properties"]["code"];
    assert!(code.get("pattern").is_none(), "{code}");
    // The repetition inside `children` accepts any object.
    let children =
        &preview.operations[1].input_schema["properties"]["body"]["properties"]["children"];
    assert_eq!(children["type"], "array", "{children}");
    assert_eq!(children["items"], json!({"type": "object"}), "{children}");
}

#[test]
fn many_operations_sharing_a_schema_each_have_their_own_budget() {
    let fields: Map<String, Value> = (0..25)
        .map(|i| {
            (
                format!("field_{i}"),
                json!({"type": "string", "description": "A field"}),
            )
        })
        .collect();
    let mut paths = Map::new();
    for i in 0..40 {
        let body = json!({"content": {"application/json": {"schema": {
            "$ref": "#/components/schemas/Record"
        }}}});
        let response = json!({"200": {"description": "ok", "content": {"application/json": {
            "schema": {"$ref": "#/components/schemas/Record"}
        }}}});
        paths.insert(
            format!("/records_{i}"),
            json!({"post": {"operationId": format!("records_{i}.create"),
                "requestBody": body, "responses": response}}),
        );
    }
    let preview = openapi(
        Value::Object(paths),
        json!({"components": {"schemas": {"Record": {"type": "object", "properties": fields}}}}),
    );
    assert_eq!(preview.operations.len(), 40);
    assert!(preview.skipped.is_empty());
}

/// One bad operation is skipped with its reason; the others compile. An operation over the
/// per-operation budget is skipped as too large; this pins `MAX_RESOLVED_NODES`, since a larger
/// budget would let the 64,000-node schema through to the schema compiler instead.
#[test]
fn bad_operations_are_skipped_with_their_reason() {
    let leaves: Map<String, Value> = (0..40)
        .map(|i| (format!("l{i}"), json!({"type": "string"})))
        .collect();
    let middles: Map<String, Value> = (0..40)
        .map(|i| {
            (
                format!("m{i}"),
                json!({"$ref": "#/components/schemas/Leaf"}),
            )
        })
        .collect();
    let tops: Map<String, Value> = (0..40)
        .map(|i| {
            (
                format!("t{i}"),
                json!({"$ref": "#/components/schemas/Middle"}),
            )
        })
        .collect();
    let preview = openapi(
        json!({
            "/good": {"get": {"operationId": "good.list", "responses": ok()}},
            "/remote": {"get": {
                "operationId": "remote.get",
                "parameters": [{"$ref": "https://evil.example/p.yaml#/q"}],
                "responses": ok()
            }},
            "/matrix": {"get": {
                "operationId": "matrix.get",
                "parameters": [{"name": "m", "in": "matrix"}],
                "responses": ok()
            }},
            "/huge": {"post": {
                "operationId": "huge.create",
                "requestBody": {"content": {"application/json": {"schema": {
                    "$ref": "#/components/schemas/Top"
                }}}},
                "responses": ok()
            }},
            "/sandboxed": {"get": {
                "operationId": "sandboxed.get",
                "servers": [{"url": "https://sandbox.example.com"}],
                "responses": ok()
            }}
        }),
        json!({"components": {"schemas": {
            "Leaf": {"type": "object", "properties": leaves},
            "Middle": {"type": "object", "properties": middles},
            "Top": {"type": "object", "properties": tops}
        }}}),
    );
    assert_eq!(slugs(&preview), ["good.list"]);
    let skipped: Vec<(&str, SkipReason)> = preview
        .skipped
        .iter()
        .map(|skip| (skip.operation.as_str(), skip.reason))
        .collect();
    assert_eq!(
        skipped,
        [
            ("POST /huge", SkipReason::TooLarge),
            ("GET /matrix", SkipReason::Unsupported),
            ("GET /remote", SkipReason::Refused),
            ("GET /sandboxed", SkipReason::Refused),
        ]
    );
}

#[test]
fn graphql_recursive_input_types_accept_any_object() {
    let sdl = r#"
        input NodeFilter { name: String and: [NodeFilter!] }
        type Node { id: ID! name: String }
        type Query { nodes(where: NodeFilter): [Node!]! }
    "#;
    let preview = parse_spec(sdl.as_bytes(), None, ORIGIN, Some("/graphql")).unwrap();
    assert_eq!(slugs(&preview), ["query.nodes"]);
    let and = &preview.operations[0].input_schema["properties"]["where"]["properties"]["and"];
    assert_eq!(and["items"]["type"], "object", "{and}");
}
