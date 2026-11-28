//! Whom an accepted room message addresses (plan 09 p02, gate 09R-P02-D1).
//!
//! Pure rules, no I/O: which `@handle` tokens a sender actually wrote, whether a product write's
//! structured mention spans are well formed, and how mentions and an explicit reply combine into
//! the bounded, ordered list of addressed room members. The application supplies the roster it read
//! and the reply parent it resolved; the commit stores the result immutably against the message's
//! association with that room.

use std::borrow::Cow;

use crate::entities::transport::PrincipalId;

/// At most this many distinct members one message addresses; more is refused, never truncated.
pub const MAX_ROOM_ADDRESSEES: usize = 16;
/// At most this many `@` tokens are read from one body; a body with more is not guessed at.
pub const MAX_MENTION_CANDIDATES: usize = 64;

/// Who produced the message, derived from authenticated commit facts only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressingOrigin {
    Human,
    Agent,
    System,
}

impl AddressingOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::System => "system",
        }
    }
}

/// Where the explicit mentions came from, recorded even when nobody is addressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MentionSource {
    /// Principal ids from the product composer (or, from p03, an agent's structured recipients).
    Structured,
    /// `@slug` tokens read from the authored part of an email.
    Text,
    /// An email whose authored part could not be separated safely: no automatic mentions.
    TextUnseparable,
    /// No mention source applies (a plain product write, an agent or system message).
    None,
}

impl MentionSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Structured => "structured",
            Self::Text => "text",
            Self::TextUnseparable => "text_unseparable",
            Self::None => "none",
        }
    }
}

/// Why a member is addressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressReason {
    Mention,
    Reply,
}

impl AddressReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mention => "mention",
            Self::Reply => "reply",
        }
    }
}

/// The text an email adapter allows mentions to be read from (09R-P02-D1 r2 F2).
///
/// Produced by the adapter that still sees the message's parts: for mail with an HTML part, its
/// rendering with code, preformatted and quoted markup removed; for text-only mail, the text part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionBody {
    Authored(String),
    Unseparable,
}

/// The candidate handles a sender wrote, lowercased, deduplicated in first-occurrence order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthoredMentions {
    Tokens(Vec<String>),
    Unseparable,
}

/// The authored handles in `body`: everything from the first quote marker on (a `>` line, an
/// "On … wrote:" attribution, an original-message or forward rule, a `From:`/`Sent:` header block,
/// including the `**From:**` an HTML rendering makes of a bold one), everything after a `-- `
/// signature delimiter, fenced code (```` ``` ```` or `~~~`) and inline backtick spans are not
/// authored text.
///
/// Not recognized (intended, pinned by tests): a signature without the delimiter, indented code
/// blocks, and a quote with neither a marker line nor `>` prefixes. Authored text after the first
/// `>` line (an interleaved reply) is cut with the quote.
pub fn authored_mention_tokens(body: &MentionBody) -> AuthoredMentions {
    let MentionBody::Authored(text) = body else {
        return AuthoredMentions::Unseparable;
    };
    let unemphasized: Vec<Cow<'_, str>> = text.lines().map(unemphasized_field).collect();
    let authored = super::quoted_text::strip_quote_markers(&unemphasized.join("\n"));
    let mut tokens: Vec<String> = Vec::new();
    let mut candidates = 0usize;
    let mut fenced = false;
    let lines: Vec<&str> = authored.lines().collect();
    for (number, line) in lines.iter().copied().enumerate() {
        if opens_header_block(line, lines.get(number + 1).copied()) {
            break;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if line.trim_end() == "--" && line.starts_with("--") {
            break;
        }
        if trimmed.starts_with('>') {
            continue;
        }
        for segment in outside_code_spans(line) {
            for token in segment_tokens(segment) {
                candidates += 1;
                if candidates > MAX_MENTION_CANDIDATES {
                    return AuthoredMentions::Unseparable;
                }
                if !tokens.contains(&token) {
                    tokens.push(token);
                }
            }
        }
    }
    AuthoredMentions::Tokens(tokens)
}

/// The header fields a quoting client pastes above the original message.
const HEADER_FIELDS: [&str; 6] = ["from:", "sent:", "date:", "to:", "cc:", "subject:"];

/// A header field line with its Markdown emphasis removed (`**From:** Ann` → `From: Ann`), as the
/// HTML rendering writes Outlook's `<b>From:</b>`; any other line unchanged.
fn unemphasized_field(line: &str) -> Cow<'_, str> {
    let trimmed = line.trim_start();
    let bare = trimmed.trim_start_matches(['*', '_']);
    if bare.len() == trimmed.len() {
        return Cow::Borrowed(line);
    }
    let lower = bare.to_lowercase();
    let Some(field) = HEADER_FIELDS
        .iter()
        .find(|field| lower.starts_with(**field))
    else {
        return Cow::Borrowed(line);
    };
    let (name, rest) = bare.split_at(field.len());
    Cow::Owned(format!("{name}{}", rest.trim_start_matches(['*', '_'])))
}

