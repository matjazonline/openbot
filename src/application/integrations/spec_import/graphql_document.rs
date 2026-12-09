//! Checks that a stored GraphQL `document` is exactly the operation its metadata declares
//! (finding 02 #5).
//!
//! An operation's `read_only` flag, and with it its approval and change-watch eligibility, comes
//! from `operation_kind`. A document is therefore accepted only when it holds one operation of
//! that kind whose only root field is the declared `field_name`. Anything else, such as a
//! `mutation` labelled `query`, a second operation, a fragment or an alias, is refused rather
//! than interpreted.

use super::GraphQlOperationKind;
use crate::domain::integrations::{IntegrationError, IntegrationResult};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token<'a> {
    Name(&'a str),
    Punct(char),
    Spread,
    Literal,
}

/// The document's tokens, ignoring whitespace, commas and comments, as GraphQL does.
fn lex(document: &str) -> IntegrationResult<Vec<Token<'_>>> {
    let bytes = document.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b' ' | b'\t' | b'\n' | b'\r' | b',' => i += 1,
            b'#' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' => {
                // Compared as bytes: `i` can sit inside a multi-byte character in a string
                // (FC-P02-F6).
                let block = bytes[i..].starts_with(b"\"\"\"");
                i += if block { 3 } else { 1 };
                loop {
                    if i >= bytes.len() {
                        return Err(IntegrationError::Invalid);
                    }
                    if block && bytes[i..].starts_with(b"\"\"\"") {
                        i += 3;
                        break;
                    }
                    if !block && bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    if !block && bytes[i] == b'\n' {
                        return Err(IntegrationError::Invalid);
                    }
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                tokens.push(Token::Literal);
            }
            b'.' if bytes[i..].starts_with(b"...") => {
                tokens.push(Token::Spread);
                i += 3;
            }
            b'!' | b'$' | b'&' | b'(' | b')' | b':' | b'=' | b'@' | b'[' | b']' | b'{' | b'|'
            | b'}' => {
                tokens.push(Token::Punct(c as char));
                i += 1;
            }
            b'-' | b'0'..=b'9' => {
                i += 1;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'+' | b'-'))
                {
                    i += 1;
                }
                tokens.push(Token::Literal);
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                tokens.push(Token::Name(&document[start..i]));
            }
            _ => return Err(IntegrationError::Invalid),
        }
    }
    Ok(tokens)
}

/// Consumes a balanced `open … close` group starting at `tokens[at]`, returning the index after
/// it. A nested operation keyword cannot appear inside one, since keywords are plain names there.
fn skip_group(
    tokens: &[Token<'_>],
    at: usize,
    open: char,
    close: char,
) -> IntegrationResult<usize> {
    if tokens.get(at) != Some(&Token::Punct(open)) {
        return Err(IntegrationError::Invalid);
    }
    let mut depth = 0usize;
    for (offset, token) in tokens[at..].iter().enumerate() {
        match token {
            Token::Punct(c) if *c == open => depth += 1,
            Token::Punct(c) if *c == close => {
                depth -= 1;
                if depth == 0 {
                    return Ok(at + offset + 1);
                }
            }
            _ => {}
        }
    }
    Err(IntegrationError::Invalid)
}

/// Accepts `kind [Name] [(variables)] { field_name [(arguments)] [{ selection }] }` and nothing
/// else: one operation of the declared kind whose only root field is `field_name`.
pub(crate) fn validate_graphql_document(
    document: &str,
    kind: GraphQlOperationKind,
    field_name: &str,
) -> IntegrationResult<()> {
    let tokens = lex(document)?;
    let keyword = match kind {
        GraphQlOperationKind::Query => "query",
        GraphQlOperationKind::Mutation => "mutation",
    };
    let mut at = 0;
    if tokens.first() != Some(&Token::Name(keyword)) {
        return Err(IntegrationError::Invalid);
    }
    at += 1;
    if matches!(tokens.get(at), Some(Token::Name(_))) {
        at += 1;
    }
    if tokens.get(at) == Some(&Token::Punct('(')) {
        at = skip_group(&tokens, at, '(', ')')?;
    }
    // The root selection set: exactly the declared field, unaliased.
    if tokens.get(at) != Some(&Token::Punct('{')) {
        return Err(IntegrationError::Invalid);
    }
    at += 1;
    if tokens.get(at) != Some(&Token::Name(field_name)) {
        return Err(IntegrationError::Invalid);
    }
    at += 1;
    if tokens.get(at) == Some(&Token::Punct('(')) {
        at = skip_group(&tokens, at, '(', ')')?;
    }
    if tokens.get(at) == Some(&Token::Punct('{')) {
        let end = skip_group(&tokens, at, '{', '}')?;
        // A fragment spread needs a fragment definition, which a document may not carry.
        if tokens[at..end].contains(&Token::Spread) {
            return Err(IntegrationError::Invalid);
        }
        at = end;
    }
    if tokens.get(at) != Some(&Token::Punct('}')) || at + 1 != tokens.len() {
        return Err(IntegrationError::Invalid);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUERY: GraphQlOperationKind = GraphQlOperationKind::Query;
    const MUTATION: GraphQlOperationKind = GraphQlOperationKind::Mutation;

    /// Finding 02 #5: a document is exactly one operation of the declared kind on the declared
    /// root field; a mutation labelled as a query, and every way of smuggling a second root
    /// field or operation in, is refused.
    #[test]
    fn graphql_document_must_be_one_operation_of_its_declared_kind() {
        for (document, kind, field) in [
            ("query users { users { id name } }", QUERY, "users"),
            (
                "query user($id: ID!) { user(id: $id) { id } }",
                QUERY,
                "user",
            ),
            ("query viewer { viewer }", QUERY, "viewer"),
            (
                "mutation createIssue($input: IssueInput!) { createIssue(input: $input) { id } }",
                MUTATION,
                "createIssue",
            ),
            (
                "query search($q: String = \"a } b\") { search(q: $q) { __typename } } # done",
                QUERY,
                "search",
            ),
            (
                "query search($q: String = \"\"\"café } \"\"\") { search(q: $q) } # é",
                QUERY,
                "search",
            ),
            (
                "query search($q: String = \"naïve\") { search(q: $q) }",
                QUERY,
                "search",
            ),
        ] {
            assert_eq!(
                validate_graphql_document(document, kind, field),
                Ok(()),
                "{document}"
            );
        }
        for (document, kind, field) in [
            ("mutation deleteAll { deleteAll }", QUERY, "deleteAll"),
            ("query users { users { id } }", MUTATION, "users"),
            ("{ users { id } }", QUERY, "users"),
            ("query users { users { id } deleteAll }", QUERY, "users"),
            ("query users { all: users { id } }", QUERY, "users"),
            (
                "query users { users { id } } mutation x { deleteAll }",
                QUERY,
                "users",
            ),
            (
                "query users { users { ...F } } fragment F on User { id }",
                QUERY,
                "users",
            ),
            ("query users { users { ...F } }", QUERY, "users"),
            ("subscription users { users { id } }", QUERY, "users"),
            ("query users { other { id } }", QUERY, "users"),
            ("query users { users { id }", QUERY, "users"),
            ("query users { users(q: \"unterminated) }", QUERY, "users"),
            ("query users @skip(if: true) { users }", QUERY, "users"),
            ("query usérs { users }", QUERY, "users"),
            ("query users { users(q: \"\"\"é) }", QUERY, "users"),
        ] {
            assert_eq!(
                validate_graphql_document(document, kind, field),
                Err(IntegrationError::Invalid),
                "{document}"
            );
        }
    }
}
