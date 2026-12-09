//! One-time chat identity link codes (finding 01 #2).
//!
//! A company member links a chat account (a Slack user, a Teams user, a WhatsApp number) by
//! sending a code, which only their authenticated session was shown, from that account to the bot
//! in a 1:1 conversation. The provider authenticates who sent it, which is the proof of control a
//! typed account ID never gave.
//!
//! The code is a bearer secret for ten minutes, so it is never logged (`Debug` is redacted) and
//! only its SHA-256 digest is stored. Its shape is distinctive (`LINK-XXXXX-XXXXX`, Crockford
//! base32) so that any message carrying one can be recognised and the code burned before the
//! message is stored where others can read it. Recognition and redemption share one parser, so
//! every spelling that can be redeemed is also caught by the scan.

use std::fmt;

use sha2::{Digest, Sha256};

/// How long an issued code can be redeemed.
pub const IDENTITY_LINK_CODE_TTL_SECS: i64 = 10 * 60;

const PREFIX: &str = "LINK";
const GROUP_LEN: usize = 5;
const GROUPS: usize = 2;
/// Crockford base32: no I, L, O or U, so a code read aloud or retyped stays unambiguous.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A canonical link code, `LINK-XXXXX-XXXXX`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct IdentityLinkCode(String);

impl IdentityLinkCode {
    /// A code from 50 random bits (the low bits of `random`).
    pub fn from_random(random: u64) -> Self {
        let mut symbols = String::with_capacity(GROUP_LEN * GROUPS);
        for index in 0..GROUP_LEN * GROUPS {
            let value = (random >> (5 * index)) & 0x1f;
            symbols.push(char::from(ALPHABET[value as usize]));
        }
        let (first, second) = symbols.split_at(GROUP_LEN);
        Self(format!("{PREFIX}-{first}-{second}"))
    }

    /// Parses one token. Case does not matter, and Crockford's aliases (`I`/`L` for `1`, `O` for
    /// `0`) are accepted; anything else that is not exactly a code is refused.
    pub fn parse(token: &str) -> Option<Self> {
        let mut parts = token.split('-');
        let prefix = parts.next()?;
        if !prefix.eq_ignore_ascii_case(PREFIX) {
            return None;
        }
        let mut canonical = String::from(PREFIX);
        for _ in 0..GROUPS {
            let group = parts.next()?;
            if group.len() != GROUP_LEN {
                return None;
            }
            canonical.push('-');
            for symbol in group.chars() {
                canonical.push(canonical_symbol(symbol)?);
            }
        }
        if parts.next().is_some() {
            return None;
        }
        Some(Self(canonical))
    }

    /// Every code in `text`, in order, wherever it sits: inside markup, a sentence, or glued to
    /// other characters (`code-LINK-…`, `xLINK-…-`). A person reads it in all of those, so all of
    /// them are found; a false match costs nothing, because only a digest of an open challenge
    /// is acted on.
    pub fn scan(text: &str) -> Vec<Self> {
        const CODE_LEN: usize = PREFIX.len() + GROUPS * (GROUP_LEN + 1);
        text.char_indices()
            .filter_map(|(start, _)| text.get(start..start + CODE_LEN))
            .filter(|window| {
                window
                    .get(..=PREFIX.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case("LINK-"))
            })
            .filter_map(Self::parse)
            .collect()
    }

    /// The code when `text` is nothing but one code, give or take whitespace and markup
    /// punctuation. This is the only shape that is redeemed; a code inside a sentence is not.
    /// Tags (`<p>`, Slack's `<@U…>`) are markup here too.
    pub fn sole(text: &str) -> Option<Self> {
        let text = without_tags(text);
        let tokens: Vec<&str> = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|token| !token.is_empty())
            .collect();
        let [token] = tokens.as_slice() else {
            return None;
        };
        let rest_is_markup = text
            .chars()
            .filter(|c| !(c.is_ascii_alphanumeric() || *c == '-'))
            .all(|c| c.is_whitespace() || "*_~`'\"<>()[]{}.:!/".contains(c));
        if !rest_is_markup {
            return None;
        }
        Self::parse(token)
    }

    /// The canonical text, to show the member once.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Lowercase hex SHA-256 of the canonical text: the only form ever stored.
    pub fn digest_hex(&self) -> String {
        Sha256::digest(self.0.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

impl fmt::Debug for IdentityLinkCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("IdentityLinkCode(<redacted>)")
    }
}

