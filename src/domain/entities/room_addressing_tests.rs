//! `room_mention_parse_`: which handles a sender wrote, structured span checks, and how mentions
//! and replies combine (09R-P02-D1).
use super::*;
use uuid::Uuid;

fn authored(text: &str) -> AuthoredMentions {
    authored_mention_tokens(&MentionBody::Authored(text.into()))
}

fn tokens(text: &str) -> Vec<String> {
    match authored(text) {
        AuthoredMentions::Tokens(tokens) => tokens,
        AuthoredMentions::Unseparable => panic!("separable: {text}"),
    }
}

fn principal() -> PrincipalId {
    PrincipalId::new(Uuid::new_v4())
}

fn roster(entries: &[(PrincipalId, &str)]) -> Vec<RosterHandle> {
    entries
        .iter()
        .enumerate()
        .map(|(index, (principal, handle))| RosterHandle {
            principal: *principal,
            handle: (*handle).into(),
            settings_revision: index as i64 + 1,
        })
        .collect()
}

#[test]
fn room_mention_parse_token_boundaries_punctuation_and_case() {
    assert_eq!(
        tokens("@Researcher check, then @writer-2. Thanks @Ops!"),
        vec!["researcher", "writer-2", "ops"]
    );
    // An email address is not a mention; `@` must not follow a handle character.
    assert_eq!(tokens("mail ann@example.com or @ann"), vec!["ann"]);
    // The token is the maximal handle run.
    assert_eq!(
        tokens("@supporting (@support)"),
        vec!["supporting", "support"]
    );
    assert!(tokens("a lone @ sign, @[brackets]").is_empty());
}

#[test]
fn room_mention_parse_duplicates_keep_first_order() {
    assert_eq!(tokens("@b @a @B @a"), vec!["b", "a"]);
}

#[test]
fn room_mention_parse_unicode_text_around_handles() {
    assert_eq!(tokens("Grüße @zoë-ops und @émile"), vec!["zo"]);
    assert_eq!(tokens("日本語 @team 日本語"), vec!["team"]);
}

#[test]
fn room_mention_parse_excludes_quotes_signatures_and_code() {
    let body = "Hi @ann\n\
                `@inline` and ``@also``?\n\
                ```\n@fenced\n```\n\
                ~~~\n@tilde\n~~~\n\
                > @quoted\n\
                -- \n@signature\n";
    assert_eq!(tokens(body), vec!["ann"]);
    let reply = "Sure @bob\n\nOn Mon, 1 Jan 2026, Ann wrote:\n@carol earlier";
    assert_eq!(tokens(reply), vec!["bob"]);
    let outlook = "Thanks @bob\nFrom: Ann\nSent: Monday\n@carol";
    assert_eq!(tokens(outlook), vec!["bob"]);
    // The HTML rendering of Outlook's bold header block (OWA after a rule, desktop without one).
    let owa = "Thanks @alice\n\n* * *\n\n**From:** Bob <bob@x.test>  \n**Sent:** Monday  \n\
               **To:** Team\n\n@carol earlier";
    assert_eq!(tokens(owa), vec!["alice"]);
    let desktop = "Thanks @alice\n\n__From:__ Bob\n__Sent:__ Monday\n\n@carol earlier";
    assert_eq!(tokens(desktop), vec!["alice"]);
    // Emphasis alone is not a quote: an authored bold line keeps its mention.
    assert_eq!(
        tokens("**Fromage** for @dan\n**To do:** @erin"),
        vec!["dan", "erin"]
    );
    // Inline code: an unclosed run is literal, a run closes only on its own length.
    assert_eq!(tokens("`` ` @in `` @out ``` @open"), vec!["out", "open"]);
}

#[test]
fn room_mention_parse_known_limits_are_read_as_authored() {
    // S1: a signature without the delimiter, an indented code block and an unmarked quote are
    // read as authored text.
    assert_eq!(
        tokens("Best,\nAnn @ops\n\n    @indented\nAnn said @carol"),
        vec!["ops", "indented", "carol"]
    );
    // An interleaved reply loses its authored text after the first `>` line (fail-closed).
    assert_eq!(tokens("@ann first\n> question\n@bob answer"), vec!["ann"]);
}

