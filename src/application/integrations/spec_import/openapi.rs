//! Bounded OpenAPI 3.0 / 3.1 (YAML & JSON) specification parser and deterministic operation
//! compiler.
use super::{
    GeneratedConnectionOperation, GeneratedOperationProtocol, MAX_REF_EXPANSIONS,
    MAX_RESOLVED_NODES, MAX_SPEC_DOCUMENT_NESTING, MAX_SPEC_IMPORT_BYTES,
    MAX_SPEC_PREVIEW_OPERATIONS, MAX_SPEC_REF_DEPTH, ParsedSpecPreview, SkipReason,
    SkippedOperation, SpecFormat, disambiguate_slug, extract_template_params,
    join_and_validate_path, normalize_operation_slug, query_argument_name,
    validate_header_param_name, validate_param_name, verify_spec_origin_pinned,
};
use crate::{
    application::{integrations::destinations::HttpMethodPolicy, services::tool_schema},
    domain::integrations::{IntegrationError, IntegrationResult},
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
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

    /// `stack` holds each `$ref` being expanded with the reference and node depths it was met at.
    fn resolve_inner(
        &mut self,
        value: &Value,
        ref_depth: usize,
        node_depth: usize,
        stack: &mut Vec<(String, usize, usize)>,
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
                    if let Some((_, seen_ref_depth, seen_node_depth)) =
                        stack.iter().find(|(seen, ..)| seen == ref_str)
                    {
                        // Every step back to the repeated reference was another `$ref`: a cycle
                        // of aliases that names no schema at all, refused.
                        if node_depth - seen_node_depth == ref_depth - seen_ref_depth {
                            return Err(IntegrationError::Limit);
                        }
                        // Recursion through a property or item (`Node { children: [Node] }`) is
                        // accepted at its first repetition as any value; the provider validates
                        // it (finding 02 #6).
                        return Ok(json!({}));
                    }
                    self.expansions += 1;
                    if self.expansions > MAX_REF_EXPANSIONS {
                        return Err(IntegrationError::Limit);
                    }
                    let target = lookup_json_pointer(self.root, &ref_str[1..])
                        .ok_or(IntegrationError::Invalid)?;
                    stack.push((ref_str.to_owned(), ref_depth, node_depth));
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
    let info_text = |key: &str| {
        info.and_then(|i| i.get(key))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let (pinned_origin, base_path) = match pinned_server(approved_origin, obj.get("servers"))? {
        Some(pinned) => pinned,
        None => (
            verify_spec_origin_pinned(approved_origin, None)?.0,
            String::new(),
        ),
    };
    let paths = obj
        .get("paths")
        .and_then(Value::as_object)
        .ok_or(IntegrationError::Invalid)?;
    if paths.is_empty() {
        return Err(IntegrationError::Invalid);
    }

    let mut compiled = Compiled::default();
    'paths: for (raw_path, path_item_val) in paths {
        // Skips count toward the preview bound too, path items included (FC-P02-S3).
        if compiled.attempted() >= MAX_SPEC_PREVIEW_OPERATIONS {
            compiled.truncated_preview = true;
            break;
        }
        let path_item = match RefResolver::new(root).resolve_shallow_ref(path_item_val) {
            Ok(Value::Object(item)) => item,
            Ok(_) => {
                compiled.record(format!("* {raw_path}"), Err(IntegrationError::Invalid));
                continue;
            }
            Err(error) => {
                compiled.record(format!("* {raw_path}"), Err(error));
                continue;
            }
        };
        for &(method_key, method) in METHODS {
            let Some(op_val) = path_item.get(method_key) else {
                continue;
            };
            if compiled.attempted() >= MAX_SPEC_PREVIEW_OPERATIONS {
                compiled.truncated_preview = true;
                break 'paths;
            }
            let site = OperationSite {
                root,
                approved_origin,
                base_path: &base_path,
                raw_path,
                path_item,
                method_key,
                method,
            };
            let result = compile_rest_operation(&site, op_val, &mut compiled.used_slugs);
            compiled.record(format!("{} {raw_path}", method.as_str()), result);
        }
    }
    compiled.into_preview(
        format,
        pinned_origin,
        info_text("title"),
        info_text("version"),
    )
}

const METHODS: &[(&str, HttpMethodPolicy)] = &[
    ("get", HttpMethodPolicy::Get),
    ("head", HttpMethodPolicy::Head),
    ("post", HttpMethodPolicy::Post),
    ("put", HttpMethodPolicy::Put),
    ("patch", HttpMethodPolicy::Patch),
    ("delete", HttpMethodPolicy::Delete),
];

/// What a specification compiled to so far, shared by the OpenAPI and GraphQL compilers.
#[derive(Default)]
pub(super) struct Compiled {
    pub(super) operations: Vec<GeneratedConnectionOperation>,
    pub(super) skipped: Vec<SkippedOperation>,
    pub(super) used_slugs: BTreeSet<String>,
    pub(super) truncated_preview: bool,
}

impl Compiled {
    /// Operations compiled or skipped: both count toward the preview bound.
    pub(super) fn attempted(&self) -> usize {
        self.operations.len() + self.skipped.len()
    }

    pub(super) fn record(
        &mut self,
        operation: String,
        result: IntegrationResult<GeneratedConnectionOperation>,
    ) {
        match result {
            Ok(op) => self.operations.push(op),
            Err(error) => self.skipped.push(SkippedOperation {
                operation: operation.chars().take(200).collect(),
                reason: SkipReason::of(error),
            }),
        }
    }

    /// A specification none of whose operations compiled is refused as a whole, with the first
    /// operation's error.
    pub(super) fn into_preview(
        self,
        format: SpecFormat,
        pinned_origin: String,
        title: Option<String>,
        version: Option<String>,
    ) -> IntegrationResult<ParsedSpecPreview> {
        if self.operations.is_empty() {
            return Err(match self.skipped.first().map(|skip| skip.reason) {
                Some(SkipReason::TooLarge) => IntegrationError::Limit,
                Some(SkipReason::Refused) => IntegrationError::Denied,
                _ => IntegrationError::Invalid,
            });
        }
        Ok(ParsedSpecPreview {
            format,
            pinned_origin,
            title,
            version,
            operations: self.operations,
            skipped: self.skipped,
            truncated_preview: self.truncated_preview,
        })
    }
}

/// One method of one path, with what compiling it needs from the document.
struct OperationSite<'a> {
    root: &'a Value,
    approved_origin: &'a str,
    base_path: &'a str,
    raw_path: &'a str,
    path_item: &'a Map<String, Value>,
    method_key: &'static str,
    method: HttpMethodPolicy,
}

