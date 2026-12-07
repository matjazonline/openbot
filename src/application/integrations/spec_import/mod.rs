//! Pure, bounded OpenAPI 3.x & GraphQL specification parser and tool operation compiler.
//!
//! Zero network access happens inside this module. Spec URL fetching lives in the adapter layer
//! (`src/adapters/integrations/spec_import.rs`) behind `guarded_http`.
pub mod graphql;
pub mod openapi;

use crate::{
    application::{
        integrations::{
            catalog::mcp_directory::validate_https_public_origin, destinations::HttpMethodPolicy,
        },
        services::tool_schema,
    },
    domain::integrations::{IntegrationError, IntegrationResult},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum accepted raw OpenAPI / GraphQL specification payload size (2 MiB).
pub const MAX_SPEC_IMPORT_BYTES: usize = 2 * 1024 * 1024;
/// Maximum `$ref` / nested input type resolution depth before rejecting recursion.
pub const MAX_SPEC_REF_DEPTH: usize = 12;
/// Maximum total `$ref` / nested type expansions per specification (defeats DAG billion-laughs).
pub const MAX_REF_EXPANSIONS: usize = 2_048;
/// Maximum total materialized JSON nodes across `$ref` resolution (defeats non-cyclic amplification).
pub const MAX_RESOLVED_NODES: usize = 16_384;
/// Maximum operations imported onto a single HTTP connection.
pub const MAX_SPEC_OPERATIONS_PER_CONNECTION: usize = 64;
/// Maximum operations parsed for preview from a single specification document.
pub const MAX_SPEC_PREVIEW_OPERATIONS: usize = 256;
/// Maximum length of a compiled operation slug.
pub const MAX_OPERATION_SLUG_LEN: usize = 64;
/// Maximum nesting depth permitted in YAML/JSON documents.
pub const MAX_SPEC_DOCUMENT_NESTING: usize = 64;

/// Supported specification formats for direct paste/upload or HTTPS URL fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecFormat {
    OpenApiJson,
    OpenApiYaml,
    GraphQlSdl,
    GraphQlIntrospectionJson,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphQlOperationKind {
    Query,
    Mutation,
}

/// Wire protocol metadata stored alongside a compiled operation so runtime execution can expand
/// typed parameters into a strict `HttpRequest` without duplicating HTTP dispatch logic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GeneratedOperationProtocol {
    Rest {
        method: HttpMethodPolicy,
        path_template: String,
        #[serde(default)]
        path_params: Vec<String>,
        #[serde(default)]
        query_params: Vec<String>,
        #[serde(default)]
        header_params: Vec<String>,
        #[serde(default)]
        has_body: bool,
    },
    GraphQl {
        endpoint_path: String,
        operation_kind: GraphQlOperationKind,
        field_name: String,
        document: String,
        #[serde(default)]
        variable_names: Vec<String>,
    },
}

/// Deterministic, validated operation record compiled from an OpenAPI 3.x or GraphQL spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratedConnectionOperation {
    pub operation_slug: String,
    pub display_name: String,
    pub description: String,
    pub method: HttpMethodPolicy,
    pub path_template: String,
    pub protocol: GeneratedOperationProtocol,
    pub input_schema: Value,
    pub output_schema: Value,
    pub read_only: bool,
    pub requires_approval: bool,
}

/// Preview result produced by parsing a specification against an admin-approved connection origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParsedSpecPreview {
    pub format: SpecFormat,
    pub pinned_origin: String,
    pub title: Option<String>,
    pub version: Option<String>,
    pub operations: Vec<GeneratedConnectionOperation>,
    pub truncated_preview: bool,
}

/// Canonical HTTP request payload compiled from a `GeneratedConnectionOperation` and validated
/// typed caller arguments, matching `workflow::http::HttpRequest`'s exact JSON contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompiledHttpRequest {
    pub method: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