#[test]
fn room_mention_parse_structured_spans_follow_the_stored_body() {
    use crate::entities::unicode_sanitization::sanitize_invisible_unicode;
    let ann = principal();
    let handle_of = |id: PrincipalId| (id == ann).then(|| "ann".to_string());
    // A variation selector (❤️, ⚠️) and a ZWJ sequence are removed when the body is stored.
    for submitted in [
        "Thanks \u{2764}\u{FE0F} @ann",
        "\u{26A0}\u{FE0F} family \u{1F468}\u{200D}\u{1F469} @ann",
    ] {
        let at = submitted.find("@ann").unwrap();
        let spans = [MentionSpan {
            start: at,
            end: at + 4,
            principal: ann,
        }];
        let stored = sanitize_invisible_unicode(submitted);
        assert_ne!(stored.len(), submitted.len(), "{submitted}");
        assert!(resolve_mention_spans(&stored, &spans, handle_of).is_err());
        let moved = sanitized_mention_spans(submitted, &spans).unwrap();
        assert_eq!(
            resolve_mention_spans(&stored, &moved, handle_of),
            Ok(vec![ann])
        );
    }
    // An offset inside a character of the submitted text is refused.
    let submitted = "\u{2764}\u{FE0F} @ann";
    assert!(
        sanitized_mention_spans(
            submitted,
            &[MentionSpan {
                start: 1,
                end: 5,
                principal: ann
            }]
        )
        .is_err()
    );
    // Clean text keeps its offsets.
    let clean = [MentionSpan {
        start: 3,
        end: 7,
        principal: ann,
    }];
    assert_eq!(
        sanitized_mention_spans("hi @ann", &clean).unwrap(),
        clean.to_vec()
    );
}

#[test]
fn room_mention_parse_unseparable_and_candidate_bound() {
    assert_eq!(
        authored_mention_tokens(&MentionBody::Unseparable),
        AuthoredMentions::Unseparable
    );
    let many: String = (0..=MAX_MENTION_CANDIDATES)
        .map(|index| format!("@m{index} "))
        .collect();
    assert_eq!(authored(&many), AuthoredMentions::Unseparable);
    let enough: String = (0..MAX_MENTION_CANDIDATES)
        .map(|index| format!("@m{index} "))
        .collect();
    assert_eq!(tokens(&enough).len(), MAX_MENTION_CANDIDATES);
}

#[test]
fn room_mention_parse_structured_spans_all_or_nothing() {
    let (ann, bob, stranger) = (principal(), principal(), principal());
    let handle_of = |id: PrincipalId| {
        if id == ann {
            Some("ann".to_string())
        } else if id == bob {
            Some("bob".to_string())
        } else {
            None
        }
    };
    let body = "héllo @Ann and @bob, @ann again";
    let ann_at = body.find("@Ann").unwrap();
    let bob_at = body.find("@bob").unwrap();
    let again = body.rfind("@ann").unwrap();
    let span = |start: usize, len: usize, principal| MentionSpan {
        start,
        end: start + len,
        principal,
    };
    assert_eq!(
        resolve_mention_spans(
            body,
            &[
                span(ann_at, 4, ann),
                span(bob_at, 4, bob),
                span(again, 4, ann)
            ],
            handle_of
        ),
        Ok(vec![ann, bob])
    );
    for refused in [
        vec![span(ann_at, 4, bob)],                           // wrong handle
        vec![span(ann_at, 3, ann)],                           // short span
        vec![span(1, 2, ann)],                                // not a char boundary (é)
        vec![span(body.len() - 1, 4, ann)],                   // out of bounds
        vec![span(bob_at, 4, bob), span(ann_at, 4, ann)],     // out of order
        vec![span(ann_at, 4, ann), span(ann_at + 2, 4, ann)], // overlapping
        vec![span(ann_at, 4, stranger)],                      // not a member
    ] {
        assert!(
            resolve_mention_spans(body, &refused, handle_of).is_err(),
            "{refused:?}"
        );
    }
}

