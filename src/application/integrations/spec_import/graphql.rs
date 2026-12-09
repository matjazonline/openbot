//! Bounded GraphQL SDL & Introspection JSON parser and deterministic operation compiler.
use super::{
    GeneratedConnectionOperation, GeneratedOperationProtocol, GraphQlOperationKind,
    MAX_REF_EXPANSIONS, MAX_SPEC_IMPORT_BYTES, MAX_SPEC_PREVIEW_OPERATIONS, MAX_SPEC_REF_DEPTH,
    ParsedSpecPreview, SpecFormat, disambiguate_slug, is_graphql_ident, normalize_operation_slug,
    openapi::Compiled, validate_path_template, verify_spec_origin_pinned,
};
use crate::{
    application::{integrations::destinations::HttpMethodPolicy, services::tool_schema},
    domain::integrations::{IntegrationError, IntegrationResult},
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
enum GqlTypeRef {
    Named(String),
    List(Box<GqlTypeRef>),
    NonNull(Box<GqlTypeRef>),
}

impl GqlTypeRef {
    fn is_non_null(&self) -> bool {
        matches!(self, Self::NonNull(_))
    }

    fn named_type(&self) -> &str {
        match self {
            Self::Named(n) => n.as_str(),
            Self::List(inner) | Self::NonNull(inner) => inner.named_type(),
        }
    }

    fn render_gql(&self) -> String {
        match self {
            Self::Named(n) => n.clone(),
            Self::List(inner) => format!("[{}]", inner.render_gql()),
            Self::NonNull(inner) => format!("{}!", inner.render_gql()),
        }
    }
}

#[derive(Debug, Clone)]
struct GqlArg {
    name: String,
    ty: GqlTypeRef,
    description: Option<String>,
}

#[derive(Debug, Clone)]
struct GqlField {
    name: String,
    description: Option<String>,
    args: Vec<GqlArg>,
    return_type: GqlTypeRef,
}

#[derive(Debug, Clone)]
enum GqlNamedType {
    InputObject(Vec<GqlArg>),
    Enum(Vec<String>),
    Scalar,
    Union,
}

#[derive(Debug, Default)]
struct GqlSchema {
    query_type: String,
    mutation_type: Option<String>,
    objects: BTreeMap<String, Vec<GqlField>>,
    types: BTreeMap<String, GqlNamedType>,
}

pub fn parse_graphql_introspection(
    raw: &str,
    approved_origin: &str,
    default_graphql_path: Option<&str>,
) -> IntegrationResult<ParsedSpecPreview> {
    if raw.len() > MAX_SPEC_IMPORT_BYTES {
        return Err(IntegrationError::Limit);
    }
    let root: Value = serde_json::from_str(raw).map_err(|_| IntegrationError::Invalid)?;
    let schema_val = root
        .get("__schema")
        .or_else(|| root.get("data").and_then(|d| d.get("__schema")))
        .and_then(Value::as_object)
        .ok_or(IntegrationError::Invalid)?;

    let query_type = schema_val
        .get("queryType")
        .and_then(Value::as_object)
        .and_then(|q| q.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("Query")
        .to_owned();
    let mutation_type = schema_val
        .get("mutationType")
        .and_then(Value::as_object)
        .and_then(|m| m.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let types_arr = schema_val
        .get("types")
        .and_then(Value::as_array)
        .ok_or(IntegrationError::Invalid)?;

    let mut schema = GqlSchema {
        query_type,
        mutation_type,
        ..Default::default()
    };

    for ty in types_arr {
        let Some(ty_obj) = ty.as_object() else {
            continue;
        };
        let Some(name) = ty_obj.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name.starts_with("__") || !is_graphql_ident(name) {
            continue;
        }
        let kind = ty_obj.get("kind").and_then(Value::as_str).unwrap_or("");
        match kind {
            "OBJECT" | "INTERFACE" => {
                let mut fields = Vec::new();
                if let Some(arr) = ty_obj.get("fields").and_then(Value::as_array) {
                    for f in arr {
                        let Some(f_obj) = f.as_object() else {
                            continue;
                        };
                        let Some(fname) = f_obj.get("name").and_then(Value::as_str) else {
                            continue;
                        };
                        if fname.starts_with("__") || !is_graphql_ident(fname) {
                            continue;
                        }
                        let mut args = Vec::new();
                        if let Some(arg_arr) = f_obj.get("args").and_then(Value::as_array) {
                            for a in arg_arr {
                                args.push(parse_introspection_input_value(a)?);
                            }
                        }
                        let return_type = match f_obj.get("type") {
                            Some(t) => parse_introspection_type_ref(t, 0)?,
                            None => GqlTypeRef::Named("String".to_owned()),
                        };
                        fields.push(GqlField {
                            name: fname.to_owned(),
                            description: f_obj
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            args,
                            return_type,
                        });
                    }
                }
                schema.objects.insert(name.to_owned(), fields);
            }
            "UNION" => {
                schema.types.insert(name.to_owned(), GqlNamedType::Union);
            }
            "INPUT_OBJECT" => {
                let mut inputs = Vec::new();
                if let Some(arr) = ty_obj.get("inputFields").and_then(Value::as_array) {
                    for a in arr {
                        inputs.push(parse_introspection_input_value(a)?);
                    }
                }
                schema
                    .types
                    .insert(name.to_owned(), GqlNamedType::InputObject(inputs));
            }
            "ENUM" => {
                let values = ty_obj
                    .get("enumValues")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| {
                                v.get("name").and_then(Value::as_str).map(str::to_owned)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                schema
                    .types
                    .insert(name.to_owned(), GqlNamedType::Enum(values));
            }
            "SCALAR" => {
                schema.types.insert(name.to_owned(), GqlNamedType::Scalar);
            }
            _ => {}
        }
    }

    compile_graphql_schema(
        &schema,
        SpecFormat::GraphQlIntrospectionJson,
        approved_origin,
        default_graphql_path,
    )
}

fn parse_introspection_input_value(value: &Value) -> IntegrationResult<GqlArg> {
    let obj = value.as_object().ok_or(IntegrationError::Invalid)?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| is_graphql_ident(n))
        .ok_or(IntegrationError::Invalid)?;
    let ty_val = obj.get("type").ok_or(IntegrationError::Invalid)?;
    let ty = parse_introspection_type_ref(ty_val, 0)?;
    Ok(GqlArg {
        name: name.to_owned(),
        ty,
        description: obj
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn parse_introspection_type_ref(value: &Value, depth: usize) -> IntegrationResult<GqlTypeRef> {
    if depth > MAX_SPEC_REF_DEPTH {
        return Err(IntegrationError::Limit);
    }
    let obj = value.as_object().ok_or(IntegrationError::Invalid)?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or(IntegrationError::Invalid)?;
    match kind {
        "NON_NULL" => {
            let of_type = obj.get("ofType").ok_or(IntegrationError::Invalid)?;
            Ok(GqlTypeRef::NonNull(Box::new(parse_introspection_type_ref(
                of_type,
                depth + 1,
            )?)))
        }
        "LIST" => {
            let of_type = obj.get("ofType").ok_or(IntegrationError::Invalid)?;
            Ok(GqlTypeRef::List(Box::new(parse_introspection_type_ref(
                of_type,
                depth + 1,
            )?)))
        }
        _ => {
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| is_graphql_ident(n))
                .ok_or(IntegrationError::Invalid)?;
            Ok(GqlTypeRef::Named(name.to_owned()))
        }
    }
}

pub fn parse_graphql_sdl(
    raw: &str,
    approved_origin: &str,
    default_graphql_path: Option<&str>,
) -> IntegrationResult<ParsedSpecPreview> {
    if raw.len() > MAX_SPEC_IMPORT_BYTES {
        return Err(IntegrationError::Limit);
    }
    let tokens = tokenize_sdl(raw)?;
    let mut parser = SdlParser { tokens, pos: 0 };
    let schema = parser.parse_schema()?;
    compile_graphql_schema(
        &schema,
        SpecFormat::GraphQlSdl,
        approved_origin,
        default_graphql_path,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    StringLit(String),
    Punct(char),
}

fn tokenize_sdl(src: &str) -> IntegrationResult<Vec<Token>> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if b == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'"' {
            if src[i..].starts_with("\"\"\"") {
                i += 3;
                let start = i;
                let Some(rel_end) = src[i..].find("\"\"\"") else {
                    return Err(IntegrationError::Invalid);
                };
                out.push(Token::StringLit(
                    src[start..start + rel_end].trim().to_owned(),
                ));
                i = start + rel_end + 3;
                continue;
            }
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            let mut chars = src[i..].char_indices();
            while let Some((rel, ch)) = chars.next() {
                if ch == '\\' {
                    let Some((_, escaped)) = chars.next() else {
                        return Err(IntegrationError::Invalid);
                    };
                    match escaped {
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        other => s.push(other),
                    }
                    continue;
                }
                if ch == '"' {
                    i += rel + 1;
                    closed = true;
                    break;
                }
                s.push(ch);
            }
            if !closed {
                return Err(IntegrationError::Invalid);
            }
            out.push(Token::StringLit(s));
            continue;
        }
        if matches!(
            b,
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b':' | b'!' | b'=' | b'@' | b'|' | b'&'
        ) {
            out.push(Token::Punct(b as char));
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b.is_ascii_digit() || b == b'-' || b == b'.' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.'))
            {
                i += 1;
            }
            out.push(Token::Ident(src[start..i].to_owned()));
            continue;
        }
        return Err(IntegrationError::Invalid);
    }
    Ok(out)
}

struct SdlParser {
    tokens: Vec<Token>,
    pos: usize,
}

impl SdlParser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }
    fn next(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }
    fn eat_punct(&mut self, ch: char) -> bool {
        if self.peek() == Some(&Token::Punct(ch)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_punct(&mut self, ch: char) -> IntegrationResult<()> {
        if self.eat_punct(ch) {
            Ok(())
        } else {
            Err(IntegrationError::Invalid)
        }
    }
    fn expect_ident(&mut self) -> IntegrationResult<String> {
        match self.next() {
            Some(Token::Ident(s)) if is_graphql_ident(&s) => Ok(s),
            _ => Err(IntegrationError::Invalid),
        }
    }
    fn take_description(&mut self) -> Option<String> {
        if let Some(Token::StringLit(_)) = self.peek()
            && let Some(Token::StringLit(s)) = self.next()
        {
            return Some(s);
        }
        None
    }
    fn skip_directives(&mut self) -> IntegrationResult<()> {
        while self.eat_punct('@') {
            self.expect_ident()?;
            if self.eat_punct('(') {
                self.skip_balanced('(', ')')?;
            }
        }
        Ok(())
    }
    fn skip_balanced(&mut self, open: char, close: char) -> IntegrationResult<()> {
        let mut depth = 1usize;
        while let Some(tok) = self.next() {
            if tok == Token::Punct(open) {
                depth += 1;
                if depth > 32 {
                    return Err(IntegrationError::Limit);
                }
            } else if tok == Token::Punct(close) {
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            }
        }
        Err(IntegrationError::Invalid)
    }
    fn skip_default_value(&mut self) -> IntegrationResult<()> {
        if !self.eat_punct('=') {
            return Ok(());
        }
        match self.next() {
            Some(Token::Punct('{')) => self.skip_balanced('{', '}')?,
            Some(Token::Punct('[')) => self.skip_balanced('[', ']')?,
            Some(Token::Ident(_)) | Some(Token::StringLit(_)) => {}
            _ => return Err(IntegrationError::Invalid),
        }
        Ok(())
    }
    fn parse_type_ref(&mut self, depth: usize) -> IntegrationResult<GqlTypeRef> {
        if depth > MAX_SPEC_REF_DEPTH {
            return Err(IntegrationError::Limit);
        }
        let mut ty = if self.eat_punct('[') {
            let inner = self.parse_type_ref(depth + 1)?;
            self.expect_punct(']')?;
            GqlTypeRef::List(Box::new(inner))
        } else {
            GqlTypeRef::Named(self.expect_ident()?)
        };
        if self.eat_punct('!') {
            ty = GqlTypeRef::NonNull(Box::new(ty));
        }
        Ok(ty)
    }

    fn parse_schema(&mut self) -> IntegrationResult<GqlSchema> {
        let mut schema = GqlSchema {
            query_type: "Query".to_owned(),
            mutation_type: Some("Mutation".to_owned()),
            ..Default::default()
        };
        let mut parsed_any = false;
        while self.peek().is_some() {
            let _desc = self.take_description();
            let Some(Token::Ident(kw)) = self.next() else {
                return Err(IntegrationError::Invalid);
            };
            let kw = if kw == "extend" {
                match self.next() {
                    Some(Token::Ident(inner)) => inner,
                    _ => return Err(IntegrationError::Invalid),
                }
            } else {
                kw
            };
            parsed_any = true;
            match kw.as_str() {
                "schema" => {
                    self.skip_directives()?;
                    self.expect_punct('{')?;
                    while !self.eat_punct('}') {
                        let op = self.expect_ident()?;
                        self.expect_punct(':')?;
                        let target = self.expect_ident()?;
                        match op.as_str() {
                            "query" => schema.query_type = target,
                            "mutation" => schema.mutation_type = Some(target),
                            _ => {}
                        }
                    }
                }
                "type" => {
                    let name = self.expect_ident()?;
                    if matches!(self.peek(), Some(Token::Ident(s)) if s == "implements") {
                        self.next();
                        let _ = self.eat_punct('&');
                        let _ = self.expect_ident()?;
                        while self.eat_punct('&') {
                            let _ = self.expect_ident()?;
                        }
                    }
                    self.skip_directives()?;
                    if self.eat_punct('{') {
                        let fields = self.parse_fields()?;
                        schema.objects.entry(name).or_default().extend(fields);
                    }
                }
                "input" => {
                    let name = self.expect_ident()?;
                    self.skip_directives()?;
                    if self.eat_punct('{') {
                        let mut inputs = Vec::new();
                        while !self.eat_punct('}') {
                            let desc = self.take_description();
                            let field_name = self.expect_ident()?;
                            self.expect_punct(':')?;
                            let ty = self.parse_type_ref(0)?;
                            self.skip_default_value()?;
                            self.skip_directives()?;
                            inputs.push(GqlArg {
                                name: field_name,
                                ty,
                                description: desc,
                            });
                        }
                        schema.types.insert(name, GqlNamedType::InputObject(inputs));
                    }
                }
                "enum" => {
                    let name = self.expect_ident()?;
                    self.skip_directives()?;
                    if self.eat_punct('{') {
                        let mut values = Vec::new();
                        while !self.eat_punct('}') {
                            let _ = self.take_description();
                            let val = self.expect_ident()?;
                            self.skip_directives()?;
                            values.push(val);
                        }
                        schema.types.insert(name, GqlNamedType::Enum(values));
                    }
                }
                "scalar" => {
                    let name = self.expect_ident()?;
                    self.skip_directives()?;
                    schema.types.insert(name, GqlNamedType::Scalar);
                }
                "interface" => {
                    let name = self.expect_ident()?;
                    self.skip_directives()?;
                    if self.eat_punct('{') {
                        let fields = self.parse_fields()?;
                        schema.objects.entry(name).or_default().extend(fields);
                    }
                }
                "union" => {
                    let name = self.expect_ident()?;
                    self.skip_directives()?;
                    if self.eat_punct('=') {
                        let _ = self.eat_punct('|');
                        let _ = self.expect_ident()?;
                        while self.eat_punct('|') {
                            let _ = self.expect_ident()?;
                        }
                    }
                    schema.types.insert(name, GqlNamedType::Union);
                }
                "directive" => {
                    self.expect_punct('@')?;
                    let _ = self.expect_ident()?;
                    if self.eat_punct('(') {
                        self.skip_balanced('(', ')')?;
                    }
                    if matches!(self.peek(), Some(Token::Ident(s)) if s == "repeatable") {
                        self.next();
                    }
                    if matches!(self.peek(), Some(Token::Ident(s)) if s == "on") {
                        self.next();
                        let _ = self.eat_punct('|');
                        let _ = self.expect_ident()?;
                        while self.eat_punct('|') {
                            let _ = self.expect_ident()?;
                        }
                    }
                }
                _ => return Err(IntegrationError::Invalid),
            }
        }
        if !parsed_any {
            return Err(IntegrationError::Invalid);
        }
        Ok(schema)
    }

    fn parse_fields(&mut self) -> IntegrationResult<Vec<GqlField>> {
        let mut fields = Vec::new();
        while !self.eat_punct('}') {
            let desc = self.take_description();
            let name = self.expect_ident()?;
            let mut args = Vec::new();
            if self.eat_punct('(') {
                while !self.eat_punct(')') {
                    let adesc = self.take_description();
                    let aname = self.expect_ident()?;
                    self.expect_punct(':')?;
                    let ty = self.parse_type_ref(0)?;
                    self.skip_default_value()?;
                    self.skip_directives()?;
                    args.push(GqlArg {
                        name: aname,
                        ty,
                        description: adesc,
                    });
                }
            }
            self.expect_punct(':')?;
            let return_type = self.parse_type_ref(0)?;
            self.skip_directives()?;
            fields.push(GqlField {
                name,
                description: desc,
                args,
                return_type,
            });
        }
        Ok(fields)
    }
}

fn compile_graphql_schema(
    schema: &GqlSchema,
    format: SpecFormat,
    approved_origin: &str,
    default_graphql_path: Option<&str>,
) -> IntegrationResult<ParsedSpecPreview> {
    let (pinned_origin, _) = verify_spec_origin_pinned(approved_origin, None)?;
    let endpoint_path = default_graphql_path.unwrap_or("/graphql").trim();
    if endpoint_path.contains(['{', '}']) {
        return Err(IntegrationError::Invalid);
    }
    validate_path_template(endpoint_path)?;

    let mut compiled = Compiled::default();
    let mut roots: Vec<(GraphQlOperationKind, &str)> =
        vec![(GraphQlOperationKind::Query, &schema.query_type)];
    if let Some(ref mut_ty) = schema.mutation_type {
        roots.push((GraphQlOperationKind::Mutation, mut_ty.as_str()));
    }

    'roots: for (op_kind, root_name) in roots {
        let Some(fields) = schema.objects.get(root_name) else {
            continue;
        };
        for field in fields {
            if compiled.attempted() >= MAX_SPEC_PREVIEW_OPERATIONS {
                compiled.truncated_preview = true;
                break 'roots;
            }
            let result = compile_graphql_field(
                schema,
                op_kind,
                field,
                endpoint_path,
                &mut compiled.used_slugs,
            );
            compiled.record(
                format!("{}.{}", operation_prefix(op_kind), field.name),
                result,
            );
        }
    }
    compiled.into_preview(format, pinned_origin, None, None)
}

fn operation_prefix(kind: GraphQlOperationKind) -> &'static str {
    match kind {
        GraphQlOperationKind::Query => "query",
        GraphQlOperationKind::Mutation => "mutation",
    }
}

/// Compiles one root field under its own expansion budget (finding 02 #6).
fn compile_graphql_field(
    schema: &GqlSchema,
    op_kind: GraphQlOperationKind,
    field: &GqlField,
    endpoint_path: &str,
    used_slugs: &mut BTreeSet<String>,
) -> IntegrationResult<GeneratedConnectionOperation> {
    let prefix = operation_prefix(op_kind);
    let base_slug = normalize_operation_slug(&format!("{prefix}.{}", field.name))?;
    let slug = disambiguate_slug(&base_slug, used_slugs)?;
    let mut expansions = 0usize;
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut variable_names = Vec::new();
    let mut var_defs = Vec::new();
    let mut call_args = Vec::new();

    for arg in &field.args {
        let mut stack = Vec::new();
        let mut arg_schema =
            type_ref_to_json_schema(&arg.ty, schema, 0, &mut stack, &mut expansions)?;
        if let (Some(desc), Some(obj)) = (&arg.description, arg_schema.as_object_mut())
            && !desc.trim().is_empty()
        {
            obj.insert("description".to_owned(), json!(desc.trim()));
        }
        properties.insert(arg.name.clone(), arg_schema);
        if arg.ty.is_non_null() {
            required.push(Value::String(arg.name.clone()));
        }
        variable_names.push(arg.name.clone());
        var_defs.push(format!("${}: {}", arg.name, arg.ty.render_gql()));
        call_args.push(format!("{}: ${}", arg.name, arg.name));
    }

    let selection_set = build_selection_set(&field.return_type, schema);
    let document = if var_defs.is_empty() {
        format!(
            "{prefix} {} {{ {}{} }}",
            field.name, field.name, selection_set
        )
    } else {
        format!(
            "{prefix} {}({}) {{ {}({}){} }}",
            field.name,
            var_defs.join(", "),
            field.name,
            call_args.join(", "),
            selection_set
        )
    };

    let mut input_obj = Map::new();
    input_obj.insert("type".to_owned(), json!("object"));
    input_obj.insert("properties".to_owned(), Value::Object(properties));
    if !required.is_empty() {
        input_obj.insert("required".to_owned(), Value::Array(required));
    }
    input_obj.insert("additionalProperties".to_owned(), json!(false));
    let input_schema = Value::Object(input_obj);
    tool_schema::compile(&input_schema).map_err(|_| IntegrationError::Invalid)?;

    let read_only = op_kind == GraphQlOperationKind::Query;
    let op = GeneratedConnectionOperation {
        operation_slug: slug,
        display_name: field.name.clone(),
        description: field
            .description
            .as_deref()
            .unwrap_or("")
            .trim()
            .chars()
            .take(2_048)
            .collect(),
        method: HttpMethodPolicy::Post,
        path_template: endpoint_path.to_owned(),
        protocol: GeneratedOperationProtocol::GraphQl {
            endpoint_path: endpoint_path.to_owned(),
            operation_kind: op_kind,
            field_name: field.name.clone(),
            document,
            variable_names,
        },
        input_schema,
        output_schema: json!(true),
        read_only,
        requires_approval: !read_only,
    };
    op.validate()?;
    Ok(op)
}

fn is_leaf_type(name: &str, schema: &GqlSchema) -> bool {
    matches!(name, "String" | "ID" | "Int" | "Float" | "Boolean")
        || matches!(
            schema.types.get(name),
            Some(GqlNamedType::Scalar | GqlNamedType::Enum(_))
        )
}

/// Builds a compliant GraphQL selection set (Spec 5.3.3) for Object, Interface, and Union return
/// types using direct scalar/enum leaf fields (or `{ __typename }` fallback).
fn build_selection_set(return_type: &GqlTypeRef, schema: &GqlSchema) -> String {
    let named = return_type.named_type();
    if is_leaf_type(named, schema) {
        return String::new();
    }
    if let Some(fields) = schema.objects.get(named) {
        let leaf_names: Vec<&str> = fields
            .iter()
            .filter(|f| {
                !f.args.iter().any(|a| a.ty.is_non_null())
                    && is_leaf_type(f.return_type.named_type(), schema)
            })
            .map(|f| f.name.as_str())
            .take(32)
            .collect();
        if !leaf_names.is_empty() {
            return format!(" {{ {} }}", leaf_names.join(" "));
        }
    }
    " { __typename }".to_owned()
}

fn type_ref_to_json_schema(
    ty: &GqlTypeRef,
    schema: &GqlSchema,
    depth: usize,
    stack: &mut Vec<String>,
    expansions: &mut usize,
) -> IntegrationResult<Value> {
    if depth > MAX_SPEC_REF_DEPTH {
        return Err(IntegrationError::Limit);
    }
    match ty {
        GqlTypeRef::NonNull(inner) => {
            type_ref_to_json_schema(inner, schema, depth + 1, stack, expansions)
        }
        GqlTypeRef::List(inner) => {
            let item = type_ref_to_json_schema(inner, schema, depth + 1, stack, expansions)?;
            Ok(json!({
                "type": "array",
                "items": item,
            }))
        }
        GqlTypeRef::Named(name) => match name.as_str() {
            "String" | "ID" => Ok(json!({"type": "string"})),
            "Int" => Ok(json!({"type": "integer"})),
            "Float" => Ok(json!({"type": "number"})),
            "Boolean" => Ok(json!({"type": "boolean"})),
            other => match schema.types.get(other) {
                Some(GqlNamedType::Enum(values)) if !values.is_empty() => Ok(json!({
                    "type": "string",
                    "enum": values,
                })),
                Some(GqlNamedType::Scalar) => Ok(json!({"type": "string"})),
                Some(GqlNamedType::InputObject(fields)) => {
                    // A recursive input type (`Node { children: [Node] }`, Hasura's
                    // `*_bool_exp`) is accepted at its first repetition as any object; the
                    // provider validates it (finding 02 #6).
                    if stack.iter().any(|s| s == other) {
                        return Ok(json!({"type": "object"}));
                    }
                    *expansions += 1;
                    if *expansions > MAX_REF_EXPANSIONS {
                        return Err(IntegrationError::Limit);
                    }
                    stack.push(other.to_owned());
                    let mut props = Map::new();
                    let mut req = Vec::new();
                    for f in fields {
                        let s =
                            type_ref_to_json_schema(&f.ty, schema, depth + 1, stack, expansions)?;
                        props.insert(f.name.clone(), s);
                        if f.ty.is_non_null() {
                            req.push(Value::String(f.name.clone()));
                        }
                    }
                    stack.pop();
                    let mut obj = Map::new();
                    obj.insert("type".to_owned(), json!("object"));
                    obj.insert("properties".to_owned(), Value::Object(props));
                    if !req.is_empty() {
                        obj.insert("required".to_owned(), Value::Array(req));
                    }
                    obj.insert("additionalProperties".to_owned(), json!(false));
                    Ok(Value::Object(obj))
                }
                _ => Ok(json!({"type": "string"})),
            },
        },
    }
}