/// Parses an OpenAPI 3.0/3.1 (JSON or YAML) or GraphQL (SDL or Introspection JSON) specification
/// against an admin-approved HTTPS origin. Zero network access is performed.
pub fn parse_spec(
    raw: &[u8],
    format_hint: Option<SpecFormat>,
    approved_origin: &str,
    default_graphql_path: Option<&str>,
) -> IntegrationResult<ParsedSpecPreview> {
    if raw.is_empty() || raw.len() > MAX_SPEC_IMPORT_BYTES {
        return Err(IntegrationError::Limit);
    }
    let text = std::str::from_utf8(raw).map_err(|_| IntegrationError::Invalid)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(IntegrationError::Invalid);
    }
    let format = match format_hint {
        Some(f) => f,
        None => detect_spec_format(trimmed)?,
    };
    match format {
        SpecFormat::OpenApiJson => openapi::parse_openapi_json(trimmed, approved_origin),
        SpecFormat::OpenApiYaml => openapi::parse_openapi_yaml(trimmed, approved_origin),
        SpecFormat::GraphQlIntrospectionJson => {
            graphql::parse_graphql_introspection(trimmed, approved_origin, default_graphql_path)
        }
        SpecFormat::GraphQlSdl => {
            graphql::parse_graphql_sdl(trimmed, approved_origin, default_graphql_path)
        }
    }
}

/// Validates and caps a selection of operations for import onto a single HTTP connection.
pub fn validate_operation_selection(
    operations: &[GeneratedConnectionOperation],
) -> IntegrationResult<()> {
    if operations.is_empty() || operations.len() > MAX_SPEC_OPERATIONS_PER_CONNECTION {
        return Err(IntegrationError::Limit);
    }
    let mut seen = BTreeSet::new();
    for op in operations {
        op.validate()?;
        if !seen.insert(op.operation_slug.as_str()) {
            return Err(IntegrationError::Invalid);
        }
    }
    Ok(())
}

fn detect_spec_format(trimmed: &str) -> IntegrationResult<SpecFormat> {
    if trimmed.starts_with('{') {
        let parsed: Value = serde_json::from_str(trimmed).map_err(|_| IntegrationError::Invalid)?;
        if parsed.get("openapi").is_some() {
            return Ok(SpecFormat::OpenApiJson);
        }
        if parsed.get("__schema").is_some()
            || parsed.get("data").and_then(|d| d.get("__schema")).is_some()
        {
            return Ok(SpecFormat::GraphQlIntrospectionJson);
        }
        return Err(IntegrationError::Invalid);
    }
    if trimmed.lines().any(|line| {
        let l = line.trim_start();
        l.starts_with("openapi:") || l.starts_with("\"openapi\":") || l.starts_with("'openapi':")
    }) {
        return Ok(SpecFormat::OpenApiYaml);
    }
    if trimmed.contains("type Query")
        || trimmed.contains("type Mutation")
        || trimmed.contains("schema {")
        || trimmed.contains("schema{")
    {
        return Ok(SpecFormat::GraphQlSdl);
    }
    Err(IntegrationError::Invalid)
}