#[test]
fn room_mention_parse_overflow_refuses_never_truncates() {
    let members: Vec<PrincipalId> = (0..=MAX_ROOM_ADDRESSEES).map(|_| principal()).collect();
    let handles: Vec<String> = (0..members.len())
        .map(|index| format!("m{index}"))
        .collect();
    let body: String = handles.iter().map(|handle| format!("@{handle} ")).collect();
    let mut spans = Vec::new();
    let mut offset = 0;
    for (member, handle) in members.iter().zip(&handles) {
        spans.push(MentionSpan {
            start: offset,
            end: offset + handle.len() + 1,
            principal: *member,
        });
        offset += handle.len() + 2;
    }
    let handle_of = |id: PrincipalId| {
        members
            .iter()
            .position(|member| *member == id)
            .map(|index| handles[index].clone())
    };
    assert!(resolve_mention_spans(&body, &spans, handle_of).is_err());
    let entries: Vec<_> = members
        .iter()
        .zip(&handles)
        .map(|(member, handle)| (*member, handle.as_str()))
        .collect();
    let text = address_human_message(
        None,
        ExplicitMentions::Text(authored(&body)),
        None,
        &roster(&entries),
    );
    assert!(
        text.is_err(),
        "17 resolved text mentions refuse the message"
    );
}

#[test]
fn room_mention_parse_unknown_handles_stay_text_and_self_is_dropped() {
    let (ann, bob) = (principal(), principal());
    let members = roster(&[(ann, "ann"), (bob, "bob")]);
    let addressing = address_human_message(
        Some(ann),
        ExplicitMentions::Text(authored("@ann @nobody @Bob")),
        None,
        &members,
    )
    .unwrap();
    assert_eq!(addressing.source, MentionSource::Text);
    assert_eq!(
        addressing.addressees,
        vec![RoomAddressee {
            principal: bob,
            reason: AddressReason::Mention,
            settings_revision: 2,
        }]
    );
}

#[test]
fn room_mention_parse_mentions_take_precedence_over_reply() {
    let (ann, bob, carol, gone) = (principal(), principal(), principal(), principal());
    let members = roster(&[(ann, "ann"), (bob, "bob"), (carol, "carol")]);
    let mentioned = address_human_message(
        Some(ann),
        ExplicitMentions::Structured(vec![carol]),
        Some(bob),
        &members,
    )
    .unwrap();
    assert_eq!(mentioned.addressees.len(), 1);
    assert_eq!(mentioned.addressees[0].principal, carol);
    let replied =
        address_human_message(Some(ann), ExplicitMentions::None, Some(bob), &members).unwrap();
    assert_eq!(replied.source, MentionSource::None);
    assert_eq!(replied.addressees[0].reason, AddressReason::Reply);
    assert_eq!(replied.addressees[0].principal, bob);
    // Only a self mention resolves: the reply still applies.
    let self_only = address_human_message(
        Some(ann),
        ExplicitMentions::Text(authored("note to @ann")),
        Some(bob),
        &members,
    )
    .unwrap();
    assert_eq!(self_only.addressees[0].principal, bob);
    // Replying to oneself or to a former member addresses nobody.
    for parent in [ann, gone] {
        assert!(
            address_human_message(Some(ann), ExplicitMentions::None, Some(parent), &members)
                .unwrap()
                .addressees
                .is_empty()
        );
    }
    // An unseparable email still honours its reply.
    let unseparable = address_human_message(
        Some(ann),
        ExplicitMentions::Text(AuthoredMentions::Unseparable),
        Some(bob),
        &members,
    )
    .unwrap();
    assert_eq!(unseparable.source, MentionSource::TextUnseparable);
    assert_eq!(unseparable.addressees[0].principal, bob);
}