/// A server URL with its variables replaced by their defaults, so `https://{region}.api.x.com`
/// is judged as the URL it names by default.
fn server_url(server: &Value) -> Option<String> {
    let server = server.as_object()?;
    let mut url = server.get("url")?.as_str()?.to_owned();
    if let Some(variables) = server.get("variables").and_then(Value::as_object) {
        for (name, variable) in variables {
            let value = variable.get("default")?.as_str()?;
            if value.is_empty()
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
            {
                return None;
            }
            url = url.replace(&format!("{{{name}}}"), value);
        }
    }
    Some(url)
}

/// The first declared server on the pinned origin, as `(origin, base path)`. Servers on other
/// origins (a sandbox beside production) are ignored. `Ok(None)` when no servers are declared;
/// an error when servers are declared but none is on the pinned origin.
fn pinned_server(
    approved_origin: &str,
    servers: Option<&Value>,
) -> IntegrationResult<Option<(String, String)>> {
    let Some(servers) = servers.and_then(Value::as_array).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    servers
        .iter()
        .filter_map(server_url)
        .find_map(|url| verify_spec_origin_pinned(approved_origin, Some(&url)).ok())
        .map(Some)
        .ok_or(IntegrationError::Denied)
}

/// Compiles one operation under its own `$ref` budget.
fn compile_rest_operation(
    site: &OperationSite<'_>,
    op_val: &Value,
    used_slugs: &mut BTreeSet<String>,
) -> IntegrationResult<GeneratedConnectionOperation> {
    let mut resolver = RefResolver::new(site.root);
    compile_rest_operation_in(site, op_val, &mut resolver, used_slugs)
}

