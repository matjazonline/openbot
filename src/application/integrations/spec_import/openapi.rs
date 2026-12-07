//! Bounded OpenAPI 3.0 / 3.1 (YAML & JSON) specification parser and deterministic operation
//! compiler.
use super::{
    GeneratedConnectionOperation, GeneratedOperationProtocol, MAX_REF_EXPANSIONS,
    MAX_RESOLVED_NODES, MAX_SPEC_DOCUMENT_NESTING, MAX_SPEC_IMPORT_BYTES,
    MAX_SPEC_PREVIEW_OPERATIONS, MAX_SPEC_REF_DEPTH, ParsedSpecPreview, SpecFormat,
    disambiguate_slug, extract_template_params, join_and_validate_path, normalize_operation_slug,
    validate_header_param_name, validate_param_name, verify_spec_origin_pinned,
};
use crate::{
    application::{integrations::destinations::HttpMethodPolicy, services::tool_schema},
    domain::integrations::{IntegrationError, IntegrationResult},
};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::mem::MaybeUninit;
use unsafe_libyaml as unsafe_yaml;

pub fn parse_openapi_json(
    raw: &str,
    approved_origin: &str,
) -> IntegrationResult<ParsedSpecPreview> {
    if raw.len() > MAX_SPEC_IMPORT_BYTES {
        return Err(IntegrationError::Limit);
    }
    let root: Value = serde_json::from_str(raw).map_err(|_| IntegrationError::Invalid)?;
    check_json_depth(&root, 0)?;
    compile_openapi_root(&root, SpecFormat::OpenApiJson, approved_origin)
}

pub fn parse_openapi_yaml(
    raw: &str,
    approved_origin: &str,
) -> IntegrationResult<ParsedSpecPreview> {
    if raw.len() > MAX_SPEC_IMPORT_BYTES {
        return Err(IntegrationError::Limit);
    }
    scan_yaml_no_bombs(raw.as_bytes())?;
    let root: Value = serde_yaml::from_str(raw).map_err(|_| IntegrationError::Invalid)?;
    check_json_depth(&root, 0)?;
    compile_openapi_root(&root, SpecFormat::OpenApiYaml, approved_origin)
}

