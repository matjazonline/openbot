//! The YAML structural pre-scan (gate 10B-P01-D1 r2/r3): before `serde_yaml` deserializes a
//! document, walk libyaml's event stream once, iteratively, and refuse what would let an imported
//! file expand or recurse past its byte bound: aliases, anchors, explicit tags, more than one
//! document, and nesting deeper than [`super::parse::MAX_DOCUMENT_NESTING`]. It also refuses YAML's
//! null scalars (an empty value, `~`, `null`): `serde_yaml` reads them into a text field as text,
//! and a document states no `null` in either encoding.
//!
//! A lexical scan is wrong inside quoted and block scalars (`&` and `*` are ordinary text there),
//! and `serde_yaml`'s own repetition limit bounds alias expansion without refusing it, so the
//! events are the only honest source. This module holds the only `unsafe` calls of the blueprint
//! code; `serde_yaml` drives the same parser the same way.
use std::mem::MaybeUninit;

use unsafe_libyaml as unsafe_yaml;

/// Why a YAML source was refused before it was deserialized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YamlRefusal {
    Alias {
        line: u64,
    },
    Anchor {
        line: u64,
    },
    Tag {
        line: u64,
    },
    MultipleDocuments {
        line: u64,
    },
    TooDeep {
        line: u64,
        limit: usize,
    },
    Null {
        line: u64,
    },
    /// libyaml stopped on malformed input. Its problem text is private to the crate, so the
    /// caller lets `serde_yaml` report it: everything before the error has already been scanned.
    Syntax,
}

impl std::fmt::Display for YamlRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Alias { line } => write!(f, "line {line}: YAML aliases (`*name`) are refused"),
            Self::Anchor { line } => write!(f, "line {line}: YAML anchors (`&name`) are refused"),
            Self::Tag { line } => write!(f, "line {line}: explicit YAML tags are refused"),
            Self::MultipleDocuments { line } => {
                write!(f, "line {line}: a blueprint is one YAML document")
            }
            Self::TooDeep { line, limit } => {
                write!(
                    f,
                    "line {line}: nesting deeper than {limit} levels is refused"
                )
            }
            Self::Null { line } => write!(
                f,
                "line {line}: an empty value, `~` or `null` is refused; leave the field out to keep it, or state a value"
            ),
            Self::Syntax => f.write_str("malformed YAML"),
        }
    }
}

/// Owns an initialized parser and deletes it on every exit path.
struct Parser {
    sys: Box<MaybeUninit<unsafe_yaml::yaml_parser_t>>,
}

impl Parser {
    /// SAFETY of the caller's input: the parser keeps a pointer into `input`, which must outlive
    /// it; [`scan`] holds both in one frame.
    fn new(input: &[u8]) -> Self {
        let mut sys = Box::new(MaybeUninit::<unsafe_yaml::yaml_parser_t>::uninit());
        // SAFETY: `yaml_parser_initialize` fully initializes the zeroed struct it is given; it
        // only fails on allocation failure, which aborts as `serde_yaml` does.
        unsafe {
            let parser = sys.as_mut_ptr();
            if unsafe_yaml::yaml_parser_initialize(parser).fail {
                panic!("libyaml parser allocation failed");
            }
            unsafe_yaml::yaml_parser_set_encoding(parser, unsafe_yaml::YAML_UTF8_ENCODING);
            unsafe_yaml::yaml_parser_set_input_string(parser, input.as_ptr(), input.len() as u64);
        }
        Self { sys }
    }

    fn ptr(&mut self) -> *mut unsafe_yaml::yaml_parser_t {
        self.sys.as_mut_ptr()
    }
}

impl Drop for Parser {
    fn drop(&mut self) {
        // SAFETY: the parser was initialized in `new` and is deleted exactly once.
        unsafe { unsafe_yaml::yaml_parser_delete(self.ptr()) }
    }
}

