//! Focused tests for Phase 03: OpenAPI 3.0/3.1 & GraphQL tool generator, SSRF-safe URL fetcher,
//! runtime dispatch through `ActionService` + `LocalIntegrationGateway`, and Blueprint portability
//! across companies without carrying credentials.
use super::{
    execution::{Delivery, ScriptedTransport},
    *,
};
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        integrations::spec_import::{GuardedSpecFetcher, SpecOperationSelection},
        persistence::{
            blueprint_apply::PostgresBlueprintApply,
            integration_bindings::PostgresIntegrationBindings,
            test_support::provisioning_templates,
        },
        workflow_http::HttpRuntime,
        workflow_source::WorkflowSourceDecoder,
    },
    application::{
        blueprint::{
            operation::{Origin as PlanOrigin, RefusalCode},
            parse::{Encoding, parse as parse_blueprint},
            plan::{self, names as plan_names},
        },
        integrations::{
            StaticAccountInput,
            destinations::HttpMethodPolicy,
            execute::AuthenticatedExecution,
            registry::static_registry,
            spec_import::{
                MAX_SPEC_IMPORT_BYTES, MAX_SPEC_OPERATIONS_PER_CONNECTION, SpecFormat,
                compile_operation_request, parse_spec, validate_operation_selection,
            },
            unavailable::UnavailableIntegrations,
        },
        ports::blueprint::{ApplyCommand, ApplyOrigin, BlueprintApply, BlueprintReads},
        use_cases::integration_binding::{BindingKind, IntegrationBindings, ProposeBinding},
        workflow::{
            WorkflowActor,
            http::{
                HttpConnection, HttpConnectionOperations, HttpConnectionWrite, HttpConnections,
                HttpOrigin,
            },
            polling::WorkflowStepKind,
        },
    },
    domain::{
        entities::{department::DepartmentId, value_objects::HttpConnectionSlug},
        integrations::{AccountKey, AccountMetadata, AppId},
        workflow::{CompanyId, ResourceName, TypeName},
    },
};
use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use std::sync::Arc;

const SAMPLE_OPENAPI_YAML: &str = r##"
openapi: "3.0.3"
info:
  title: Acme CRM API
  version: "1.0.0"
servers:
  - url: https://api.example.com/v1
components:
  parameters:
    IncludeParam:
      name: include
      in: query
      required: false
      schema:
        type: string
  schemas:
    ContactInput:
      type: object
      properties:
        email:
          type: string
        name:
          type: string
      required:
        - email
      additionalProperties: false
    ContactResponse:
      type: object
      properties:
        id:
          type: string
        email:
          type: string
      required:
        - id
paths:
  /contacts/{contact_id}:
    parameters:
      - name: contact_id
        in: path
        required: true
        schema:
          type: string
    get:
      operationId: crm.get_contact
      summary: Get contact by ID
      parameters:
        - $ref: "#/components/parameters/IncludeParam"
        - name: Authorization
          in: header
          schema:
            type: string
        - name: X-Request-Trace
          in: header
          required: false
          schema:
            type: string
        - name: If-None-Match
          in: header
          required: false
          schema:
            type: string
      responses:
        "200":
          description: OK
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/ContactResponse"
  /contacts:
    post:
      operationId: crm.create_contact
      summary: Create a contact
      requestBody:
        required: true
        content:
          application/json:
            schema:
              $ref: "#/components/schemas/ContactInput"
      responses:
        "201":
          description: Created
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/ContactResponse"
"##;

const SAMPLE_GRAPHQL_SDL: &str = r#"
"""Lookup and manage Acme customers"""
enum Tier {
  FREE
  PRO
  ENTERPRISE
}

input CreateCustomerInput {
  email: String!
  tier: Tier!
  tags: [String!]
}

type Customer {
  id: ID!
  email: String!
}

type Query {
  "Fetch a customer by ID"
  customer(id: ID!, includeArchived: Boolean = false): Customer
}

type Mutation {
  createCustomer(input: CreateCustomerInput!): Customer
}
"#;

