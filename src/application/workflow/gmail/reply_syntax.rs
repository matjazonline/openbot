use serde_json::Value;

pub(super) fn has_directive(text: &str) -> bool {
    starts_structured(text)
        || has_structured_fence(text)
        || has_directive_field(text)
        || has_inline_directive(text)
}

fn starts_structured(line: &str) -> bool {
    line.trim_start().starts_with(['{', '['])
}

fn directive_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "to" | "cc"
            | "bcc"
            | "recipient"
            | "recipients"
            | "tool"
            | "tools"
            | "tool_calls"
            | "function_call"
    )
}

enum CallField {
    Method,
    Params,
    Type,
    Id,
    Name,
    CallId,
    Arguments,
    Function,
    Input,
    FunctionCall,
}

impl CallField {
    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "method" => Self::Method,
            "params" => Self::Params,
            "type" => Self::Type,
            "id" => Self::Id,
            "name" => Self::Name,
            "call_id" => Self::CallId,
            "arguments" => Self::Arguments,
            "function" => Self::Function,
            "input" => Self::Input,
            "functionCall" => Self::FunctionCall,
            _ => return None,
        })
    }

    fn discriminates_call(self) -> bool {
        matches!(
            self,
            Self::Method | Self::Type | Self::Function | Self::FunctionCall
        )
    }
}