/// `text` with every `<…>` span removed.
fn without_tags(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match (in_tag, c) {
            (false, '<') => in_tag = true,
            (true, '>') => {
                in_tag = false;
                kept.push(' ');
            }
            (false, other) => kept.push(other),
            (true, _) => {}
        }
    }
    kept
}

fn canonical_symbol(symbol: char) -> Option<char> {
    let upper = symbol.to_ascii_uppercase();
    let mapped = match upper {
        'I' | 'L' => '1',
        'O' => '0',
        other => other,
    };
    ALPHABET
        .contains(&u8::try_from(mapped).ok()?)
        .then_some(mapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_codes_round_trip_and_digest_canonically() {
        let code = IdentityLinkCode::from_random(0x0003_ffff_ffff_ffff);
        assert_eq!(code.as_str().len(), "LINK-XXXXX-XXXXX".len());
        let retyped = code.as_str().to_ascii_lowercase();
        assert_eq!(IdentityLinkCode::parse(&retyped), Some(code.clone()));
        assert_eq!(code.digest_hex().len(), 64);
        assert_eq!(format!("{code:?}"), "IdentityLinkCode(<redacted>)");
    }

    #[test]
    fn crockford_aliases_parse_to_the_same_code() {
        let canonical = IdentityLinkCode::parse("LINK-10ABC-DEF01").unwrap();
        assert_eq!(IdentityLinkCode::parse("link-loabc-def0i"), Some(canonical));
        assert_eq!(
            IdentityLinkCode::parse("LINK-1UABC-DEF01"),
            None,
            "U is not a symbol"
        );
        assert_eq!(IdentityLinkCode::parse("LINK-10ABC-DEF0"), None);
        assert_eq!(IdentityLinkCode::parse("LINK-10ABC-DEF01-X"), None);
    }

    #[test]
    fn scan_finds_codes_inside_markup_and_sentences() {
        let text = "my code is *link-10abc-def01*, and <p>LINK-22222-33333</p>.";
        let found: Vec<String> = IdentityLinkCode::scan(text)
            .iter()
            .map(|code| code.as_str().to_string())
            .collect();
        assert_eq!(found, vec!["LINK-10ABC-DEF01", "LINK-22222-33333"]);
    }

    #[test]
    fn scan_finds_codes_glued_to_other_text() {
        let text = "code-link-10abc-def01- and xLINK-22222-33333y, ünicode LINK-44444-55555é";
        let found: Vec<String> = IdentityLinkCode::scan(text)
            .iter()
            .map(|code| code.as_str().to_string())
            .collect();
        assert_eq!(
            found,
            vec!["LINK-10ABC-DEF01", "LINK-22222-33333", "LINK-44444-55555"]
        );
        assert!(IdentityLinkCode::scan("LINK-1234-56789 LINK-").is_empty());
    }

    #[test]
    fn only_a_message_that_is_just_the_code_is_redeemable() {
        assert!(IdentityLinkCode::sole("  `LINK-10ABC-DEF01`\n").is_some());
        assert!(IdentityLinkCode::sole("<p>link-10abc-def01</p>").is_some());
        assert!(IdentityLinkCode::sole("<@U0BOT> LINK-10ABC-DEF01").is_some());
        assert!(IdentityLinkCode::sole("code LINK-10ABC-DEF01").is_none());
        assert!(IdentityLinkCode::sole("LINK-10ABC-DEF01 LINK-22222-33333").is_none());
        assert!(IdentityLinkCode::sole("").is_none());
    }
}