/// A pasted header block spread over lines (`From:` then `Sent:`/`Date:`/`To:`/`Subject:`), as
/// Outlook quotes; the shared one-line marker rule only sees it when the fields share a line.
fn opens_header_block(line: &str, next: Option<&str>) -> bool {
    let field = |text: &str, names: &[&str]| {
        let lower = text.trim().to_lowercase();
        names.iter().any(|name| lower.starts_with(name))
    };
    field(line, &["from:"])
        && next.is_some_and(|next| field(next, &["sent:", "date:", "to:", "subject:"]))
}

/// The parts of `line` outside inline code spans: a run of N backticks opens a span that the next
/// run of exactly N backticks closes (CommonMark); an unclosed run is literal text. Linear: each run
/// learns the next run of its length in one backward pass.
fn outside_code_spans(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let length = bytes[index..].iter().take_while(|b| **b == b'`').count();
            runs.push((index, length));
            index += length;
        } else {
            index += 1;
        }
    }
    let mut next_same = vec![None; runs.len()];
    let mut latest: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (position, (_, length)) in runs.iter().enumerate().rev() {
        next_same[position] = latest.insert(*length, position);
    }
    let mut parts = Vec::new();
    let (mut start, mut run) = (0usize, 0usize);
    while run < runs.len() {
        match next_same[run] {
            Some(close) => {
                parts.push(&line[start..runs[run].0]);
                start = runs[close].0 + runs[close].1;
                run = close + 1;
            }
            None => run += 1,
        }
    }
    parts.push(&line[start..]);
    parts
}

/// `@token` runs in one segment, with `body_mentions_slug`'s boundary rule: the `@` must not follow
/// a slug character (so `a@b` is an address, not a mention) and the token is the maximal run.
fn segment_tokens(segment: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut previous: Option<char> = None;
    for (index, ch) in segment.char_indices() {
        if ch == '@' && !previous.is_some_and(is_slug_token_char) {
            let rest = &segment[index + 1..];
            let length = rest
                .char_indices()
                .find(|(_, next)| !is_slug_token_char(*next))
                .map_or(rest.len(), |(end, _)| end);
            if length > 0 {
                found.push(rest[..length].to_ascii_lowercase());
            }
        }
        previous = Some(ch);
    }
    found
}

const fn is_slug_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

/// One structured mention from the product composer: a byte span of the submitted body and the
/// principal the picker resolved it to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct MentionSpan {
    pub start: usize,
    pub end: usize,
    pub principal: PrincipalId,
}

/// The principals named by well-formed spans, in first-span order and without duplicates.
///
/// All or nothing: a span out of bounds, off a UTF-8 boundary, overlapping or out of order, whose
/// text is not `@` + the principal's current handle, or naming a non-member refuses the write; so
/// do more than [`MAX_ROOM_ADDRESSEES`] distinct principals. `handle_of` answers a current member's
/// handle and `None` for anyone else.
pub fn resolve_mention_spans(
    body: &str,
    spans: &[MentionSpan],
    handle_of: impl Fn(PrincipalId) -> Option<String>,
) -> Result<Vec<PrincipalId>, String> {
    if spans.len() > MAX_MENTION_CANDIDATES {
        return Err(format!(
            "A message carries at most {MAX_MENTION_CANDIDATES} mentions."
        ));
    }
    let mut named = Vec::new();
    let mut previous_end = 0usize;
    for span in spans {
        if span.start >= span.end
            || span.end > body.len()
            || span.start < previous_end
            || !body.is_char_boundary(span.start)
            || !body.is_char_boundary(span.end)
        {
            return Err("A mention does not mark a part of the message.".into());
        }
        previous_end = span.end;
        let Some(handle) = handle_of(span.principal) else {
            return Err("A mentioned principal is not a member of this room.".into());
        };
        if !body[span.start..span.end].eq_ignore_ascii_case(&format!("@{handle}")) {
            return Err("A mention no longer matches the member's handle.".into());
        }
        if !named.contains(&span.principal) {
            named.push(span.principal);
        }
    }
    if named.len() > MAX_ROOM_ADDRESSEES {
        return Err(too_many());
    }
    Ok(named)
}