fn nonblank_string(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn named_payload(value: &Value, input: &str) -> bool {
    nonblank_string(&value["name"]) && value.get(input).is_some()
}

#[derive(Default)]
enum CallType {
    #[default]
    Other,
    Responses,
    Anthropic,
}

#[derive(Default)]
struct ProtocolFields {
    mcp_method: bool,
    mcp_name: bool,
    call_type: CallType,
    id: bool,
    name: bool,
    call_id: bool,
    wire_arguments: bool,
    function: bool,
    input: bool,
}

impl ProtocolFields {
    fn record(&mut self, field: CallField, value: &Value) -> bool {
        match field {
            CallField::Method => self.mcp_method = value == "tools/call",
            CallField::Params => self.mcp_name = nonblank_string(&value["name"]),
            CallField::Type => {
                self.call_type = match value.as_str() {
                    Some("function_call") => CallType::Responses,
                    Some("tool_use") => CallType::Anthropic,
                    _ => CallType::Other,
                };
            }
            CallField::Id => self.id = nonblank_string(value),
            CallField::Name => self.name = nonblank_string(value),
            CallField::CallId => self.call_id = nonblank_string(value),
            // Responses carry the raw string, including empty or incomplete arguments.
            CallField::Arguments => self.wire_arguments = value.is_string(),
            // Rig and Chat Completions share this payload. Chat defaults its type tag.
            CallField::Function => self.function = named_payload(value, "arguments"),
            CallField::Input => self.input = true,
            CallField::FunctionCall => return named_payload(value, "args"),
        }
        (self.mcp_method && self.mcp_name)
            || (self.id && self.function)
            || (self.name && self.is_direct_call())
    }

    fn is_direct_call(&self) -> bool {
        match self.call_type {
            CallType::Responses => self.call_id && self.wire_arguments,
            CallType::Anthropic => self.id && self.input,
            CallType::Other => false,
        }
    }
}

fn contains_directive(value: &Value) -> bool {
    match value {
        Value::Object(object) => {
            let mut protocol = ProtocolFields::default();
            object.iter().any(|(key, value)| {
                directive_key(key)
                    || CallField::from_key(key).is_some_and(|field| protocol.record(field, value))
                    || contains_directive(value)
            })
        }
        Value::Array(values) => values.iter().any(contains_directive),
        _ => false,
    }
}

fn sequence_entry(line: &str) -> Option<&str> {
    let value = line.strip_prefix('-')?;
    (value.is_empty() || value.starts_with(char::is_whitespace)).then_some(value)
}

fn field_name(key: &str) -> &str {
    let key = key.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = key
            .strip_prefix(quote)
            .and_then(|value| value.strip_suffix(quote))
        {
            return inner;
        }
    }
    key
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn has_block_value(field_indent: usize, remaining: &str) -> bool {
    let Some(line) = reply_lines(remaining).find(|line| {
        let line = line.trim_start();
        !line.is_empty() && !line.starts_with('#')
    }) else {
        return false;
    };
    let value = line.trim_start();
    if starts_structured(value) {
        return true;
    }
    let indent = indentation(line);
    // YAML also accepts a sequence aligned with its mapping key.
    (indent >= field_indent && sequence_entry(value).is_some())
        || (indent > field_indent
            && value.split_once(':').is_some_and(|(key, rest)| {
                !key.trim().is_empty() && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            }))
}

fn has_structured_value(value: &str, field_indent: usize, remaining: &str) -> bool {
    let value = value.trim();
    starts_structured(value)
        || sequence_entry(value).is_some()
        || ((value.is_empty() || value.starts_with('#'))
            && has_block_value(field_indent, remaining))
}

struct FlowFrame {
    opener: char,
    offset: usize,
    has_discriminator: bool,
}

enum FlowEvent {
    Text,
    Syntax,
    Closed(FlowFrame),
}

#[derive(Default, PartialEq, Eq)]
enum FlowScalar {
    #[default]
    Start,
    Plain,
    Property,
    VerbatimTag,
}

#[derive(Default)]
struct FlowSyntax {
    openings: Vec<FlowFrame>,
    quote: Option<char>,
    scalar: FlowScalar,
    escaped: bool,
    in_comment: bool,
    after_space: bool,
}

impl FlowSyntax {
    fn advance(&mut self, offset: usize, character: char, next: Option<char>) -> FlowEvent {
        let after_space = std::mem::replace(&mut self.after_space, is_yaml_separation(character));
        if self.in_comment {
            self.in_comment = !is_line_break(character);
            return FlowEvent::Text;
        }
        if let Some(mark) = self.quote {
            self.advance_quote(mark, character, next);
            return FlowEvent::Text;
        }
        if self.scalar == FlowScalar::VerbatimTag {
            if character == '>' {
                self.scalar = FlowScalar::Start;
            }
            return FlowEvent::Text;
        }
        match character {
            '{' | '[' => {
                self.scalar = FlowScalar::Start;
                self.openings.push(FlowFrame {
                    opener: character,
                    offset,
                    has_discriminator: false,
                });
            }
            '}' | ']' => {
                self.scalar = FlowScalar::Start;
                let opener = if character == '}' { '{' } else { '[' };
                if let Some(frame) = self.openings.pop_if(|frame| frame.opener == opener) {
                    return FlowEvent::Closed(frame);
                }
            }
            ',' => self.scalar = FlowScalar::Start,
            ':' if self.scalar == FlowScalar::Start
                || (self.scalar == FlowScalar::Plain
                    && next
                        .is_none_or(|next| is_yaml_separation(next) || "{}[],".contains(next))) =>
            {
                self.scalar = FlowScalar::Start;
            }
            '#' if !self.openings.is_empty()
                && (after_space || self.scalar == FlowScalar::Start) =>
            {
                self.in_comment = true;
                self.scalar = FlowScalar::Start;
            }
            _ if self.openings.is_empty() => {}
            _ => self.advance_scalar(character, next),
        }
        FlowEvent::Syntax
    }

    fn advance_scalar(&mut self, character: char, next: Option<char>) {
        if is_yaml_separation(character) {
            if self.scalar == FlowScalar::Property {
                self.scalar = FlowScalar::Start;
            }
            return;
        }
        match self.scalar {
            FlowScalar::Start => match character {
                '"' | '\'' => self.quote = Some(character),
                '!' if next == Some('<') => self.scalar = FlowScalar::VerbatimTag,
                '!' | '&' => self.scalar = FlowScalar::Property,
                _ => self.scalar = FlowScalar::Plain,
            },
            // Spaces and quotes inside a YAML plain scalar do not begin a new scalar.
            FlowScalar::Plain | FlowScalar::Property | FlowScalar::VerbatimTag => {}
        }
    }

    fn advance_quote(&mut self, mark: char, character: char, next: Option<char>) {
        if self.escaped {
            self.escaped = false;
        } else if (mark == '"' && character == '\\')
            || (mark == '\'' && character == '\'' && next == Some('\''))
        {
            self.escaped = true;
        } else if mark == character {
            self.quote = None;
        }
    }
}

fn first_value_suffix(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if !text.starts_with('#') {
            return text;
        }
        text = take_line(text).1;
    }
}