fn check_json_depth(value: &Value, depth: usize) -> IntegrationResult<()> {
    if depth > MAX_SPEC_DOCUMENT_NESTING {
        return Err(IntegrationError::Limit);
    }
    match value {
        Value::Array(items) => {
            for item in items {
                check_json_depth(item, depth + 1)?;
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                check_json_depth(v, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Iterative libyaml event pre-scan rejecting YAML aliases, anchors, explicit tags, multiple
/// documents, and excessive nesting before `serde_yaml` ever constructs a `Value`.
fn scan_yaml_no_bombs(input: &[u8]) -> IntegrationResult<()> {
    struct Parser {
        sys: Box<MaybeUninit<unsafe_yaml::yaml_parser_t>>,
    }
    impl Parser {
        fn new(input: &[u8]) -> Self {
            let mut sys = Box::new(MaybeUninit::<unsafe_yaml::yaml_parser_t>::uninit());
            unsafe {
                let p = sys.as_mut_ptr();
                if unsafe_yaml::yaml_parser_initialize(p).fail {
                    panic!("libyaml parser allocation failed");
                }
                unsafe_yaml::yaml_parser_set_encoding(p, unsafe_yaml::YAML_UTF8_ENCODING);
                unsafe_yaml::yaml_parser_set_input_string(p, input.as_ptr(), input.len() as u64);
            }
            Self { sys }
        }
        fn ptr(&mut self) -> *mut unsafe_yaml::yaml_parser_t {
            self.sys.as_mut_ptr()
        }
    }
    impl Drop for Parser {
        fn drop(&mut self) {
            unsafe { unsafe_yaml::yaml_parser_delete(self.ptr()) }
        }
    }

    let mut parser = Parser::new(input);
    let mut depth: usize = 0;
    let mut documents: usize = 0;
    loop {
        let mut event = MaybeUninit::<unsafe_yaml::yaml_event_t>::uninit();
        let (kind, has_anchor, has_tag) = unsafe {
            if unsafe_yaml::yaml_parser_parse(parser.ptr(), event.as_mut_ptr()).fail {
                return Err(IntegrationError::Invalid);
            }
            let ev = event.assume_init_mut();
            let kind = ev.type_;
            let (has_anchor, has_tag) = match kind {
                unsafe_yaml::YAML_SCALAR_EVENT => (
                    !ev.data.scalar.anchor.is_null(),
                    !ev.data.scalar.tag.is_null(),
                ),
                unsafe_yaml::YAML_SEQUENCE_START_EVENT => (
                    !ev.data.sequence_start.anchor.is_null(),
                    !ev.data.sequence_start.tag.is_null(),
                ),
                unsafe_yaml::YAML_MAPPING_START_EVENT => (
                    !ev.data.mapping_start.anchor.is_null(),
                    !ev.data.mapping_start.tag.is_null(),
                ),
                _ => (false, false),
            };
            unsafe_yaml::yaml_event_delete(ev);
            (kind, has_anchor, has_tag)
        };
        if has_anchor || has_tag || kind == unsafe_yaml::YAML_ALIAS_EVENT {
            return Err(IntegrationError::Limit);
        }
        match kind {
            unsafe_yaml::YAML_STREAM_END_EVENT => return Ok(()),
            unsafe_yaml::YAML_DOCUMENT_START_EVENT => {
                documents += 1;
                if documents > 1 {
                    return Err(IntegrationError::Invalid);
                }
            }
            unsafe_yaml::YAML_SEQUENCE_START_EVENT | unsafe_yaml::YAML_MAPPING_START_EVENT => {
                depth += 1;
                if depth > MAX_SPEC_DOCUMENT_NESTING {
                    return Err(IntegrationError::Limit);
                }
            }
            unsafe_yaml::YAML_SEQUENCE_END_EVENT | unsafe_yaml::YAML_MAPPING_END_EVENT => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
}

struct RefResolver<'a> {
    root: &'a Value,
    expansions: usize,
    nodes: usize,
}

impl<'a> RefResolver<'a> {
    fn new(root: &'a Value) -> Self {
        Self {
            root,
            expansions: 0,
            nodes: 0,
        }
    }

    /// Resolves only top-level `$ref` chains (used for `PathItem` so unused `examples`/error
    /// responses inside a `PathItem` are not eagerly materialized).
    fn resolve_shallow_ref(&mut self, value: &'a Value) -> IntegrationResult<&'a Value> {
        let mut current = value;
        let mut stack = Vec::new();
        for _ in 0..=MAX_SPEC_REF_DEPTH {
            let Some(ref_str) = current
                .as_object()
                .and_then(|map| map.get("$ref"))
                .and_then(Value::as_str)
            else {
                return Ok(current);
            };
            if !ref_str.starts_with("#/") {
                return Err(IntegrationError::Denied);
            }
            if stack.iter().any(|seen: &String| seen == ref_str) {
                return Err(IntegrationError::Limit);
            }
            self.expansions += 1;
            if self.expansions > MAX_REF_EXPANSIONS {
                return Err(IntegrationError::Limit);
            }
            stack.push(ref_str.to_owned());
            current =
                lookup_json_pointer(self.root, &ref_str[1..]).ok_or(IntegrationError::Invalid)?;
        }
        Err(IntegrationError::Limit)
    }

    fn resolve_value(&mut self, value: &Value) -> IntegrationResult<Value> {
        let mut stack = Vec::new();
        self.resolve_inner(value, 0, 0, &mut stack)
    }

    fn resolve_inner(
        &mut self,
        value: &Value,
        ref_depth: usize,
        node_depth: usize,
        stack: &mut Vec<String>,
    ) -> IntegrationResult<Value> {
        if ref_depth > MAX_SPEC_REF_DEPTH || node_depth > MAX_SPEC_DOCUMENT_NESTING {
            return Err(IntegrationError::Limit);
        }
        self.nodes += 1;
        if self.nodes > MAX_RESOLVED_NODES {
            return Err(IntegrationError::Limit);
        }
        match value {
            Value::Object(map) => {
                if let Some(ref_val) = map.get("$ref") {
                    let ref_str = ref_val.as_str().ok_or(IntegrationError::Invalid)?;
                    if !ref_str.starts_with("#/") {
                        // Reject external/file/HTTP `$ref` unconditionally.
                        return Err(IntegrationError::Denied);
                    }
                    if stack.iter().any(|seen| seen == ref_str) {
                        return Err(IntegrationError::Limit);
                    }
                    self.expansions += 1;
                    if self.expansions > MAX_REF_EXPANSIONS {
                        return Err(IntegrationError::Limit);
                    }
                    let target = lookup_json_pointer(self.root, &ref_str[1..])
                        .ok_or(IntegrationError::Invalid)?;
                    stack.push(ref_str.to_owned());
                    let resolved = self.resolve_inner(target, ref_depth + 1, node_depth + 1, stack);
                    stack.pop();
                    return resolved;
                }
                let mut out = Map::with_capacity(map.len());
                for (k, v) in map {
                    out.insert(
                        k.clone(),
                        self.resolve_inner(v, ref_depth, node_depth + 1, stack)?,
                    );
                }
                Ok(Value::Object(out))
            }
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.resolve_inner(item, ref_depth, node_depth + 1, stack)?);
                }
                Ok(Value::Array(out))
            }
            other => Ok(other.clone()),
        }
    }
}

fn lookup_json_pointer<'a>(root: &'a Value, pointer: &str) -> Option<&'a Value> {
    if !pointer.starts_with('/') {
        return None;
    }
    let mut current = root;
    for raw_token in pointer[1..].split('/') {
        let token = raw_token.replace("~1", "/").replace("~0", "~");
        match current {
            Value::Object(map) => current = map.get(&token)?,
            Value::Array(arr) => {
                let idx: usize = token.parse().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

fn compile_openapi_root(
    root: &Value,
    format: SpecFormat,
    approved_origin: &str,
) -> IntegrationResult<ParsedSpecPreview> {
    let obj = root.as_object().ok_or(IntegrationError::Invalid)?;
    let version_str = obj
        .get("openapi")
        .and_then(Value::as_str)
        .ok_or(IntegrationError::Invalid)?;
    if !(version_str.starts_with("3.0.") || version_str.starts_with("3.1.")) {
        return Err(IntegrationError::Invalid);
    }

    let info = obj.get("info").and_then(Value::as_object);
    let title = info
        .and_then(|i| i.get("title"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let version = info
        .and_then(|i| i.get("version"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    // Pin declared server(s) to the company's approved origin.
    let mut pinned_origin = None;
    let mut base_path = String::new();
    if let Some(servers) = obj.get("servers").and_then(Value::as_array)
        && !servers.is_empty()
    {
        for (idx, server) in servers.iter().enumerate() {
            let server_url = server
                .as_object()
                .and_then(|s| s.get("url"))
                .and_then(Value::as_str)
                .ok_or(IntegrationError::Invalid)?;
            let (origin, path) = verify_spec_origin_pinned(approved_origin, Some(server_url))?;
            if idx == 0 {
                pinned_origin = Some(origin);
                base_path = path;
            }
        }
    }
    let pinned_origin = match pinned_origin {
        Some(origin) => origin,
        None => verify_spec_origin_pinned(approved_origin, None)?.0,
    };

    let paths = obj
        .get("paths")
        .and_then(Value::as_object)
        .ok_or(IntegrationError::Invalid)?;
    if paths.is_empty() {
        return Err(IntegrationError::Invalid);
    }

    let mut resolver = RefResolver::new(root);
    let mut operations = Vec::new();
    let mut used_slugs = BTreeSet::new();
    let mut truncated_preview = false;

    const METHODS: &[(&str, HttpMethodPolicy)] = &[
        ("get", HttpMethodPolicy::Get),
        ("head", HttpMethodPolicy::Head),
        ("post", HttpMethodPolicy::Post),
        ("put", HttpMethodPolicy::Put),
        ("patch", HttpMethodPolicy::Patch),
        ("delete", HttpMethodPolicy::Delete),
    ];

    for (raw_path, path_item_val) in paths {
        let resolved_path_item = resolver.resolve_shallow_ref(path_item_val)?;
        let Some(path_item) = resolved_path_item.as_object() else {
            return Err(IntegrationError::Invalid);
        };
        // Reject PathItem-level server overrides that escape the approved origin.
        if let Some(path_servers) = path_item.get("servers").and_then(Value::as_array) {
            for server in path_servers {
                let server_url = server
                    .as_object()
                    .and_then(|s| s.get("url"))
                    .and_then(Value::as_str)
                    .ok_or(IntegrationError::Invalid)?;
                verify_spec_origin_pinned(approved_origin, Some(server_url))?;
            }
        }
        let full_path = join_and_validate_path(&base_path, raw_path)?;
        let shared_params = path_item
            .get("parameters")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        for &(method_key, method_policy) in METHODS {
            let Some(op_val) = path_item.get(method_key) else {
                continue;
            };
            if operations.len() >= MAX_SPEC_PREVIEW_OPERATIONS {
                truncated_preview = true;
                break;
            }
            let op_obj = op_val.as_object().ok_or(IntegrationError::Invalid)?;

            // Reject operation-level server overrides that escape the approved origin.
            if let Some(op_servers) = op_obj.get("servers").and_then(Value::as_array) {
                for server in op_servers {
                    let server_url = server
                        .as_object()
                        .and_then(|s| s.get("url"))
                        .and_then(Value::as_str)
                        .ok_or(IntegrationError::Invalid)?;
                    verify_spec_origin_pinned(approved_origin, Some(server_url))?;
                }
            }

            let raw_id = op_obj
                .get("operationId")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{method_key}_{full_path}"));
            let base_slug = normalize_operation_slug(&raw_id)?;
            let slug = disambiguate_slug(&base_slug, &mut used_slugs)?;

            let display_name = op_obj
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(160).collect())
                .unwrap_or_else(|| slug.clone());
            let description = op_obj
                .get("description")
                .or_else(|| op_obj.get("summary"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .chars()
                .take(2_048)
                .collect::<String>();

            let mut all_params = shared_params.clone();
            if let Some(op_params) = op_obj.get("parameters").and_then(Value::as_array) {
                all_params.extend(op_params.iter().cloned());
            }

            let mut properties = Map::new();
            let mut required = BTreeSet::new();
            let mut path_params = Vec::new();
            let mut query_params = Vec::new();
            let mut header_params = Vec::new();

            for param_val in &all_params {
                let resolved_param = resolver.resolve_value(param_val)?;
                let param = resolved_param
                    .as_object()
                    .ok_or(IntegrationError::Invalid)?;
                let location = param
                    .get("in")
                    .and_then(Value::as_str)
                    .ok_or(IntegrationError::Invalid)?;
                let name = param
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or(IntegrationError::Invalid)?;
                let schema = match param.get("schema") {
                    Some(raw_schema) => sanitize_schema(&resolver.resolve_value(raw_schema)?),
                    None => json!({"type": "string"}),
                };
                let is_required = param
                    .get("required")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match location {
                    "path" => {
                        validate_param_name(name)?;
                        if properties.contains_key(name) {
                            return Err(IntegrationError::Invalid);
                        }
                        path_params.push(name.to_owned());
                        properties.insert(name.to_owned(), schema);
                        required.insert(name.to_owned());
                    }
                    "query" => {
                        validate_param_name(name)?;
                        if properties.contains_key(name) {
                            return Err(IntegrationError::Invalid);
                        }
                        query_params.push(name.to_owned());
                        properties.insert(name.to_owned(), schema);
                        if is_required {
                            required.insert(name.to_owned());
                        }
                    }
                    "header" => {
                        if validate_header_param_name(name).is_err() {
                            // Only allowlisted safe headers (`Accept`, `Content-Type`, `If-Match`,
                            // `If-None-Match`) may be exposed; auth and custom headers are excluded.
                            continue;
                        }
                        if properties.contains_key(name) {
                            return Err(IntegrationError::Invalid);
                        }
                        header_params.push(name.to_owned());
                        properties.insert(name.to_owned(), schema);
                        if is_required {
                            required.insert(name.to_owned());
                        }
                    }
                    "cookie" => {
                        // Never allow cookie parameter smuggling from specs.
                        continue;
                    }
                    _ => return Err(IntegrationError::Invalid),
                }
            }

            // Ensure every `{param}` in the path template is declared in `path_params` & `input_schema`.
            for template_var in extract_template_params(&full_path)? {
                if !path_params.iter().any(|p| p == &template_var) {
                    path_params.push(template_var.clone());
                }
                properties
                    .entry(template_var.clone())
                    .or_insert_with(|| json!({"type": "string"}));
                required.insert(template_var);
            }

            let mut has_body = false;
            if let Some(req_body_val) = op_obj.get("requestBody") {
                let resolved_body = resolver.resolve_value(req_body_val)?;
                if let Some(body_obj) = resolved_body.as_object()
                    && let Some(json_schema) = body_obj
                        .get("content")
                        .and_then(Value::as_object)
                        .and_then(|content| {
                            content
                                .get("application/json")
                                .or_else(|| content.get("application/merge-patch+json"))
                                .or_else(|| content.get("*/*"))
                        })
                        .and_then(Value::as_object)
                        .and_then(|media| media.get("schema"))
                {
                    let body_schema = sanitize_schema(&resolver.resolve_value(json_schema)?);
                    if properties.contains_key("body") {
                        return Err(IntegrationError::Invalid);
                    }
                    properties.insert("body".to_owned(), body_schema);
                    has_body = true;
                    if body_obj
                        .get("required")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        required.insert("body".to_owned());
                    }
                }
            }

            let mut input_schema_obj = Map::new();
            input_schema_obj.insert("type".to_owned(), json!("object"));
            input_schema_obj.insert("properties".to_owned(), Value::Object(properties));
            if !required.is_empty() {
                input_schema_obj.insert(
                    "required".to_owned(),
                    Value::Array(required.into_iter().map(Value::String).collect()),
                );
            }
            input_schema_obj.insert("additionalProperties".to_owned(), json!(false));
            let input_schema = Value::Object(input_schema_obj);
            tool_schema::compile(&input_schema).map_err(|_| IntegrationError::Invalid)?;

            let output_schema = extract_success_response_schema(op_obj, &mut resolver)?;
            tool_schema::compile(&output_schema).map_err(|_| IntegrationError::Invalid)?;

            let read_only = matches!(
                method_policy,
                HttpMethodPolicy::Get | HttpMethodPolicy::Head
            );
            let op = GeneratedConnectionOperation {
                operation_slug: slug,
                display_name,
                description,
                method: method_policy,
                path_template: full_path.clone(),
                protocol: GeneratedOperationProtocol::Rest {
                    method: method_policy,
                    path_template: full_path.clone(),
                    path_params,
                    query_params,
                    header_params,
                    has_body,
                },
                input_schema,
                output_schema,
                read_only,
                requires_approval: !read_only,
            };
            op.validate()?;
            operations.push(op);
        }
        if truncated_preview {
            break;
        }
    }

    if operations.is_empty() {
        return Err(IntegrationError::Invalid);
    }

    Ok(ParsedSpecPreview {
        format,
        pinned_origin,
        title,
        version,
        operations,
        truncated_preview,
    })
}

fn extract_success_response_schema(
    op_obj: &Map<String, Value>,
    resolver: &mut RefResolver<'_>,
) -> IntegrationResult<Value> {
    let Some(responses) = op_obj.get("responses").and_then(Value::as_object) else {
        return Ok(json!(true));
    };
    for code in ["200", "201", "202", "204", "default"] {
        if let Some(resp) = responses.get(code) {
            let resolved = resolver.resolve_value(resp)?;
            if let Some(schema) = resolved
                .as_object()
                .and_then(|r| r.get("content"))
                .and_then(Value::as_object)
                .and_then(|c| c.get("application/json"))
                .and_then(Value::as_object)
                .and_then(|m| m.get("schema"))
            {
                let sanitized = sanitize_schema(&resolver.resolve_value(schema)?);
                if tool_schema::compile(&sanitized).is_ok() {
                    return Ok(sanitized);
                }
            }
        }
    }
    Ok(json!(true))
}

/// Normalizes an OpenAPI 3.0/3.1 schema fragment into a clean JSON Schema subset accepted by
/// `tool_schema::compile` (strips unsupported OpenAPI-only keywords like `nullable`, `example`,
/// `discriminator`, `xml`, `externalDocs`, and handles OpenAPI 3.0 `nullable: true` cleanly).
pub(crate) fn sanitize_schema(value: &Value) -> Value {
    match value {
        Value::Bool(b) => Value::Bool(*b),
        Value::Object(map) => {
            let mut out = Map::new();
            let nullable = map
                .get("nullable")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(ty) = map.get("type") {
                match ty {
                    Value::String(s) => {
                        if nullable {
                            out.insert("type".to_owned(), json!([s, "null"]));
                        } else {
                            out.insert("type".to_owned(), json!(s));
                        }
                    }
                    Value::Array(arr) => {
                        let types: Vec<Value> =
                            arr.iter().filter(|v| v.is_string()).cloned().collect();
                        if !types.is_empty() {
                            out.insert("type".to_owned(), Value::Array(types));
                        }
                    }
                    _ => {}
                }
            }
            for key in [
                "description",
                "enum",
                "const",
                "minimum",
                "maximum",
                "minLength",
                "maxLength",
                "pattern",
                "format",
                "minItems",
                "maxItems",
                "uniqueItems",
                "required",
                "default",
            ] {
                if let Some(v) = map.get(key) {
                    out.insert(key.to_owned(), v.clone());
                }
            }
            if let Some(props) = map.get("properties").and_then(Value::as_object) {
                let mut clean_props = Map::new();
                for (k, v) in props {
                    clean_props.insert(k.clone(), sanitize_schema(v));
                }
                out.insert("properties".to_owned(), Value::Object(clean_props));
                if !out.contains_key("type") {
                    out.insert("type".to_owned(), json!("object"));
                }
            }
            if let Some(items) = map.get("items") {
                out.insert("items".to_owned(), sanitize_schema(items));
                if !out.contains_key("type") {
                    out.insert("type".to_owned(), json!("array"));
                }
            }
            if let Some(ap) = map.get("additionalProperties") {
                out.insert("additionalProperties".to_owned(), sanitize_schema(ap));
            }
            for comb in ["anyOf", "oneOf", "allOf"] {
                if let Some(arr) = map.get(comb).and_then(Value::as_array) {
                    out.insert(
                        comb.to_owned(),
                        Value::Array(arr.iter().map(sanitize_schema).collect()),
                    );
                }
            }
            if out.is_empty() {
                json!({"type": "object"})
            } else {
                Value::Object(out)
            }
        }
        _ => json!({"type": "string"}),
    }
}