impl GeneratedConnectionOperation {
    /// Validates every structural, schema, path-safety, and policy invariant of a compiled
    /// operation before storage or execution.
    pub fn validate(&self) -> IntegrationResult<()> {
        validate_operation_slug(&self.operation_slug)?;
        if self.display_name.trim().is_empty() || self.display_name.len() > 160 {
            return Err(IntegrationError::Invalid);
        }
        if self.description.len() > 2_048 {
            return Err(IntegrationError::Invalid);
        }
        validate_path_template(&self.path_template)?;
        tool_schema::compile(&self.input_schema).map_err(|_| IntegrationError::Invalid)?;
        tool_schema::compile(&self.output_schema).map_err(|_| IntegrationError::Invalid)?;
        match &self.protocol {
            GeneratedOperationProtocol::Rest {
                method,
                path_template,
                path_params,
                query_params,
                header_params,
                ..
            } => {
                if *method != self.method || path_template != &self.path_template {
                    return Err(IntegrationError::Invalid);
                }
                let expected_read_only =
                    matches!(method, HttpMethodPolicy::Get | HttpMethodPolicy::Head);
                if self.read_only != expected_read_only {
                    return Err(IntegrationError::Invalid);
                }
                let template_vars = extract_template_params(path_template)?;
                let mut seen_path = BTreeSet::new();
                for name in path_params {
                    validate_param_name(name)?;
                    if !seen_path.insert(name.as_str()) {
                        return Err(IntegrationError::Invalid);
                    }
                }
                if template_vars.len() != seen_path.len()
                    || !template_vars.iter().all(|v| seen_path.contains(v.as_str()))
                {
                    return Err(IntegrationError::Invalid);
                }
                for name in query_params {
                    validate_param_name(name)?;
                }
                for name in header_params {
                    validate_header_param_name(name)?;
                }
            }
            GeneratedOperationProtocol::GraphQl {
                endpoint_path,
                operation_kind,
                field_name,
                document,
                variable_names,
            } => {
                if self.method != HttpMethodPolicy::Post || endpoint_path != &self.path_template {
                    return Err(IntegrationError::Invalid);
                }
                let expected_read_only = *operation_kind == GraphQlOperationKind::Query;
                if self.read_only != expected_read_only {
                    return Err(IntegrationError::Invalid);
                }
                if !is_graphql_ident(field_name)
                    || document.trim().is_empty()
                    || document.len() > 16_384
                {
                    return Err(IntegrationError::Invalid);
                }
                for var in variable_names {
                    if !is_graphql_ident(var) {
                        return Err(IntegrationError::Invalid);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Validates and pins an imported specification's server URL against the company admin's approved
/// `http_connections.origin`. Returns `(pinned_origin, optional_base_path)`.
pub fn verify_spec_origin_pinned(
    approved_origin: &str,
    declared_server_url: Option<&str>,
) -> IntegrationResult<(String, String)> {
    let approved_parsed =
        url::Url::parse(approved_origin.trim()).map_err(|_| IntegrationError::Invalid)?;
    if approved_parsed.scheme() != "https"
        || !approved_parsed.username().is_empty()
        || approved_parsed.password().is_some()
        || approved_parsed.path() != "/"
        || approved_parsed.query().is_some()
        || approved_parsed.fragment().is_some()
    {
        return Err(IntegrationError::Invalid);
    }
    let pinned_origin = validate_https_public_origin(approved_origin)?
        .as_str()
        .trim_end_matches('/')
        .to_owned();
    let Some(server_raw) = declared_server_url else {
        return Ok((pinned_origin, String::new()));
    };
    let trimmed = server_raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2_048 {
        return Err(IntegrationError::Invalid);
    }
    if trimmed.starts_with('/') {
        // Relative server URL (e.g. `/v1`): pinned to approved_origin, validate safe base path.
        let base_path = normalize_base_path(trimmed)?;
        return Ok((pinned_origin, base_path));
    }
    if trimmed.contains('{') || trimmed.contains('}') {
        // Refuse templated server origins that could shift host/port dynamically.
        return Err(IntegrationError::Denied);
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| IntegrationError::Invalid)?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(IntegrationError::Denied);
    }
    let server_origin = validate_https_public_origin(&parsed.origin().ascii_serialization())?
        .as_str()
        .trim_end_matches('/')
        .to_owned();
    if server_origin != pinned_origin {
        return Err(IntegrationError::Denied);
    }
    let base_path = normalize_base_path(parsed.path())?;
    Ok((pinned_origin, base_path))
}

fn normalize_base_path(raw: &str) -> IntegrationResult<String> {
    if raw.is_empty() || raw == "/" {
        return Ok(String::new());
    }
    validate_path_template(raw)?;
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        Ok(String::new())
    } else {
        Ok(trimmed.to_owned())
    }
}

/// Joins a validated server base path and operation path template, enforcing zero traversal or
/// origin-escape constructs.
pub fn join_and_validate_path(base_path: &str, op_path: &str) -> IntegrationResult<String> {
    if !op_path.starts_with('/') {
        return Err(IntegrationError::Invalid);
    }
    validate_path_template(op_path)?;
    let combined = if base_path.is_empty() {
        op_path.to_owned()
    } else if op_path == "/" {
        base_path.to_owned()
    } else {
        format!("{base_path}{op_path}")
    };
    validate_path_template(&combined)?;
    Ok(combined)
}

/// Validates an operation path template (e.g., `/v1/contacts/{contact_id}`), rejecting relative
/// path escapes, scheme injection, userinfo `@`, query/fragment smuggling, and control chars.
pub fn validate_path_template(path: &str) -> IntegrationResult<()> {
    if path.is_empty()
        || path.len() > 1_024
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.contains("://")
        || path.contains('@')
        || path.contains('\\')
        || path.contains('?')
        || path.contains('#')
        || path.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(IntegrationError::Invalid);
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return Err(IntegrationError::Invalid);
    }
    for segment in path.split('/').skip(1) {
        if segment == "." || segment == ".." {
            return Err(IntegrationError::Invalid);
        }
    }
    extract_template_params(path)?;
    Ok(())
}

/// Extracts `{param}` template variables from a path template, rejecting unbalanced or nested braces.
pub fn extract_template_params(path: &str) -> IntegrationResult<Vec<String>> {
    let mut params = Vec::new();
    let mut chars = path.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                let mut name = String::new();
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    if inner == '{' || inner == '/' {
                        return Err(IntegrationError::Invalid);
                    }
                    name.push(inner);
                }
                if !closed {
                    return Err(IntegrationError::Invalid);
                }
                validate_param_name(&name)?;
                params.push(name);
            }
            '}' => return Err(IntegrationError::Invalid),
            _ => {}
        }
    }
    Ok(params)
}