fn complete_flow_value(text: &str) -> Option<&str> {
    if !text.starts_with(['{', '[']) {
        return None;
    }
    let mut syntax = FlowSyntax::default();
    let mut characters = text.char_indices().peekable();
    while let Some((offset, character)) = characters.next() {
        syntax.advance(offset, character, characters.peek().map(|&(_, next)| next));
        if syntax.openings.is_empty() {
            return Some(&text[..offset + character.len_utf8()]);
        }
    }
    None
}

fn is_line_break(character: char) -> bool {
    matches!(character, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

fn is_yaml_separation(character: char) -> bool {
    matches!(character, ' ' | '\t') || is_line_break(character)
}

fn take_line(text: &str) -> (&str, &str) {
    let Some((offset, character)) = text
        .char_indices()
        .find(|&(_, character)| is_line_break(character))
    else {
        return (text, "");
    };
    let end = offset + character.len_utf8();
    let crlf = character == '\r' && text[end..].starts_with('\n');
    text.split_at(end + usize::from(crlf))
}

fn reply_lines(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let line;
        (line, text) = take_line(text);
        Some(line)
    })
}

struct ReplyField<'a> {
    key: &'a str,
    value: &'a str,
    indent: usize,
    after_line: &'a str,
    flow: Option<&'a str>,
}

fn take_reply_line<'a>(remaining: &mut &'a str) -> (&'a str, Option<ReplyField<'a>>) {
    let source = *remaining;
    let (line, after_line) = take_line(source);
    *remaining = after_line;
    let field = line.trim_start();
    if field.starts_with('#') {
        return (line, None);
    }
    let field = sequence_entry(field).unwrap_or(field).trim_start();
    let Some((key, value)) = field.split_once(':') else {
        return (line, None);
    };
    let value_source = first_value_suffix(&source[line.len() - value.len()..]);
    let flow = complete_flow_value(value_source);
    if let Some(flow) = flow {
        // Indentation inside a flow value cannot end the surrounding mapping.
        (_, *remaining) = take_line(&value_source[flow.len()..]);
    }
    (
        line,
        Some(ReplyField {
            key: field_name(key),
            value,
            indent: line.len() - field.len(),
            after_line,
            flow,
        }),
    )
}

fn indented_block(text: &str, parent_indent: usize) -> &str {
    let mut remaining = text;
    while !remaining.is_empty() {
        let start = remaining;
        let (line, _) = take_reply_line(&mut remaining);
        let content = line.trim_start();
        if !content.is_empty() && !content.starts_with('#') && indentation(line) <= parent_indent {
            return &text[..text.len() - start.len()];
        }
    }
    text
}

impl ReplyField<'_> {
    fn parsed(&self) -> Option<Value> {
        let value = self.value.trim();
        let fragment = self.flow.unwrap_or_else(|| {
            if value.is_empty() || value.starts_with('#') {
                indented_block(self.after_line, self.indent)
            } else {
                value
            }
        });
        serde_json::from_str(fragment)
            .ok()
            .or_else(|| serde_yaml::from_str(fragment).ok())
    }
}

#[derive(Default)]
struct DirectiveFields {
    indent: usize,
    tool: bool,
    arguments: bool,
    protocol: ProtocolFields,
}