/// The facts of one event the scan needs, copied out before the event is deleted.
struct Seen {
    kind: unsafe_yaml::yaml_event_type_t,
    line: u64,
    anchor: bool,
    tag: bool,
    /// A plain scalar the YAML 1.2 core schema resolves to null.
    null: bool,
}

/// YAML 1.2 core schema null forms of a plain scalar.
fn is_null(plain: &[u8]) -> bool {
    matches!(plain, b"" | b"~" | b"null" | b"Null" | b"NULL")
}

fn next(parser: &mut Parser) -> Result<Seen, YamlRefusal> {
    let mut event = MaybeUninit::<unsafe_yaml::yaml_event_t>::uninit();
    // SAFETY: the parser is initialized; on success `yaml_parser_parse` initializes `event`, which
    // is read only through the union arm its `type_` names and then deleted.
    unsafe {
        let parser = parser.ptr();
        if unsafe_yaml::yaml_parser_parse(parser, event.as_mut_ptr()).fail {
            return Err(YamlRefusal::Syntax);
        }
        let event = event.as_mut_ptr();
        let kind = (*event).type_;
        let null = kind == unsafe_yaml::YAML_SCALAR_EVENT
            && (*event).data.scalar.style == unsafe_yaml::YAML_PLAIN_SCALAR_STYLE
            && is_null(std::slice::from_raw_parts(
                (*event).data.scalar.value,
                (*event).data.scalar.length as usize,
            ));
        let (anchor, tag) = match kind {
            unsafe_yaml::YAML_ALIAS_EVENT => (true, false),
            unsafe_yaml::YAML_SCALAR_EVENT => (
                !(*event).data.scalar.anchor.is_null(),
                !(*event).data.scalar.tag.is_null(),
            ),
            unsafe_yaml::YAML_SEQUENCE_START_EVENT => (
                !(*event).data.sequence_start.anchor.is_null(),
                !(*event).data.sequence_start.tag.is_null(),
            ),
            unsafe_yaml::YAML_MAPPING_START_EVENT => (
                !(*event).data.mapping_start.anchor.is_null(),
                !(*event).data.mapping_start.tag.is_null(),
            ),
            _ => (false, false),
        };
        let seen = Seen {
            kind,
            line: (*event).start_mark.line + 1,
            anchor,
            tag,
            null,
        };
        unsafe_yaml::yaml_event_delete(event);
        Ok(seen)
    }
}

/// Walk the whole event stream once. `limit` bounds sequence and mapping nesting.
pub fn scan(input: &[u8], limit: usize) -> Result<(), YamlRefusal> {
    let mut parser = Parser::new(input);
    let mut depth = 0usize;
    let mut documents = 0usize;
    loop {
        let event = next(&mut parser)?;
        let line = event.line;
        match event.kind {
            unsafe_yaml::YAML_ALIAS_EVENT => return Err(YamlRefusal::Alias { line }),
            _ if event.anchor => return Err(YamlRefusal::Anchor { line }),
            _ if event.tag => return Err(YamlRefusal::Tag { line }),
            _ if event.null => return Err(YamlRefusal::Null { line }),
            unsafe_yaml::YAML_DOCUMENT_START_EVENT => {
                documents += 1;
                if documents > 1 {
                    return Err(YamlRefusal::MultipleDocuments { line });
                }
            }
            unsafe_yaml::YAML_SEQUENCE_START_EVENT | unsafe_yaml::YAML_MAPPING_START_EVENT => {
                depth += 1;
                if depth > limit {
                    return Err(YamlRefusal::TooDeep { line, limit });
                }
            }
            unsafe_yaml::YAML_SEQUENCE_END_EVENT | unsafe_yaml::YAML_MAPPING_END_EVENT => {
                depth = depth.saturating_sub(1);
            }
            unsafe_yaml::YAML_STREAM_END_EVENT => return Ok(()),
            _ => {}
        }
    }
}