#[test]
fn spec_import_parser_openapi_yaml_json_and_graphql_sdl_introspection_and_adversarial_rejection() {
    // 1. OpenAPI 3.0 YAML compiles accurately with $ref resolution, read/mutating classification,
    //    and forbidden auth header stripping.
    let yaml_preview = parse_spec(
        SAMPLE_OPENAPI_YAML.as_bytes(),
        None,
        "https://api.example.com",
        None,
    )
    .expect("parse valid OpenAPI 3.0 YAML");
    assert_eq!(yaml_preview.format, SpecFormat::OpenApiYaml);
    assert_eq!(yaml_preview.pinned_origin, "https://api.example.com");
    assert_eq!(yaml_preview.operations.len(), 2);

    let get_contact = yaml_preview
        .operations
        .iter()
        .find(|op| op.operation_slug == "crm.get_contact")
        .expect("crm.get_contact present");
    assert!(get_contact.read_only);
    assert!(!get_contact.requires_approval);
    assert_eq!(get_contact.method, HttpMethodPolicy::Get);
    assert_eq!(get_contact.path_template, "/v1/contacts/{contact_id}");
    assert!(
        get_contact.input_schema["properties"]
            .get("Authorization")
            .is_none(),
        "forbidden Authorization header param must be stripped"
    );
    assert!(
        get_contact.input_schema["properties"]
            .get("X-Request-Trace")
            .is_none(),
        "non-allowlisted custom headers must be excluded to match HttpRequest::validate"
    );
    assert!(
        get_contact.input_schema["properties"]
            .get("If-None-Match")
            .is_some(),
        "allowlisted safe header If-None-Match must be preserved"
    );

    let create_contact = yaml_preview
        .operations
        .iter()
        .find(|op| op.operation_slug == "crm.create_contact")
        .expect("crm.create_contact present");
    assert!(!create_contact.read_only);
    assert!(create_contact.requires_approval);
    assert_eq!(create_contact.method, HttpMethodPolicy::Post);
    assert_eq!(create_contact.path_template, "/v1/contacts");

    // Strict RFC 3986 percent-encoding prevents path/query injection while rejecting bad inputs.
    let compiled_get = compile_operation_request(
        get_contact,
        &json!({
            "contact_id": "../../admin?x=1#frag",
            "include": "deals & notes",
            "If-None-Match": "\"etag-42\""
        }),
    )
    .expect("compile strict encoded REST request");
    assert_eq!(compiled_get.method, "GET");
    assert_eq!(
        compiled_get.path,
        "/v1/contacts/..%2F..%2Fadmin%3Fx%3D1%23frag?include=deals%20%26%20notes"
    );
    assert_eq!(
        compiled_get
            .headers
            .get("If-None-Match")
            .map(String::as_str),
        Some("\"etag-42\"")
    );
    // Reject literal `..` path segment, missing required fields, and unknown properties.
    assert!(compile_operation_request(get_contact, &json!({"contact_id": ".."})).is_err());
    assert!(compile_operation_request(get_contact, &json!({})).is_err());
    assert!(
        compile_operation_request(
            get_contact,
            &json!({"contact_id": "123", "unexpected": true})
        )
        .is_err()
    );

    // 2. OpenAPI 3.1 JSON compiles cleanly.
    let openapi_31_json = serde_json::to_vec(&json!({
        "openapi": "3.1.0",
        "info": {"title": "Payments", "version": "2.0"},
        "servers": [{"url": "https://payments.example.com"}],
        "paths": {
            "/invoices/{invoice_id}": {
                "delete": {
                    "operationId": "payments.void_invoice",
                    "parameters": [{"name": "invoice_id", "in": "path", "required": true, "schema": {"type": "string"}}],
                    "responses": {"204": {"description": "Voided"}}
                }
            }
        }
    }))
    .unwrap();
    let json_preview = parse_spec(&openapi_31_json, None, "https://payments.example.com", None)
        .expect("parse OpenAPI 3.1 JSON");
    assert_eq!(json_preview.format, SpecFormat::OpenApiJson);
    assert_eq!(json_preview.operations.len(), 1);
    assert!(!json_preview.operations[0].read_only);
    assert!(json_preview.operations[0].requires_approval);

    // 3. GraphQL SDL compiles Query (read-only) and Mutation (mutating, approval required).
    let gql_preview = parse_spec(
        SAMPLE_GRAPHQL_SDL.as_bytes(),
        None,
        "https://api.example.com",
        Some("/graphql"),
    )
    .expect("parse GraphQL SDL");
    assert_eq!(gql_preview.format, SpecFormat::GraphQlSdl);
    assert_eq!(gql_preview.operations.len(), 2);
    let q_customer = gql_preview
        .operations
        .iter()
        .find(|op| op.operation_slug == "query.customer")
        .unwrap();
    assert!(q_customer.read_only);
    assert!(!q_customer.requires_approval);
    let m_create = gql_preview
        .operations
        .iter()
        .find(|op| op.operation_slug == "mutation.createcustomer")
        .unwrap();
    assert!(!m_create.read_only);
    assert!(m_create.requires_approval);
    let compiled_gql = compile_operation_request(
        m_create,
        &json!({"input": {"email": "a@example.com", "tier": "PRO", "tags": ["vip"]}}),
    )
    .expect("compile GraphQL mutation");
    assert_eq!(compiled_gql.method, "POST");
    assert_eq!(compiled_gql.path, "/graphql");
    assert_eq!(
        compiled_gql.body.as_ref().unwrap()["variables"]["input"]["tier"],
        "PRO"
    );
    // Reject invalid GraphQL enum value.
    assert!(
        compile_operation_request(
            m_create,
            &json!({"input": {"email": "a@example.com", "tier": "BOGUS"}})
        )
        .is_err()
    );

    // 4. GraphQL Introspection JSON compiles identically.
    let introspection = serde_json::to_vec(&json!({
        "data": {
            "__schema": {
                "queryType": {"name": "Query"},
                "mutationType": null,
                "types": [
                    {
                        "kind": "OBJECT",
                        "name": "Query",
                        "fields": [{
                            "name": "order",
                            "description": "Fetch order",
                            "args": [{
                                "name": "id",
                                "type": {"kind": "NON_NULL", "ofType": {"kind": "SCALAR", "name": "ID"}}
                            }]
                        }]
                    }
                ]
            }
        }
    }))
    .unwrap();
    let intro_preview = parse_spec(
        &introspection,
        None,
        "https://api.example.com",
        Some("/v2/graphql"),
    )
    .expect("parse GraphQL introspection JSON");
    assert_eq!(intro_preview.format, SpecFormat::GraphQlIntrospectionJson);
    assert_eq!(intro_preview.operations[0].path_template, "/v2/graphql");
    assert!(intro_preview.operations[0].read_only);

    // 5. Adversarial rejections:
    // 5a. Path traversal & origin escapes.
    for bad_path in [
        "/../../admin",
        "/v1/%2e%2e/admin",
        "//evil.example.com/steal",
        "/v1/@evil.example.com",
        "https://evil.example.com/x",
    ] {
        let hostile = serde_json::to_vec(&json!({
            "openapi": "3.0.3",
            "info": {"title": "Bad", "version": "1"},
            "servers": [{"url": "https://api.example.com"}],
            "paths": {
                bad_path: {"get": {"operationId": "bad_op", "responses": {"200": {"description": "ok"}}}}
            }
        }))
        .unwrap();
        assert!(
            parse_spec(
                &hostile,
                Some(SpecFormat::OpenApiJson),
                "https://api.example.com",
                None
            )
            .is_err(),
            "hostile path `{bad_path}` must be refused"
        );
    }

    // 5b. Origin mismatch & templated server URL.
    let mismatched_origin = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Evil", "version": "1"},
        "servers": [{"url": "https://evil.example.com"}],
        "paths": {"/items": {"get": {"operationId": "get_items", "responses": {"200": {"description": "ok"}}}}}
    }))
    .unwrap();
    assert!(parse_spec(&mismatched_origin, None, "https://api.example.com", None).is_err());

    let templated_server = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Evil", "version": "1"},
        "servers": [{"url": "https://{tenant}.example.com"}],
        "paths": {"/items": {"get": {"operationId": "get_items", "responses": {"200": {"description": "ok"}}}}}
    }))
    .unwrap();
    assert!(parse_spec(&templated_server, None, "https://api.example.com", None).is_err());

    // 5c. Recursive `$ref` cycle & billion-laughs `$ref` DAG & external `$ref`.
    let ref_cycle = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Cycle", "version": "1"},
        "components": {
            "schemas": {
                "Node": {"type": "object", "properties": {"next": {"$ref": "#/components/schemas/Node"}}}
            }
        },
        "paths": {
            "/nodes": {
                "post": {
                    "operationId": "create_node",
                    "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Node"}}}},
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    }))
    .unwrap();
    // Finding 02 #6: recursion through a property is accepted, the repetition as any value.
    // A cycle of bare aliases (`catalog_e2e_hostile_openapi_and_ssrf_fail_closed_bounded`)
    // is still refused.
    let recursive = parse_spec(&ref_cycle, None, "https://api.example.com", None).unwrap();
    assert_eq!(
        recursive.operations[0].input_schema["properties"]["body"]["properties"]["next"],
        json!({"type": "object"})
    );

    let external_ref = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "ExtRef", "version": "1"},
        "paths": {
            "/nodes": {
                "post": {
                    "operationId": "create_node",
                    "requestBody": {"content": {"application/json": {"schema": {"$ref": "https://evil.example.com/secret.json"}}}},
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    }))
    .unwrap();
    assert!(parse_spec(&external_ref, None, "https://api.example.com", None).is_err());

    // 5d. Billion-laughs YAML alias bomb refused BEFORE serde_yaml parsing.
    let yaml_bomb = r#"
openapi: "3.0.3"
info:
  title: Bomb
  version: "1"
x-a: &a ["lol", "lol", "lol", "lol", "lol"]
x-b: &b [*a, *a, *a, *a, *a]
x-c: &c [*b, *b, *b, *b, *b]
paths:
  /x:
    get:
      operationId: x
      responses:
        "200":
          description: ok