/// Validates caller `arguments` against `operation.input_schema`, expands path/query parameters
/// with strict RFC 3986 percent-encoding (or builds a GraphQL `{query, variables}` POST body),
/// and returns a canonical `CompiledHttpRequest`.
pub fn compile_operation_request(
    operation: &GeneratedConnectionOperation,
    arguments: &Value,
) -> IntegrationResult<CompiledHttpRequest> {
    operation.validate()?;
    let validator =
        tool_schema::compile(&operation.input_schema).map_err(|_| IntegrationError::Invalid)?;
    if !validator.is_valid(arguments) {
        return Err(IntegrationError::Invalid);
    }
    let args_obj = arguments.as_object().ok_or(IntegrationError::Invalid)?;
    match &operation.protocol {
        GeneratedOperationProtocol::Rest {
            method,
            path_template,
            path_params,
            query_params,
            header_params,
            has_body,
        } => {
            let mut expanded_path = String::with_capacity(path_template.len() + 64);
            let mut chars = path_template.chars();
            while let Some(ch) = chars.next() {
                if ch == '{' {
                    let mut name = String::new();
                    for inner in chars.by_ref() {
                        if inner == '}' {
                            break;
                        }
                        name.push(inner);
                    }
                    if !path_params.iter().any(|p| p == &name) {
                        return Err(IntegrationError::Invalid);
                    }
                    let raw_val = args_obj.get(&name).ok_or(IntegrationError::Invalid)?;
                    let scalar = scalar_to_string(raw_val)?;
                    if scalar.is_empty() || scalar == "." || scalar == ".." {
                        return Err(IntegrationError::Invalid);
                    }
                    expanded_path.push_str(&strict_percent_encode(&scalar));
                } else {
                    expanded_path.push(ch);
                }
            }
            // Re-validate final path before appending query string.
            validate_final_path_prefix(&expanded_path)?;
            let mut query_pairs = Vec::new();
            for qname in query_params {
                if let Some(val) = args_obj.get(qname)
                    && !val.is_null()
                {
                    match val {
                        Value::Array(items) => {
                            for item in items {
                                query_pairs.push((qname.as_str(), scalar_to_string(item)?));
                            }
                        }
                        _ => {
                            query_pairs.push((qname.as_str(), scalar_to_string(val)?));
                        }
                    }
                }
            }
            if !query_pairs.is_empty() {
                expanded_path.push('?');
                for (idx, (k, v)) in query_pairs.iter().enumerate() {
                    if idx > 0 {
                        expanded_path.push('&');
                    }
                    expanded_path.push_str(&strict_percent_encode(k));
                    expanded_path.push('=');
                    expanded_path.push_str(&strict_percent_encode(v));
                }
            }
            let mut headers = BTreeMap::new();
            for hname in header_params {
                validate_header_param_name(hname)?;
                if let Some(val) = args_obj.get(hname)
                    && !val.is_null()
                {
                    let hval = scalar_to_string(val)?;
                    if hval.len() > 1_024 || hval.chars().any(|c| c.is_control()) {
                        return Err(IntegrationError::Invalid);
                    }
                    headers.insert(hname.clone(), hval);
                }
            }
            let body = if *has_body {
                args_obj.get("body").cloned()
            } else {
                None
            };
            Ok(CompiledHttpRequest {
                method: method.as_str().to_owned(),
                path: expanded_path,
                headers,
                body,
            })
        }
        GeneratedOperationProtocol::GraphQl {
            endpoint_path,
            document,
            variable_names,
            ..
        } => {
            validate_final_path_prefix(endpoint_path)?;
            let mut variables = Map::new();
            for var in variable_names {
                if let Some(val) = args_obj.get(var) {
                    variables.insert(var.clone(), val.clone());
                }
            }
            Ok(CompiledHttpRequest {
                method: "POST".to_owned(),
                path: endpoint_path.clone(),
                headers: BTreeMap::new(),
                body: Some(json!({
                    "query": document,
                    "variables": Value::Object(variables),
                })),
            })
        }
    }
}