fn compile_rest_operation_in(
    site: &OperationSite<'_>,
    op_val: &Value,
    resolver: &mut RefResolver<'_>,
    used_slugs: &mut BTreeSet<String>,
) -> IntegrationResult<GeneratedConnectionOperation> {
    let op_obj = op_val.as_object().ok_or(IntegrationError::Invalid)?;
    // An operation's own servers override its path's, which override the document's.
    let path_item = site.path_item;
    let base_path = match [op_obj.get("servers"), path_item.get("servers")]
        .into_iter()
        .flatten()
        .find(|servers| servers.as_array().is_some_and(|s| !s.is_empty()))
    {
        Some(servers) => pinned_server(site.approved_origin, Some(servers))?
            .map(|(_, path)| path)
            .unwrap_or_default(),
        None => site.base_path.to_owned(),
    };
    let full_path = join_and_validate_path(&base_path, site.raw_path)?;
    let raw_id = op_obj
        .get("operationId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{}_{full_path}", site.method_key));
    let slug = disambiguate_slug(&normalize_operation_slug(&raw_id)?, used_slugs)?;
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

    let parameters = merged_parameters(path_item, op_obj, resolver)?;
    let mut input = OperationInput::default();
    for param in &parameters {
        input.add_parameter(param)?;
    }
    for template_var in extract_template_params(&full_path)? {
        if !input.path_params.contains(&template_var) {
            input.path_params.push(template_var.clone());
        }
        input
            .properties
            .entry(template_var.clone())
            .or_insert_with(|| json!({"type": "string"}));
        input.required.insert(template_var);
    }
    let has_body = match op_obj.get("requestBody") {
        Some(body) => input.add_body(&resolver.resolve_value(body)?)?,
        None => false,
    };
    let input_schema = input.schema();
    tool_schema::compile(&input_schema).map_err(|_| IntegrationError::Invalid)?;
    let output_schema = extract_success_response_schema(op_obj, resolver)?;

    let read_only = matches!(site.method, HttpMethodPolicy::Get | HttpMethodPolicy::Head);
    let op = GeneratedConnectionOperation {
        operation_slug: slug,
        display_name,
        description,
        method: site.method,
        path_template: full_path.clone(),
        protocol: GeneratedOperationProtocol::Rest {
            method: site.method,
            path_template: full_path,
            path_params: input.path_params,
            query_params: input.query_params,
            query_names: input.query_names,
            header_params: input.header_params,
            has_body,
        },
        input_schema,
        output_schema,
        read_only,
        requires_approval: !read_only,
    };
    op.validate()?;
    Ok(op)
}