/// Spans the product computed on the text it submitted, moved onto the stored body. Storing only
/// removes characters (`unicode_sanitization`), so each offset moves left by the bytes removed
/// before it. An offset off a character boundary of the submitted text is refused; a span that no
/// longer marks its handle is refused by [`resolve_mention_spans`].
pub fn sanitized_mention_spans(
    submitted: &str,
    spans: &[MentionSpan],
) -> Result<Vec<MentionSpan>, String> {
    if spans.len() > MAX_MENTION_CANDIDATES {
        return Err(format!(
            "A message carries at most {MAX_MENTION_CANDIDATES} mentions."
        ));
    }
    // (offset of a removed character, bytes removed up to and including it)
    let mut removed: Vec<(usize, usize)> = Vec::new();
    let mut total = 0usize;
    for (offset, character) in submitted.char_indices() {
        if super::unicode_sanitization::is_invisible_or_malicious_unicode(character) {
            total += character.len_utf8();
            removed.push((offset, total));
        }
    }
    let shift = |offset: usize| {
        if !submitted.is_char_boundary(offset) {
            return Err("A mention does not mark a part of the message.".to_string());
        }
        let before = removed.partition_point(|(at, _)| *at < offset);
        Ok(offset - before.checked_sub(1).map_or(0, |last| removed[last].1))
    };
    spans
        .iter()
        .map(|span| {
            Ok(MentionSpan {
                start: shift(span.start)?,
                end: shift(span.end)?,
                principal: span.principal,
            })
        })
        .collect()
}

fn too_many() -> String {
    format!("A room message addresses at most {MAX_ROOM_ADDRESSEES} members.")
}

/// A current room member as addressing reads it: its handle and the settings revision the commit
/// rechecks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterHandle {
    pub principal: PrincipalId,
    pub handle: String,
    pub settings_revision: i64,
}

/// The explicit mentions of one message, before they are combined with its reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplicitMentions {
    /// Spans already checked by [`resolve_mention_spans`].
    Structured(Vec<PrincipalId>),
    Text(AuthoredMentions),
    None,
}

/// One addressed member, with the revision the commit must still find.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomAddressee {
    pub principal: PrincipalId,
    pub reason: AddressReason,
    pub settings_revision: i64,
}

/// Whom one message addresses in one room, and where its mentions came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAddressing {
    pub source: MentionSource,
    pub addressees: Vec<RoomAddressee>,
}

impl RoomAddressing {
    /// A message that names nobody (agent and system messages in p02, desks never get one).
    pub const fn none() -> Self {
        Self {
            source: MentionSource::None,
            addressees: Vec::new(),
        }
    }
}

/// Combine a human message's explicit mentions and explicit reply into its addressees.
///
/// Explicit mentions take precedence; with none resolved, an explicit reply addresses its parent's
/// author when they are still a member. The author is never their own addressee. Unknown text
/// handles stay text. Agent and system messages do not come here: they never address implicitly.
pub fn address_human_message(
    author: Option<PrincipalId>,
    mentions: ExplicitMentions,
    reply_parent_author: Option<PrincipalId>,
    roster: &[RosterHandle],
) -> Result<RoomAddressing, String> {
    let member = |principal: PrincipalId| roster.iter().find(|entry| entry.principal == principal);
    let (source, named): (MentionSource, Vec<PrincipalId>) = match mentions {
        ExplicitMentions::Structured(principals) => (MentionSource::Structured, principals),
        ExplicitMentions::Text(AuthoredMentions::Unseparable) => {
            (MentionSource::TextUnseparable, Vec::new())
        }
        ExplicitMentions::Text(AuthoredMentions::Tokens(tokens)) => {
            let mut named = Vec::new();
            for token in tokens {
                if let Some(entry) = roster
                    .iter()
                    .find(|entry| entry.handle.eq_ignore_ascii_case(&token))
                    && !named.contains(&entry.principal)
                {
                    named.push(entry.principal);
                }
            }
            (MentionSource::Text, named)
        }
        ExplicitMentions::None => (MentionSource::None, Vec::new()),
    };
    let named: Vec<PrincipalId> = named
        .into_iter()
        .filter(|principal| Some(*principal) != author)
        .collect();
    if named.len() > MAX_ROOM_ADDRESSEES {
        return Err(too_many());
    }
    let mut addressees = Vec::new();
    for principal in named {
        let Some(entry) = member(principal) else {
            return Err("A mentioned principal is not a member of this room.".into());
        };
        addressees.push(RoomAddressee {
            principal,
            reason: AddressReason::Mention,
            settings_revision: entry.settings_revision,
        });
    }
    if addressees.is_empty()
        && let Some(parent) = reply_parent_author
        && Some(parent) != author
        && let Some(entry) = member(parent)
    {
        addressees.push(RoomAddressee {
            principal: parent,
            reason: AddressReason::Reply,
            settings_revision: entry.settings_revision,
        });
    }
    Ok(RoomAddressing { source, addressees })
}

#[cfg(test)]
#[path = "room_addressing_tests.rs"]
mod tests;