fn validate_final_path_prefix(path: &str) -> IntegrationResult<()> {
    if path.is_empty()
        || path.len() > 2_048
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.contains("://")
        || path.contains('@')
        || path.contains('\\')
        || path.contains('?')
        || path.contains('#')
        || path.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(IntegrationError::Invalid);
    }
    for seg in path.split('/').skip(1) {
        if seg == "." || seg == ".." {
            return Err(IntegrationError::Invalid);
        }
    }
    Ok(())
}

fn scalar_to_string(value: &Value) -> IntegrationResult<String> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(if *b { "true" } else { "false" }.to_owned()),
        _ => Err(IntegrationError::Invalid),
    }
}

/// Strict RFC 3986 unreserved-only percent-encoding (encodes `/`, `?`, `#`, `%`, `@`, spaces, etc.).
pub fn strict_percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + 16);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

/// Normalizes an `operationId` or fallback name into a valid `TypeName`-compatible slug.
pub fn normalize_operation_slug(raw: &str) -> IntegrationResult<String> {
    let mut slug = String::with_capacity(raw.len().min(MAX_OPERATION_SLUG_LEN));
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower);
            prev_sep = false;
        } else if matches!(lower, '.' | '_' | '-' | '/' | ' ') && !slug.is_empty() && !prev_sep {
            let mapped = if lower == '.' { '.' } else { '_' };
            slug.push(mapped);
            prev_sep = true;
        }
        if slug.len() >= MAX_OPERATION_SLUG_LEN {
            break;
        }
    }
    let slug = slug.trim_matches(['.', '_', '-']).to_owned();
    let slug = if slug.starts_with(|c: char| c.is_ascii_digit()) {
        format!("op_{slug}")
    } else {
        slug
    };
    let slug: String = slug.chars().take(MAX_OPERATION_SLUG_LEN).collect();
    let slug = slug.trim_end_matches(['.', '_', '-']).to_owned();
    validate_operation_slug(&slug)?;
    Ok(slug)
}

pub fn validate_operation_slug(slug: &str) -> IntegrationResult<()> {
    if slug.is_empty()
        || slug.len() > MAX_OPERATION_SLUG_LEN
        || !slug.starts_with(|c: char| c.is_ascii_lowercase())
        || slug.ends_with(['.', '-', '_'])
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        || slug.contains("..")
    {
        return Err(IntegrationError::Invalid);
    }
    if slug.starts_with("message.")
        || matches!(
            slug,
            "list_company_agents" | "create_agent" | "http.request" | "tool.call"
        )
    {
        return Err(IntegrationError::Denied);
    }
    Ok(())
}

pub fn validate_param_name(name: &str) -> IntegrationResult<()> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(IntegrationError::Invalid);
    }
    Ok(())
}

/// Guarantees bounded, terminating deduplication of operation slugs even when two colliding
/// slugs are already at `MAX_OPERATION_SLUG_LEN` (64 chars).
pub(crate) fn disambiguate_slug(
    base: &str,
    used: &mut BTreeSet<String>,
) -> IntegrationResult<String> {
    if used.insert(base.to_owned()) {
        return Ok(base.to_owned());
    }
    for suffix in 2..=1_024usize {
        let tag = format!("_{suffix}");
        let max_prefix = MAX_OPERATION_SLUG_LEN.saturating_sub(tag.len());
        let prefix: String = base
            .chars()
            .take(max_prefix)
            .collect::<String>()
            .trim_end_matches(['.', '_', '-'])
            .to_owned();
        let candidate = normalize_operation_slug(&format!("{prefix}{tag}"))?;
        if used.insert(candidate.clone()) {
            return Ok(candidate);
        }
    }
    Err(IntegrationError::Limit)
}

/// Allowlist aligned with `workflow::http::safe_request_header` so every header parameter exposed
/// by a compiled operation is accepted at runtime by `HttpRequest::validate` and `OperationArguments`.
pub fn validate_header_param_name(name: &str) -> IntegrationResult<()> {
    validate_param_name(name)?;
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "accept" | "content-type" | "if-match" | "if-none-match"
    ) {
        Ok(())
    } else {
        Err(IntegrationError::Denied)
    }
}

pub(crate) fn is_graphql_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= 64
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