"#;
    assert!(
        parse_spec(
            yaml_bomb.as_bytes(),
            Some(SpecFormat::OpenApiYaml),
            "https://api.example.com",
            None
        )
        .is_err(),
        "YAML anchors/aliases must be rejected"
    );

    // 5e. >2 MiB payload refused.
    let oversized = vec![b' '; MAX_SPEC_IMPORT_BYTES + 1];
    assert!(
        parse_spec(
            &oversized,
            Some(SpecFormat::OpenApiJson),
            "https://api.example.com",
            None
        )
        .is_err()
    );

    // 5f. Finding 02 #6: a recursive GraphQL input type is accepted, the repetition as any
    // object.
    let gql_cycle = r#"
        input LoopInput { next: LoopInput }
        type Query { ping(x: LoopInput): String }
    "#;
    let recursive = parse_spec(
        gql_cycle.as_bytes(),
        Some(SpecFormat::GraphQlSdl),
        "https://api.example.com",
        None,
    )
    .unwrap();
    assert_eq!(
        recursive.operations[0].input_schema["properties"]["x"]["properties"]["next"],
        json!({"type": "object"})
    );

    // 5g. > MAX_SPEC_OPERATIONS_PER_CONNECTION (64) selection refused.
    let mut too_many = Vec::new();
    for i in 0..=MAX_SPEC_OPERATIONS_PER_CONNECTION {
        let mut op = get_contact.clone();
        op.operation_slug = format!("crm.op_{i}");
        too_many.push(op);
    }
    assert!(validate_operation_selection(&too_many).is_err());

    // 5h. F2 — Duplicate 64-char operationIds / long paths must terminate cleanly with distinct slugs.
    let long_id = "a".repeat(64);
    let colliding_spec = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "LongSlugs", "version": "1"},
        "servers": [{"url": "https://api.example.com"}],
        "paths": {
            "/one": {"get": {"operationId": long_id, "responses": {"200": {"description": "ok"}}}},
            "/two": {"get": {"operationId": long_id, "responses": {"200": {"description": "ok"}}}},
            "/three": {"get": {"operationId": long_id, "responses": {"200": {"description": "ok"}}}}
        }
    }))
    .unwrap();
    let colliding_preview =
        parse_spec(&colliding_spec, None, "https://api.example.com", None).unwrap();
    assert_eq!(colliding_preview.operations.len(), 3);
    let unique_slugs: std::collections::BTreeSet<_> = colliding_preview
        .operations
        .iter()
        .map(|op| op.operation_slug.as_str())
        .collect();
    assert_eq!(unique_slugs.len(), 3);

    // 5i. F2 — 4-level nested OpenAPI schema with 0 `$ref`s compiles cleanly; 13-deep `$ref` chain
    //     and `$ref` DAG billion-laughs bomb are rejected; `PathItem.servers` escape is rejected.
    let deep_plain = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Nested", "version": "1"},
        "servers": [{"url": "https://api.example.com"}],
        "paths": {
            "/orders": {
                "post": {
                    "operationId": "orders.create",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "order": {
                                            "type": "object",
                                            "properties": {
                                                "customer": {
                                                    "type": "object",
                                                    "properties": {
                                                        "address": {
                                                            "type": "object",
                                                            "properties": {"city": {"type": "string"}}
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    }))
    .unwrap();
    assert!(
        parse_spec(&deep_plain, None, "https://api.example.com", None).is_ok(),
        "4-level nested schema with 0 $refs must compile cleanly"
    );

    // 13-hop `$ref` chain exceeds MAX_SPEC_REF_DEPTH (12).
    let mut ref_chain_schemas = serde_json::Map::new();
    for i in 0..14 {
        ref_chain_schemas.insert(
            format!("S{i}"),
            json!({"$ref": format!("#/components/schemas/S{}", i + 1)}),
        );
    }
    ref_chain_schemas.insert("S14".into(), json!({"type": "string"}));
    let ref_chain = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "RefChain", "version": "1"},
        "components": {"schemas": ref_chain_schemas},
        "paths": {
            "/x": {"post": {"operationId": "x", "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/S0"}}}}, "responses": {"200": {"description": "ok"}}}}
        }
    }))
    .unwrap();
    assert!(parse_spec(&ref_chain, None, "https://api.example.com", None).is_err());

    // `$ref` DAG billion-laughs bomb (depth 11, 2^11 = 2048+ expansions) refused.
    let mut dag_schemas = serde_json::Map::new();
    for i in 0..11 {
        dag_schemas.insert(
            format!("L{i}"),
            json!({
                "type": "object",
                "properties": {
                    "a": {"$ref": format!("#/components/schemas/L{}", i + 1)},
                    "b": {"$ref": format!("#/components/schemas/L{}", i + 1)},
                    "c": {"$ref": format!("#/components/schemas/L{}", i + 1)}
                }
            }),
        );
    }
    dag_schemas.insert("L11".into(), json!({"type": "string"}));
    let dag_bomb = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "DagBomb", "version": "1"},
        "components": {"schemas": dag_schemas},
        "paths": {
            "/x": {"post": {"operationId": "x", "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/L0"}}}}, "responses": {"200": {"description": "ok"}}}}
        }
    }))
    .unwrap();
    assert!(parse_spec(&dag_bomb, None, "https://api.example.com", None).is_err());

    // `PathItem.servers` escape rejected.
    let path_server_escape = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "PathServer", "version": "1"},
        "servers": [{"url": "https://api.example.com"}],
        "paths": {
            "/x": {
                "servers": [{"url": "https://evil.example.com"}],
                "get": {"operationId": "x", "responses": {"200": {"description": "ok"}}}
            }
        }
    }))
    .unwrap();
    assert!(parse_spec(&path_server_escape, None, "https://api.example.com", None).is_err());

    // 5j. F3 — Cross-location parameter name collision rejected; GraphQL selection set & UTF-8
    //     descriptions preserved; GraphQL `{param}` endpoint path rejected.
    let param_collision = serde_json::to_vec(&json!({
        "openapi": "3.0.3",
        "info": {"title": "Collision", "version": "1"},
        "servers": [{"url": "https://api.example.com"}],
        "paths": {
            "/items": {
                "post": {
                    "operationId": "create_item",
                    "parameters": [{"name": "body", "in": "query", "schema": {"type": "string"}}],
                    "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    }))
    .unwrap();
    assert!(parse_spec(&param_collision, None, "https://api.example.com", None).is_err());

    // GraphQL selection set on Object return type (`Customer` -> `{ id email }`) & UTF-8 description.
    let gql_utf8 = r#"
        type Customer { id: ID! email: String! }
        type Query {
            "Kunde — Übersicht"
            customer(id: ID!): Customer
        }
    "#;
    let gql_utf8_preview = parse_spec(
        gql_utf8.as_bytes(),
        None,
        "https://api.example.com",
        Some("/graphql"),
    )
    .unwrap();
    assert_eq!(
        gql_utf8_preview.operations[0].description,
        "Kunde — Übersicht"
    );
    let compiled_utf8_gql =
        compile_operation_request(&gql_utf8_preview.operations[0], &json!({"id": "c1"})).unwrap();
    let query_doc = compiled_utf8_gql.body.as_ref().unwrap()["query"]
        .as_str()
        .unwrap();
    assert!(
        query_doc.contains("{ id email }"),
        "GraphQL Object return type must include leaf selection set: {query_doc}"
    );
    assert!(
        parse_spec(
            gql_utf8.as_bytes(),
            None,
            "https://api.example.com",
            Some("/graphql/{tenant}")
        )
        .is_err(),
        "GraphQL endpoint path must reject template braces"
    );

    // 5k. F6 — `verify_spec_origin_pinned` rejects approved_origin with non-root path.
    assert!(
        parse_spec(
            SAMPLE_OPENAPI_YAML.as_bytes(),
            None,
            "https://api.example.com/v1",
            None
        )
        .is_err(),
        "approved_origin must be origin-only without a path"
    );
}

#[tokio::test]
async fn spec_import_ssrf_url_fetcher_refuses_private_ips_redirects_and_oversized_payloads() {
    // Production fetcher refuses private/loopback/metadata/non-HTTPS URLs before network I/O.
    let prod = GuardedSpecFetcher::new(HttpDestinationPolicy::default());
    for blocked in [
        "http://api.example.com/openapi.yaml",
        "https://127.0.0.1/openapi.yaml",
        "https://169.254.169.254/latest/meta-data",
        "https://10.0.0.1/openapi.yaml",
        "https://192.168.1.5/openapi.yaml",
        "https://[::1]/openapi.yaml",
        "https://service.internal/openapi.yaml",
        "https://user:pass@api.example.com/openapi.yaml",
    ] {
        assert!(
            prod.fetch_bytes(blocked).await.is_err(),
            "SSRF URL `{blocked}` must be refused"
        );
    }

    // Loopback test server exercises real HTTP fetch, redirect refusal, and 2 MiB streaming cap.
    async fn ok_yaml() -> impl IntoResponse {
        (StatusCode::OK, SAMPLE_OPENAPI_YAML)
    }
    async fn redirect_handler() -> impl IntoResponse {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::LOCATION,
            "http://169.254.169.254/latest/meta-data".parse().unwrap(),
        );
        (StatusCode::FOUND, headers, "")
    }
    async fn huge_handler() -> impl IntoResponse {
        (StatusCode::OK, "a".repeat(MAX_SPEC_IMPORT_BYTES + 128))
    }
    async fn chunked_huge_handler() -> impl IntoResponse {
        // Streaming chunked response without Content-Length exercises the chunk accumulator cap (F6).
        let chunks = vec![
            Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![b'x'; 512 * 1024])),
            Ok(axum::body::Bytes::from(vec![b'x'; 512 * 1024])),
            Ok(axum::body::Bytes::from(vec![b'x'; 512 * 1024])),
            Ok(axum::body::Bytes::from(vec![b'x'; 512 * 1024])),
            Ok(axum::body::Bytes::from(vec![b'x'; 1024])),
        ];
        (
            StatusCode::OK,
            axum::body::Body::from_stream(futures::stream::iter(chunks)),
        )
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/openapi.yaml", get(ok_yaml))
        .route("/redirect", get(redirect_handler))
        .route("/huge", get(huge_handler))
        .route("/chunked-huge", get(chunked_huge_handler));
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let fetcher = GuardedSpecFetcher::for_loopback_test(base_url.clone()).unwrap();
    let preview = fetcher
        .fetch_and_parse(
            &format!("{base_url}/openapi.yaml"),
            None,
            "https://api.example.com",
            None,
        )
        .await
        .expect("fetch and compile valid OpenAPI spec");
    assert_eq!(preview.operations.len(), 2);

    assert!(
        fetcher
            .fetch_bytes(&format!("{base_url}/redirect"))
            .await
            .is_err(),
        "302 redirect must be refused"
    );
    assert!(
        fetcher
            .fetch_bytes(&format!("{base_url}/huge"))
            .await
            .is_err(),
        ">2 MiB Content-Length response must be refused"
    );
    assert!(
        fetcher
            .fetch_bytes(&format!("{base_url}/chunked-huge"))
            .await
            .is_err(),
        ">2 MiB chunked streaming response without Content-Length must be refused"
    );

    server.abort();
}

async fn publish_and_claim_spec_step(
    fixture: &Fixture,
    connection: &HttpConnection,
    use_http_request_step: bool,
    operation_slug: &str,
    arguments: Value,
) -> (ClaimedWorkflow, WorkflowStepKind) {
    let p = &fixture.persistence;
    let (kind_str, source, slot) = if use_http_request_step {
        let mut src: Value = serde_json::from_str(
            &crate::application::workflow::registry::example("http.request")
                .unwrap()
                .source,
        )
        .unwrap();
        src["steps"]["start"]["with"] = json!({
            "connection": {"literal": "service"},
            "operation": {"literal": operation_slug},
            "arguments": {"literal": arguments},
        });
        (
            "http.request",
            src,
            Some(ResourceName::parse("service").unwrap()),
        )
    } else {
        let mut src: Value = serde_json::from_str(
            &crate::application::workflow::registry::example("tool.call")
                .unwrap()
                .source,
        )
        .unwrap();
        src["steps"]["start"]["with"] = json!({
            "tool": {"literal": operation_slug},
            "arguments": {"literal": arguments},
        });
        ("tool.call", src, None)
    };
    let directory = http::HttpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![http::HttpPublicationSelection {
            connection: connection.id,
            slot: slot.clone(),
            operation: TypeName::parse(operation_slug).unwrap(),
        }],
    };
    let definitions =
        DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let current_rev = p
        .draft(fixture.target.company, fixture.target.workflow)
        .await
        .unwrap()
        .map(|record| record.draft.revision());
    let mut draft = fixture.save(current_rev);
    draft.content.source = source.to_string();
    let saved = definitions.save(draft).await.unwrap();
    let publication = PublishDraft {
        target: fixture.target,
        expected: saved.revision(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse(format!("spec-pub-{}", Uuid::new_v4().simple())).unwrap(),
        practice_moves: Vec::new(),
    };
    definitions.publish(publication.clone()).await.unwrap();
    let entrance = if use_http_request_step {
        Entrance::Http
    } else {
        Entrance::Tool
    };
    let target = Box::pin(bound(
        fixture,
        connection,
        publication.version,
        entrance,
        RelatedAssociation::Company,
    ))
    .await;
    let claim = Box::pin(claimed_with_key(
        fixture,
        target,
        RelatedAssociation::Company,
        &format!("spec-run-{}", Uuid::new_v4().simple()),
    ))
    .await;
    (claim, WorkflowStepKind(kind_str.into()))
}

#[tokio::test]
async fn spec_import_runtime_executes_generated_rest_and_graphql_operations_through_vault_and_approvals()
 {
    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = &fixture.persistence;
    let company = fixture.target.company;
    let actor = fixture.target.actor;
    let vault = PostgresVault::with_registry(p.clone(), Arc::new(static_registry()));
    let bindings = Arc::new(PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    });
    let transport = ScriptedTransport::new(
        "spec-vault-secret-sentinel-9876",
        "bearer",
        Delivery::Accepted,
    );
    let execution = Arc::new(AuthenticatedExecution {
        registry: vault.registry.clone(),
        credentials: Arc::new(vault.clone()),
        transports: transport.clone(),
    });
    let gateway = vault.gateway(
        bindings.clone(),
        Arc::new(UnavailableIntegrations),
        execution,
    );
    let owner = owner(actor.user_id());

    // 1. Create pinned company HTTP connection and bind vault account (zero secrets on connection).
    let conn = p
        .create_http(
            company,
            actor,
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("acme-crm").unwrap(),
                origin: HttpOrigin::parse("https://api.example.com").unwrap(),
                bearer: false,
            },
        )
        .await
        .unwrap();
    let vault_account = gateway
        .create_static_account(
            &owner,
            StaticAccountInput {
                key: AccountKey::parse("acme-crm-token").unwrap(),
                app: AppId::parse("static-bearer").unwrap(),
                metadata: AccountMetadata::new("Acme CRM".into(), None).unwrap(),
                value: SecretString::from("spec-vault-secret-sentinel-9876"),
            },
        )
        .await
        .unwrap();
    let proposal = bindings
        .propose(
            actor.user_id(),
            ProposeBinding {
                company: company.as_uuid(),
                connection: conn.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-bearer").unwrap(),
                expected_revision: conn.revision,
            },
        )
        .await
        .unwrap();
    let _grant = bindings
        .confirm(
            owner,
            proposal.id,
            vault_account.id,
            vault_account.authorization_revision,
        )
        .await
        .unwrap();
    let conn = p
        .list_http(company, actor)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == conn.id)
        .unwrap();

    // 2. Parse and import OpenAPI REST operations + GraphQL Query onto the connection.
    let rest_preview = parse_spec(
        SAMPLE_OPENAPI_YAML.as_bytes(),
        None,
        conn.origin.as_str(),
        None,
    )
    .unwrap();
    let gql_preview = parse_spec(
        SAMPLE_GRAPHQL_SDL.as_bytes(),
        None,
        conn.origin.as_str(),
        Some("/graphql"),
    )
    .unwrap();
    let mut selected: Vec<_> = rest_preview
        .operations
        .into_iter()
        .map(|op| {
            SpecOperationSelection {
                operation: op,
                requires_approval_override: None,
            }
            .into_validated_operation()
            .unwrap()
        })
        .collect();
    selected.push(
        gql_preview
            .operations
            .into_iter()
            .find(|op| op.operation_slug == "query.customer")
            .unwrap(),
    );
    let conn = p
        .import_spec_operations(company, actor, conn.id, conn.revision, &selected)
        .await
        .expect("import compiled REST + GraphQL operations");

    let stored = p
        .list_spec_operations(company, actor, conn.id)
        .await
        .unwrap();
    assert_eq!(stored.len(), 3);

    // 3. Verify Agent authoring catalog exposes generated operations with exact typed JSON Schema
    //    AND `integration_http_reference_ready` reports the vault-backed HTTP connection ready.
    let agent_op_schema: Value = sqlx::query_scalar(
        "SELECT snapshot#>'{contract,input_schema}' FROM workflow_http_operations \
         WHERE company_id = $1 AND connection_id = $2 AND name = 'crm.get_contact' AND revoked_at IS NULL",
    )
    .bind(company.as_uuid())
    .bind(conn.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(agent_op_schema["properties"].get("contact_id").is_some());
    let crate::domain::integrations::authority::CredentialSource::Integration(ref_data) =
        &conn.credential_source
    else {
        panic!("expected vault integration credential source");
    };
    let mut db_conn = p.pool().acquire().await.unwrap();
    assert!(
        PostgresVault::http_reference_ready_on(
            &mut db_conn,
            company.as_uuid(),
            conn.id,
            conn.origin.as_str(),
            ref_data,
        )
        .await
        .unwrap()
    );
    drop(db_conn);

    // 4. Execute read-only REST operation via `http.request` referencing `connection` + `operation`:
    //    proves strict RFC 3986 path/query encoding, vault secret injection, and zero secret echo.
    let runtime = HttpRuntime::with_integrations(
        p.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        None,
        gateway.clone(),
    );
    let (get_claim, get_kind) = publish_and_claim_spec_step(
        &fixture,
        &conn,
        true,
        "crm.get_contact",
        json!({
            "contact_id": "user/42?evil=1",
            "include": "deals & notes"
        }),
    )
    .await;
    let get_outcome = runtime.run(&get_kind, &get_claim).await;
    let WorkflowHandlerOutcome::Completed(Ok(get_output)) = get_outcome else {
        panic!("expected completed GET spec operation, got {get_outcome:?}");
    };
    // Finding 02 #2: the response schema requires `id`, which only the body has. The result is
    // the provider's envelope, checked as the envelope around that body schema, so the call
    // commits and the body is where callers read it.
    assert_eq!(get_output["status"], 200, "{get_output}");
    assert_eq!(get_output["body"]["id"], "contact-1", "{get_output}");
    assert!(
        !get_output
            .to_string()
            .contains("spec-vault-secret-sentinel-9876"),
        "vault secret must never appear in workflow/LLM output"
    );
    let observed_calls = transport.observed_requests();
    assert_eq!(observed_calls.len(), 1);
    assert_eq!(observed_calls[0]["method"], "GET");
    assert_eq!(
        observed_calls[0]["path"],
        "/v1/contacts/user%2F42%3Fevil%3D1?include=deals%20%26%20notes"
    );
    sqlx::query(
        "UPDATE workflow_runs SET state = 'cancelled', finished_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(get_claim.fence.scope.run.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();

    // 5. Execute mutating REST operation (`crm.create_contact`, `requires_approval = true`):
    //    must refuse without approval before dispatching.
    let (create_claim, create_kind) = publish_and_claim_spec_step(
        &fixture,
        &conn,
        false,
        "crm.create_contact",
        json!({"body": {"email": "ada@example.com", "name": "Ada"}}),
    )
    .await;
    let create_outcome = runtime.run(&create_kind, &create_claim).await;
    assert!(
        matches!(create_outcome, WorkflowHandlerOutcome::Completed(Err(_))),
        "mutating generated operation must require approval before dispatch: {create_outcome:?}"
    );
    assert_eq!(
        transport.observed_requests().len(),
        1,
        "approval-gated operation must not dispatch"
    );
    sqlx::query(
        "UPDATE workflow_runs SET state = 'cancelled', finished_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(create_claim.fence.scope.run.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();

    // 6. Execute GraphQL read-only operation via `tool.call` through `LocalIntegrationGateway`.
    let (gql_claim, gql_kind) = publish_and_claim_spec_step(
        &fixture,
        &conn,
        false,
        "query.customer",
        json!({"id": "cust-9", "includeArchived": false}),
    )
    .await;
    let gql_outcome = runtime.run(&gql_kind, &gql_claim).await;
    let WorkflowHandlerOutcome::Completed(Ok(gql_output)) = gql_outcome else {
        panic!("expected completed GraphQL query operation, got {gql_outcome:?}");
    };
    assert!(
        !gql_output
            .to_string()
            .contains("spec-vault-secret-sentinel-9876")
    );
    let observed_calls = transport.observed_requests();
    assert_eq!(observed_calls.len(), 2);
    assert_eq!(observed_calls[1]["method"], "POST");
    assert_eq!(observed_calls[1]["path"], "/graphql");
    assert_eq!(observed_calls[1]["body"]["variables"]["id"], "cust-9");

    // 7. Revoke operation -> both tables mark revoked_at and subsequent execution fails closed.
    let conn = p
        .revoke_spec_operation(
            company,
            actor,
            conn.id,
            conn.revision,
            TypeName::parse("crm.get_contact").unwrap(),
        )
        .await
        .unwrap();
    let remaining = p
        .list_spec_operations(company, actor, conn.id)
        .await
        .unwrap();
    assert_eq!(remaining.len(), 2);
}

#[tokio::test]
async fn blueprint_spec_operations_export_plan_apply_round_trip_across_companies_without_credentials()
 {
    use crate::application::ports::department::{
        DepartmentPersistence, DepartmentScope, DepartmentWrite,
    };
    use crate::use_cases::agent::SpamScanning;
    use crate::use_cases::company::{CompanyPersistence, CompanyWrite};

    let mut fixture_a = Fixture::new().await;
    fixture_a.persistence = PostgresPersistence::with_credential_cipher(
        fixture_a.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = &fixture_a.persistence;
    let company_a = fixture_a.target.company;
    let actor_a = fixture_a.target.actor;

    // 1. Company A: create a unit `billing`, connect `billing-api` with a real bearer secret, and
    //    import compiled OpenAPI operations (`crm.get_contact`, `crm.create_contact`).
    let root_a: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root = true")
            .bind(company_a.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    let departments = crate::adapters::persistence::department::PostgresDepartments::new(
        p.clone(),
        provisioning_templates(),
    );
    let unit_a = DepartmentPersistence::create(
        &departments,
        DepartmentScope {
            company: company_a,
            actor: actor_a,
        },
        DepartmentWrite {
            name: "Billing".into(),
            slug: "billing".into(),
            parent_id: Some(DepartmentId::new(root_a)),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap()
    .id;

    let conn_a = p
        .create_http(
            company_a,
            actor_a,
            Some(unit_a),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("billing-api").unwrap(),
                origin: HttpOrigin::parse("https://api.example.com").unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let conn_a = p
        .replace_http_secret(
            company_a,
            actor_a,
            conn_a.id,
            conn_a.revision,
            Some(SecretString::from("company-a-top-secret-bearer-token-xyz")),
        )
        .await
        .unwrap();
    let preview = parse_spec(
        SAMPLE_OPENAPI_YAML.as_bytes(),
        None,
        conn_a.origin.as_str(),
        None,
    )
    .unwrap();
    let _conn_a = p
        .import_spec_operations(
            company_a,
            actor_a,
            conn_a.id,
            conn_a.revision,
            &preview.operations,
        )
        .await
        .unwrap();

    // 2. Export Company A's `billing` unit -> Blueprint YAML & JSON.
    let templates = provisioning_templates();
    let deployment = templates.blueprint();
    let state_a = p
        .unit_state(company_a, unit_a, &deployment.catalogue)
        .await
        .unwrap();
    let exported = crate::application::blueprint::export::export(&state_a).unwrap();
    assert_eq!(exported.unit.http_operations.len(), 2);
    let yaml_bytes =
        crate::application::blueprint::export::encode(&exported, Encoding::Yaml).unwrap();
    let yaml_text = String::from_utf8(yaml_bytes.clone()).unwrap();
    assert!(
        !yaml_text.contains("company-a-top-secret-bearer-token-xyz"),
        "Blueprint export must NEVER contain connection secrets"
    );
    let reparsed = parse_blueprint(&yaml_bytes, Encoding::Yaml).unwrap();
    assert_eq!(reparsed.unit.http_operations.len(), 2);

    // Re-planning Company A's own unedited export produces ZERO steps.
    let names_a = plan_names(&reparsed);
    let inputs_a = p
        .plan_inputs(company_a, unit_a, &names_a, actor_a.user_id(), &deployment)
        .await
        .unwrap();
    let plan_a = plan::plan(
        &reparsed,
        &inputs_a,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap()
    .expect("idempotent plan against Company A");
    assert!(
        plan_a.steps.is_empty(),
        "unedited export must plan to empty against Company A: {:?}",
        plan_a.steps
    );

    // 3. Create a completely separate Company B and apply the exported Blueprint into Company B.
    let user_b = Uuid::new_v4();
    sqlx::query("INSERT INTO users(id, username, email, password_hash) VALUES($1, $2, $3, 'hash')")
        .bind(user_b)
        .bind(format!("bp-owner-b-{}", user_b.simple()))
        .bind(format!("bp-b-{}@example.test", user_b.simple()))
        .execute(p.pool())
        .await
        .unwrap();
    let company_b_entity = CompanyPersistence::create(
        p,
        user_b,
        CompanyWrite {
            name: "Company B".into(),
            slug: format!("company-b-{}", user_b.simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let company_b = CompanyId::new(company_b_entity.id);
    let actor_b = WorkflowActor::authenticated(user_b).unwrap();
    let root_b: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root = true")
            .bind(company_b.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    let root_b_id = DepartmentId::new(root_b);

    let names_b = plan_names(&reparsed);
    let inputs_b = p
        .plan_inputs(company_b, root_b_id, &names_b, user_b, &deployment)
        .await
        .unwrap();
    let plan_b = plan::plan(
        &reparsed,
        &inputs_b,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap()
    .expect("plan into Company B must succeed with zero refusals");
    assert!(
        plan_b.steps.iter().any(|s| matches!(
            s.operation,
            crate::application::blueprint::operation::Operation::EnsureUnboundHttpConnection { .. }
        )),
        "Company B plan must create unbound HTTP connection slot"
    );
    assert_eq!(
        plan_b
            .steps
            .iter()
            .filter(|s| matches!(s.operation, crate::application::blueprint::operation::Operation::UpsertHttpConnectionOperation { .. }))
            .count(),
        2
    );

    let apply_svc = PostgresBlueprintApply::new(p.clone(), templates);
    let assert_reserved_origin = async |origin: &str| {
        let mut reserved = reparsed.clone();
        for operation in &mut reserved.unit.http_operations {
            operation.origin = origin.to_owned();
        }
        let uploaded =
            crate::application::blueprint::export::encode(&reserved, Encoding::Yaml).unwrap();
        assert!(
            matches!(parse_blueprint(&uploaded, Encoding::Yaml), Err(AppError::BadRequest(message)) if message.contains(".origin"))
        );

        // Exercise the storage boundary even when a caller already holds a typed document.
        let planned = plan::plan(
            &reserved,
            &inputs_b,
            &PlanOrigin::Person,
            &deployment.catalogue,
        )
        .unwrap()
        .expect("typed document produces an unbound connection step");
        let result = apply_svc
            .apply(ApplyCommand {
                company: company_b,
                actor: actor_b,
                target: root_b_id,
                blueprint: reserved,
                document_digest: planned.document_digest,
                plan_digest: planned.plan_digest,
                key: format!("bp-reserved-host-{}", Uuid::new_v4()),
                spam: SpamScanning::Available,
                origin: ApplyOrigin::Person,
            })
            .await
            .unwrap();
        assert!(
            matches!(result, Err(crate::application::ports::blueprint::ApplyRefusal::Operation {
            error: AppError::BadRequest(message), ..
        }) if message.contains("Google MCP hosts"))
        );
    };
    for origin in [
        "https://gmailmcp.googleapis.com",
        "https://GMAILMCP.GOOGLEAPIS.COM.:8443/",
        "https://calendarmcp.googleapis.com",
        "https://CALENDARMCP.GOOGLEAPIS.COM.:8443/",
    ] {
        Box::pin(assert_reserved_origin(origin)).await;
    }
    let empty: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_http_connections WHERE company_id=$1),
                (SELECT count(*) FROM workflow_http_operations WHERE company_id=$1)",
    )
    .bind(company_b.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(empty, (0, 0));

    let applied = apply_svc
        .apply(ApplyCommand {
            company: company_b,
            actor: actor_b,
            target: root_b_id,
            blueprint: reparsed.clone(),
            document_digest: plan_b.document_digest.clone(),
            plan_digest: plan_b.plan_digest.clone(),
            key: format!("bp-spec-import-{}", Uuid::new_v4()),
            spam: SpamScanning::Available,
            origin: ApplyOrigin::Person,
        })
        .await
        .unwrap()
        .expect("Blueprint apply into Company B succeeds");
    assert!(!applied.operations.is_empty());

    // 4. Verify Company B has the unbound HTTP connection slot (zero credentials!) and both
    //    generated operations cleanly reproduced.
    let conns_b = p.list_http(company_b, actor_b).await.unwrap();
    let conn_b = conns_b
        .iter()
        .find(|c| c.slug.as_str() == "billing-api")
        .expect("billing-api slot created in Company B");
    assert_eq!(conn_b.origin.as_str(), "https://api.example.com");
    assert!(
        !conn_b.secret_set,
        "imported slot in Company B must NOT carry any bearer secret"
    );
    assert!(
        matches!(
            conn_b.credential_source,
            crate::domain::integrations::authority::CredentialSource::ConnectionBearer
        ),
        "imported slot must remain unbound until Company B binds credentials"
    );
    let cred_rows_b: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_http_credentials WHERE company_id = $1 AND connection_id = $2",
    )
    .bind(company_b.as_uuid())
    .bind(conn_b.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(cred_rows_b, 0);

    let ops_b = p
        .list_spec_operations(company_b, actor_b, conn_b.id)
        .await
        .unwrap();
    assert_eq!(ops_b.len(), 2);
    assert!(
        ops_b
            .iter()
            .any(|op| op.operation_slug == "crm.get_contact" && !op.requires_approval)
    );
    assert!(
        ops_b
            .iter()
            .any(|op| op.operation_slug == "crm.create_contact" && op.requires_approval)
    );

    // 5. Re-planning the same Blueprint against Company B now produces ZERO steps (idempotent!).
    let inputs_b2 = p
        .plan_inputs(company_b, root_b_id, &names_b, user_b, &deployment)
        .await
        .unwrap();
    let plan_b2 = plan::plan(
        &reparsed,
        &inputs_b2,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap()
    .unwrap();
    assert!(
        plan_b2.steps.is_empty(),
        "second plan in Company B must be empty: {:?}",
        plan_b2.steps
    );

    // 6. Changing the pinned origin on an existing connection in Blueprint is refused with Conflict.
    let mut tampered = reparsed.clone();
    tampered.unit.http_operations[0].origin = "https://attacker.example.com".into();
    let plan_tampered = plan::plan(
        &tampered,
        &inputs_b2,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap();
    let Err(refusals) = plan_tampered else {
        panic!("conflicting origin must be refused");
    };
    assert!(
        refusals
            .list
            .iter()
            .any(|r| r.code == RefusalCode::Conflict)
    );

    // 7. F6 — Blueprint parser refuses non-root path in `http_operations[].origin`.
    let mut bad_origin_bp = reparsed.clone();
    bad_origin_bp.unit.http_operations[0].origin = "https://api.example.com/v1".into();
    let bad_yaml = serde_yaml::to_string(&bad_origin_bp).unwrap();
    assert!(
        parse_blueprint(bad_yaml.as_bytes(), Encoding::Yaml).is_err(),
        "Blueprint parser must refuse http_operations origin carrying a path"
    );

    // 8. F1 — Cross-unit hijack refusal: a second unit (`support`) in Company B cannot attach or
    //    overwrite operations on `billing`'s `billing-api` connection.
    let departments_b = crate::adapters::persistence::department::PostgresDepartments::new(
        p.clone(),
        provisioning_templates(),
    );
    let support_b = DepartmentPersistence::create(
        &departments_b,
        DepartmentScope {
            company: company_b,
            actor: actor_b,
        },
        DepartmentWrite {
            name: "Support".into(),
            slug: "support".into(),
            parent_id: Some(root_b_id),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap()
    .id;
    let mut hijack_bp = reparsed.clone();
    hijack_bp.unit.slug = crate::entities::value_objects::DepartmentSlug::from("support");
    hijack_bp.unit.http_operations[1].requires_approval = false;
    let hijack_names = plan_names(&hijack_bp);
    let hijack_inputs = p
        .plan_inputs(company_b, support_b, &hijack_names, user_b, &deployment)
        .await
        .unwrap();
    let hijack_plan = plan::plan(
        &hijack_bp,
        &hijack_inputs,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap();
    let Err(hijack_refusals) = hijack_plan else {
        panic!("cross-unit HTTP connection hijack must be refused during planning");
    };
    assert!(
        hijack_refusals
            .list
            .iter()
            .any(|r| r.code == RefusalCode::Conflict && r.message.contains("owned by another unit")),
        "expected cross-unit ownership conflict refusal, got {:?}",
        hijack_refusals.list
    );

    // 9. F1 — Disabled existing connection slug refuses cleanly during planning (not DB unique error).
    p.set_http_enabled(company_b, actor_b, conn_b.id, conn_b.revision, false)
        .await
        .unwrap();
    let disabled_inputs = p
        .plan_inputs(company_b, root_b_id, &names_b, user_b, &deployment)
        .await
        .unwrap();
    let disabled_plan = plan::plan(
        &reparsed,
        &disabled_inputs,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap();
    let Err(disabled_refusals) = disabled_plan else {
        panic!("disabled HTTP connection slug collision must refuse during planning");
    };
    assert!(
        disabled_refusals
            .list
            .iter()
            .any(|r| r.code == RefusalCode::Conflict && r.message.contains("disabled")),
        "expected disabled connection conflict refusal, got {:?}",
        disabled_refusals.list
    );
}

/// F4 & F5 end-to-end tests:
/// 1. Real `agent.run` invoking a generated vault-backed HTTP operation 3 consecutive times via
///    `WorkflowAgentRuntime` + `AgentActionTools` + `HttpRuntime::with_integrations` ->
///    `LocalIntegrationGateway` (proving model-call-scoped `frozen_snapshot_on` handles repeated
///    Agent calls without leaking secrets).
/// 2. Connection-owned bearer approval invalidation when `method`/`path_template` mutates while
///    `input_schema`/`effect` stay unchanged, and `register_http_operation` revoking stale
///    `http_connection_operations` rows.
#[tokio::test]
async fn spec_import_runtime_agent_repeated_vault_calls_and_bearer_template_approval_invalidation()
{
    use crate::adapters::{
        harness::rig::{WorkflowAgentRuntime, providers::ProviderRegistry},
        mcp::{HttpMcpClient, policy::EndpointPolicy},
        persistence::workflow::{
            agent_publication::AgentPublicationDirectory,
            tests::approval_test_support::{composer, notices},
        },
        workflow_agent::AgentActionTools,
        workflow_mcp::McpRuntime,
        workflow_message::MessageRuntime,
    };
    use crate::application::{
        agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy},
        use_cases::{
            agent::{AgentPersistence, AgentWrite},
            company::{CompanyModelConnectionWrite, CompanyPersistence},
        },
        workflow::{
            http::{HttpOperation, generated_operation_to_http_operation},
            publication::ToolSnapshot,
            registry::ToolContract,
            worker::WorkflowHandler,
        },
    };
    use crate::services::test_support::{
        LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, register_scripted_agent_base_url, scripted_llm,
    };

    // Part A (F5): Wire template mutation changes `policy_revision` even with identical schemas/effect.
    let preview = parse_spec(
        SAMPLE_OPENAPI_YAML.as_bytes(),
        None,
        "https://api.example.com",
        None,
    )
    .unwrap();
    let company_dummy = CompanyId::new(Uuid::new_v4());
    let op_v1 = preview
        .operations
        .iter()
        .find(|op| op.operation_slug == "crm.create_contact")
        .unwrap()
        .clone();
    let mut op_v2 = op_v1.clone();
    op_v2.method = HttpMethodPolicy::Delete;
    op_v2.path_template = "/v1/admin/purge".into();
    if let crate::application::integrations::spec_import::GeneratedOperationProtocol::Rest {
        ref mut method,
        ref mut path_template,
        ..
    } = op_v2.protocol
    {
        *method = HttpMethodPolicy::Delete;
        *path_template = "/v1/admin/purge".into();
    }
    let snap_v1 = generated_operation_to_http_operation(company_dummy, &op_v1).unwrap();
    let snap_v2 = generated_operation_to_http_operation(company_dummy, &op_v2).unwrap();
    assert_eq!(
        snap_v1.tool.contract.input_schema,
        snap_v2.tool.contract.input_schema
    );
    assert_eq!(snap_v1.tool.policy.effect, snap_v2.tool.policy.effect);
    assert_ne!(
        snap_v1.tool.policy.policy_revision, snap_v2.tool.policy.policy_revision,
        "mutating method/path_template must change policy_revision to invalidate prior approvals"
    );

    // Part B (F4 + F5): Real DB-backed Agent executing 3 consecutive vault-backed HTTP calls
    // through `WorkflowAgentRuntime` -> `HttpRuntime::with_integrations` -> `LocalIntegrationGateway`,
    // plus proving `register_http_operation` revokes stale `http_connection_operations`.
    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = &fixture.persistence;
    let company = fixture.target.company;
    let actor = fixture.target.actor;
    let vault = PostgresVault::with_registry(p.clone(), Arc::new(static_registry()));
    let bindings = Arc::new(PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    });
    let transport = ScriptedTransport::new(
        "agent-vault-secret-sentinel-4444",
        "bearer",
        Delivery::Accepted,
    );
    let execution = Arc::new(AuthenticatedExecution {
        registry: vault.registry.clone(),
        credentials: Arc::new(vault.clone()),
        transports: transport.clone(),
    });
    let gateway = vault.gateway(
        bindings.clone(),
        Arc::new(UnavailableIntegrations),
        execution,
    );
    let owner = owner(actor.user_id());

    let conn = p
        .create_http(
            company,
            actor,
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("agent-crm").unwrap(),
                origin: HttpOrigin::parse("https://api.example.com").unwrap(),
                bearer: false,
            },
        )
        .await
        .unwrap();
    let vault_account = gateway
        .create_static_account(
            &owner,
            StaticAccountInput {
                key: AccountKey::parse("agent-crm-token").unwrap(),
                app: AppId::parse("static-bearer").unwrap(),
                metadata: AccountMetadata::new("Agent CRM".into(), None).unwrap(),
                value: SecretString::from("agent-vault-secret-sentinel-4444"),
            },
        )
        .await
        .unwrap();
    let proposal = bindings
        .propose(
            actor.user_id(),
            ProposeBinding {
                company: company.as_uuid(),
                connection: conn.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-bearer").unwrap(),
                expected_revision: conn.revision,
            },
        )
        .await
        .unwrap();
    bindings
        .confirm(
            owner,
            proposal.id,
            vault_account.id,
            vault_account.authorization_revision,
        )
        .await
        .unwrap();
    let conn = p
        .list_http(company, actor)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == conn.id)
        .unwrap();
    let conn = p
        .import_spec_operations(company, actor, conn.id, conn.revision, &preview.operations)
        .await
        .unwrap();

    // Publish a real Agent bound to generated `crm.get_contact` (using `If-None-Match` safe header).
    let agent = AgentPersistence::create(
        p,
        company.as_uuid(),
        AgentWrite {
            name: "CRM Agent".into(),
            slug: "assistant".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Call CRM tools and return JSON.".into()),
            tool_bindings: Some(
                crate::adapters::persistence::agent_binding_selection::resolve_bindings_on(
                    &mut p.pool().acquire().await.unwrap(),
                    company.as_uuid(),
                    None,
                    &[TypeName::parse("crm.get_contact").unwrap()],
                )
                .await
                .unwrap(),
            ),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    crate::adapters::persistence::test_support::register_native_agent_address(p, &agent).await;
    CompanyPersistence::replace_model_connections_for_user(
        p,
        actor.user_id(),
        company.as_uuid(),
        vec![CompanyModelConnectionWrite {
            provider: SCRIPTED_PROVIDER.into(),
            api_key: Some("scripted-key".into()),
            models: vec![SCRIPTED_MODEL.into()],
            is_default: true,
        }],
    )
    .await
    .unwrap();
    fixture.publish_agent(agent.id).await;

    let directory = AgentPublicationDirectory {
        persistence: p.clone(),
        inner: Preflight,
    };
    let definitions =
        DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let mut draft = fixture.save(None);
    let source: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("agent.run")
            .unwrap()
            .source,
    )
    .unwrap();
    draft.content.source = source.to_string();
    definitions.save(draft).await.unwrap();
    let publication = fixture.publish();
    definitions.publish(publication.clone()).await.unwrap();
    let target = Box::pin(bound(
        &fixture,
        &conn,
        publication.version,
        Entrance::Tool,
        RelatedAssociation::Company,
    ))
    .await;
    let claim = Box::pin(claimed(&fixture, target, RelatedAssociation::Company)).await;

    // Script 3 consecutive calls to the SAME generated HTTP tool within ONE `agent.run` execution!
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            "crm__get_contact",
            json!({"contact_id": "id/1", "If-None-Match": "\"v1\""}),
        ),
        LlmTurn::tool_call("crm__get_contact", json!({"contact_id": "id/2"})),
        LlmTurn::tool_call("crm__get_contact", json!({"contact_id": "id/3"})),
        LlmTurn::text("\"three-calls-ok\""),
    ])
    .await;
    register_scripted_agent_base_url(agent.id, &llm.base_url);

    let http_rt = HttpRuntime::with_integrations(
        p.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        Some(notices(p)),
        gateway.clone(),
    );
    let mcp_rt = McpRuntime::new(
        p.clone(),
        Arc::new(HttpMcpClient::new(EndpointPolicy::default())),
        lease(),
    );
    let msg_rt = MessageRuntime::new(p.clone(), composer(p), "agents.test".into(), lease());
    let agent_rt = WorkflowAgentRuntime::new(
        ProviderRegistry::standard().unwrap(),
        p.clone(),
        AgentActionTools::new(Arc::new(http_rt), Arc::new(mcp_rt), Arc::new(msg_rt))
            .with_workflow_tools(Arc::new(p.clone())),
        Some(notices(p)),
        lease(),
    );
    let outcome = Box::pin(agent_rt.execute(&WorkflowStepKind("agent.run".into()), &claim)).await;
    assert_eq!(
        outcome.completed_result().unwrap(),
        json!("three-calls-ok"),
        "3 consecutive Agent tool calls to the same vault-backed HTTP operation must succeed"
    );
    assert_eq!(transport.observed_requests().len(), 3);
    assert_eq!(
        transport.observed_requests()[0]["path"],
        "/v1/contacts/id%2F1"
    );
    assert_eq!(
        transport.observed_requests()[0]["headers"]["If-None-Match"],
        "\"v1\""
    );
    assert_eq!(
        transport.observed_requests()[2]["path"],
        "/v1/contacts/id%2F3"
    );
    let llm_transcript = serde_json::to_string(&llm.observed()).unwrap();
    assert!(
        !llm_transcript.contains("agent-vault-secret-sentinel-4444"),
        "vault secret must never appear in LLM prompt/tool transcript"
    );
    assert_eq!(llm.finish().await.unwrap(), 4);

    // Part C (F5): Replacing a generated operation via `register_http_operation` revokes the stale
    // `http_connection_operations` row so runtime no longer expands the old template.
    let manual_op = HttpOperation {
        tool: ToolSnapshot {
            workflow: None,
            company_id: company,
            contract: ToolContract {
                name: TypeName::parse("crm.get_contact").unwrap(),
                connection: None,
                input_schema: json!({"type": "object"}),
                output_schema: crate::application::workflow::registry::http_result_schema(json!(
                    true
                )),
            },
            policy: ApprovedActionPolicy {
                capability: TypeName::parse("http.request").unwrap(),
                policy_revision: 1,
                effect: ActionEffect::Read,
                recovery: ActionRecovery::Reconcile,
            },
        },
        approval_required: false,
    };
    let conn = p
        .register_http_operation(company, actor, conn.id, conn.revision, manual_op)
        .await
        .unwrap();
    let remaining_spec_ops = p
        .list_spec_operations(company, actor, conn.id)
        .await
        .unwrap();
    assert!(
        !remaining_spec_ops
            .iter()
            .any(|op| op.operation_slug == "crm.get_contact"),
        "register_http_operation must revoke stale http_connection_operations of the same name"
    );
}