impl DirectiveFields {
    fn record(&mut self, field: &ReplyField<'_>, structured: bool) -> bool {
        let key = field.key;
        if key.eq_ignore_ascii_case("tool") {
            self.tool = true;
        } else if key.eq_ignore_ascii_case("arguments") && structured {
            self.arguments = true;
        }
        (self.tool && self.arguments)
            || CallField::from_key(key).is_some_and(|role| {
                field
                    .parsed()
                    .as_ref()
                    .is_some_and(|value| self.protocol.record(role, value))
            })
    }
}

fn has_directive_field(text: &str) -> bool {
    let mut remaining = text;
    let mut mappings: Vec<DirectiveFields> = Vec::new();
    while !remaining.is_empty() {
        let (line, field) = take_reply_line(&mut remaining);
        let content = line.trim_start();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let indent = indentation(line);
        // Outdenting or starting another list item ends nested mappings.
        mappings.truncate(mappings.partition_point(|scope| scope.indent <= indent));
        let Some(field) = field else {
            // Prose at this depth separates mapping fragments.
            mappings.truncate(mappings.partition_point(|scope| scope.indent < indent));
            continue;
        };
        let is_directive = directive_key(field.key);
        let structured = (is_directive || field.key.eq_ignore_ascii_case("arguments"))
            && has_structured_value(field.value, field.indent, field.after_line);
        if matches!(field.key, "tool_calls" | "function_call") || (is_directive && structured) {
            return true;
        }
        if mappings
            .last()
            .is_none_or(|scope| scope.indent != field.indent)
        {
            mappings.push(DirectiveFields {
                indent: field.indent,
                ..Default::default()
            });
        }
        if mappings
            .last_mut()
            .expect("mapping scope exists")
            .record(&field, structured)
        {
            return true;
        }
    }
    false
}

fn has_inline_directive(text: &str) -> bool {
    let mut syntax = FlowSyntax::default();
    let mut characters = text.char_indices().peekable();
    while let Some((offset, character)) = characters.next() {
        let event = syntax.advance(offset, character, characters.peek().map(|&(_, next)| next));
        let directive = match event {
            FlowEvent::Closed(frame) if frame.has_discriminator => {
                serde_yaml::from_str::<Value>(&text[frame.offset..=offset])
                    .is_ok_and(|value| contains_directive(&value))
            }
            FlowEvent::Syntax if matches!(character, '{' | ',') => {
                let Some(frame) = syntax
                    .openings
                    .last_mut()
                    .filter(|frame| frame.opener == '{')
                else {
                    continue;
                };
                let Some((key, _)) = first_value_suffix(&text[offset + 1..]).split_once(':') else {
                    continue;
                };
                let key = field_name(key);
                frame.has_discriminator |=
                    CallField::from_key(key).is_some_and(CallField::discriminates_call);
                directive_key(key)
            }
            _ => false,
        };
        if directive {
            return true;
        }
    }
    text.match_indices('{').any(|(offset, _)| {
        // JSON streaming also covers escaped keys without depending on the flow scanner.
        serde_json::Deserializer::from_str(&text[offset..])
            .into_iter::<Value>()
            .next()
            .is_some_and(|result| result.is_ok_and(|value| contains_directive(&value)))
    })
}

fn has_structured_fence(text: &str) -> bool {
    let mut fence = None;
    for line in reply_lines(text).map(str::trim_start) {
        if let Some(marker) = ["```", "~~~"]
            .into_iter()
            .find(|marker| line.starts_with(marker))
        {
            if fence == Some(marker) {
                fence = None;
            } else if fence.is_none() {
                let language = line.trim_start_matches(marker).trim().to_ascii_lowercase();
                if matches!(
                    language.as_str(),
                    "json" | "jsonc" | "yaml" | "yml" | "toml"
                ) || starts_structured(&language)
                {
                    return true;
                }
                fence = Some(marker);
            }
        } else if fence.is_some()
            && (starts_structured(line)
                || line
                    .split_once(':')
                    .is_some_and(|(key, _)| directive_key(field_name(key))))
        {
            return true;
        }
    }
    false
}
