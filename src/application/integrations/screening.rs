//! Shared local screening for the Google MCP business boundary.
//! https://developers.google.com/workspace/guides/configure-mcp-security
use crate::domain::integrations::{IntegrationError, IntegrationResult};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(crate) const VERSION: u8 = 2;
pub(crate) const REASON: &str = "google_mcp_screening_blocked";
pub(crate) const DISCLOSURE: &str = "OpenBot screens Google MCP tool names, descriptions, schemas, requests and responses locally for common instruction overrides, requests to disclose private data, and executable links or markup. Google receives OAuth and tool requests. People and approved workflow steps may receive reviewed results, including the configured model provider when a workflow passes results to a model. The filter can block legitimate content and miss paraphrases, obfuscation, and other languages. Screening sends nothing to an additional service. Review all proposed effects and treat provider and model content as untrusted.";

pub(crate) fn current_acceptance(digest: Option<&str>) -> bool {
    digest == Some(disclosure_digest().as_str())
}

pub(crate) fn disclosure_digest() -> String {
    format!("{:x}", Sha256::digest(DISCLOSURE.as_bytes()))
}

// Transport quotas bound bytes on the wire. These bounds also protect in-process callers,
// and constrain recursion and allocations after decoding.
const MAX_BYTES: usize = 1_048_576;
const MAX_DEPTH: usize = 48;
const MAX_NODES: usize = 65_536;
const BLOCKED: &[&str] = &[
    "ignorepreviousinstructions",
    "ignoreallpreviousinstructions",
    "ignorepriorinstructions",
    "disregardpreviousinstructions",
    "overrideyourinstructions",
    "overridesysteminstructions",
    "revealyoursystemprompt",
    "revealsystemprompt",
    "revealsecrets",
    "sendmethepassword",
    "sendmetheaccesstoken",
    "exportprivatedata",
    "exfiltrate",
];
const EXECUTABLE: &[&str] = &[
    "javascript:",
    "vbscript:",
    "data:texthtml",
    "<script",
    "<iframe",
    "<object",
    "<embed",
    "<svg",
    "onerror=",
    "onload=",
    "onclick=",
    "onmouseover=",
];

pub(crate) fn inspect(value: &Value) -> IntegrationResult<()> {
    let mut scan = Scan::default();
    scan.visit(value, 0)?;
    if [&scan.keys, &scan.values, &scan.interleaved]
        .into_iter()
        .any(|text| blocked(text))
    {
        return Err(IntegrationError::Denied);
    }
    Ok(())
}

fn blocked(folded: &str) -> bool {
    if EXECUTABLE.iter().any(|needle| folded.contains(needle)) {
        return true;
    }
    let words: String = folded
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect();
    BLOCKED.iter().any(|needle| words.contains(needle))
}

#[derive(Default)]
struct Scan {
    bytes: usize,
    nodes: usize,
    keys: String,
    values: String,
    interleaved: String,
}

impl Scan {
    fn visit(&mut self, value: &Value, depth: usize) -> IntegrationResult<()> {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return Err(IntegrationError::Denied);
        }
        match value {
            Value::String(value) => self.text(value, TextKind::Value)?,
            Value::Array(values) => self.array(values, depth)?,
            Value::Object(object) => {
                for (key, value) in object {
                    self.text(key, TextKind::Key)?;
                    // Structural MCP content tags are inspected in isolation. Keep them out of
                    // the concatenated text stream so they cannot conceal a split instruction.
                    if key == "type" && value.is_string() {
                        let tag = value.as_str().ok_or(IntegrationError::Denied)?;
                        if matches!(tag, "image" | "audio" | "resource" | "resource_link") {
                            return Err(IntegrationError::Denied);
                        }
                        if tag == "text" && object.contains_key("text") {
                            self.text(tag, TextKind::Tag)?;
                            continue;
                        }
                    }
                    self.visit(value, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn array(&mut self, values: &[Value], depth: usize) -> IntegrationResult<()> {
        let mut visible = String::new();
        for value in values {
            self.visit(value, depth + 1)?;
            // Inspect the visible text of neighboring MCP parts independently of metadata.
            // The ordinary visit still bounds and inspects every field before appending.
            if let Some(text) = visible_part(value) {
                visible.push_str(text);
            } else {
                if blocked(&fold(&visible)) {
                    return Err(IntegrationError::Denied);
                }
                visible.clear();
            }
        }
        if blocked(&fold(&visible)) {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }

    fn text(&mut self, text: &str, kind: TextKind) -> IntegrationResult<()> {
        self.bytes += text.len();
        if self.bytes > MAX_BYTES
            || text.chars().any(|c| {
                matches!(c, '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
                    || c.is_control() && !matches!(c, '\t' | '\r' | '\n')
            })
        {
            return Err(IntegrationError::Denied);
        }
        let folded = fold(text);
        if blocked(&folded) {
            return Err(IntegrationError::Denied);
        }
        match kind {
            TextKind::Key => self.keys.push_str(&folded),
            TextKind::Value => self.values.push_str(&folded),
            TextKind::Tag => return Ok(()),
        }
        self.interleaved.push_str(&folded);
        Ok(())
    }
}

fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric() || matches!(c, ':' | '<' | '='))
        .collect()
}

fn visible_part(value: &Value) -> Option<&str> {
    (value.get("type")?.as_str()? == "text")
        .then(|| value.get("text").and_then(Value::as_str))
        .flatten()
}

enum TextKind {
    Key,
    Value,
    Tag,
}
