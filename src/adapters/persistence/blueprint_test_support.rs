//! Blueprint document fragments shared by database-backed tests.

use serde_json::{Value, json};

use crate::application::blueprint::document::HttpConnectionOperationSpec;
use crate::application::integrations::spec_import::parse_spec;
use crate::entities::value_objects::HttpConnectionSlug;

/// The origin every generated test operation is pinned to.
pub(crate) const ORIGIN: &str = "https://api.example.com";

/// `unit.http_operations` for `connection`: one operation generated from an OpenAPI document per
/// `(operation_id, method)`, written as YAML flow. A `GET` is read-only; a `POST` writes.
pub(crate) fn http_operations_yaml(connection: &str, operations: &[(&str, &str)]) -> String {
    let mut paths = serde_json::Map::new();
    for (id, method) in operations {
        let mut verb = serde_json::Map::new();
        verb.insert(
            method.to_lowercase(),
            json!({"operationId": id, "responses": {"200": {"description": "ok"}}}),
        );
        paths.insert(format!("/{id}"), Value::Object(verb));
    }
    let spec = json!({"openapi": "3.0.3", "info": {"title": "T", "version": "1"}, "paths": paths});
    let specs: Vec<Value> = parse_spec(spec.to_string().as_bytes(), None, ORIGIN, None)
        .unwrap()
        .operations
        .iter()
        .map(|generated| {
            serde_json::to_value(
                HttpConnectionOperationSpec::from_generated(
                    HttpConnectionSlug::parse(connection).unwrap(),
                    ORIGIN.into(),
                    generated,
                )
                .unwrap(),
            )
            .unwrap()
        })
        .collect();
    format!("  http_operations: {}\n", Value::Array(specs))
}