/// Path-level parameters overridden by operation-level ones with the same `in` and `name`, as
/// OpenAPI defines; each resolved once.
fn merged_parameters(
    path_item: &Map<String, Value>,
    op_obj: &Map<String, Value>,
    resolver: &mut RefResolver<'_>,
) -> IntegrationResult<Vec<Map<String, Value>>> {
    let mut merged: Vec<Map<String, Value>> = Vec::new();
    for raw in [path_item.get("parameters"), op_obj.get("parameters")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .flatten()
    {
        let Value::Object(param) = resolver.resolve_value(raw)? else {
            return Err(IntegrationError::Invalid);
        };
        let key = |p: &Map<String, Value>| {
            (
                p.get("in").and_then(Value::as_str).map(str::to_owned),
                p.get("name").and_then(Value::as_str).map(str::to_owned),
            )
        };
        let this = key(&param);
        match merged.iter_mut().find(|existing| key(existing) == this) {
            Some(existing) => *existing = param,
            None => merged.push(param),
        }
    }
    Ok(merged)
}

/// An operation's input schema as its parameters and body are added.
#[derive(Default)]
struct OperationInput {
    properties: Map<String, Value>,
    required: BTreeSet<String>,
    path_params: Vec<String>,
    query_params: Vec<String>,
    query_names: BTreeMap<String, String>,
    header_params: Vec<String>,
}

impl OperationInput {
    fn add_parameter(&mut self, param: &Map<String, Value>) -> IntegrationResult<()> {
        let location = param
            .get("in")
            .and_then(Value::as_str)
            .ok_or(IntegrationError::Invalid)?;
        let name = param
            .get("name")
            .and_then(Value::as_str)
            .ok_or(IntegrationError::Invalid)?;
        let is_required = param
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let (list, argument) = match location {
            "path" => {
                validate_param_name(name)?;
                (&mut self.path_params, name.to_owned())
            }
            "query" => {
                let argument = query_argument_name(name)?;
                if argument != name {
                    self.query_names.insert(argument.clone(), name.to_owned());
                }
                (&mut self.query_params, argument)
            }
            // Only allowlisted safe headers (`Accept`, `Content-Type`, `If-Match`,
            // `If-None-Match`) may be exposed; auth and custom headers are excluded.
            "header" if validate_header_param_name(name).is_ok() => {
                (&mut self.header_params, name.to_owned())
            }
            // Never allow cookie parameter smuggling from specs.
            "header" | "cookie" => return Ok(()),
            _ => return Err(IntegrationError::Invalid),
        };
        if self.properties.contains_key(&argument) {
            return Err(IntegrationError::Invalid);
        }
        list.push(argument.clone());
        // The parameter was resolved whole, so its schema needs no second resolution.
        let schema = param
            .get("schema")
            .map(sanitize_schema)
            .unwrap_or_else(|| json!({"type": "string"}));
        self.properties.insert(argument.clone(), schema);
        if is_required || location == "path" {
            self.required.insert(argument);
        }
        Ok(())
    }

    /// Adds a resolved `requestBody`'s JSON schema as `body`; `false` when it has none.
    fn add_body(&mut self, body: &Value) -> IntegrationResult<bool> {
        let Some(body_obj) = body.as_object() else {
            return Ok(false);
        };
        let Some(schema) = body_obj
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
        else {
            return Ok(false);
        };
        if self.properties.contains_key("body") {
            return Err(IntegrationError::Invalid);
        }
        self.properties
            .insert("body".to_owned(), sanitize_schema(schema));
        if body_obj
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            self.required.insert("body".to_owned());
        }
        Ok(true)
    }

    fn schema(&self) -> Value {
        let mut schema = Map::new();
        schema.insert("type".to_owned(), json!("object"));
        schema.insert(
            "properties".to_owned(),
            Value::Object(self.properties.clone()),
        );
        if !self.required.is_empty() {
            schema.insert(
                "required".to_owned(),
                self.required.iter().cloned().map(Value::String).collect(),
            );
        }
        schema.insert("additionalProperties".to_owned(), json!(false));
        Value::Object(schema)
    }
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
            // Resolved whole, so the schema inside needs no second resolution.
            let resolved = resolver.resolve_value(resp)?;
            if let Some(schema) = resolved
                .as_object()
                .and_then(|r| r.get("content"))
                .and_then(Value::as_object)
                .and_then(|c| c.get("application/json"))
                .and_then(Value::as_object)
                .and_then(|m| m.get("schema"))
            {
                let sanitized = sanitize_schema(schema);
                if tool_schema::compile(&sanitized).is_ok() {
                    return Ok(sanitized);
                }
            }
        }
    }
    Ok(json!(true))
}

fn pattern_compiles(pattern: &Value) -> bool {
    pattern.is_string()
        && tool_schema::compile(&json!({"type": "string", "pattern": pattern})).is_ok()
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
            // A `pattern` the validator's regex engine cannot compile (a lookahead) is dropped
            // rather than failing the operation; the provider still checks it (finding 02 #6).
            if out
                .get("pattern")
                .is_some_and(|pattern| !pattern_compiles(pattern))
            {
                out.remove("pattern");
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
