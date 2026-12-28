use super::*;

pub(super) fn text(max: usize) -> Value {
    json!({"type":"string","minLength":1,"maxLength":max})
}
pub(super) fn identifier() -> Value {
    json!({"type":"string","minLength":1,"maxLength":MAX_IDENTIFIER,"pattern":"^[A-Za-z0-9][A-Za-z0-9_.-]*$"})
}
pub(super) fn integer(max: usize) -> Value {
    json!({"type":"integer","minimum":1,"maximum":max})
}
pub(super) fn array(items: Value, min: usize, max: usize) -> Value {
    json!({"type":"array","items":items,"minItems":min,"maxItems":max})
}
pub(super) fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
/// A literal unit selector, or a captured agent key. Runtime namespace authority
/// comes from the admission snapshot.
pub(super) fn scope() -> Value {
    json!({"oneOf":[
        object(json!({"unit":{"enum":["own","root"]}}), &["unit"]),
        object(json!({"agent":identifier()}), &["agent"])
    ]})
}
/// One loaded memory (E4): level-aware, with its revision; no namespace or tenant identity.
pub(super) fn memory_item() -> Value {
    object(
        json!({"id":uuid(),"scope":{"type":"string","maxLength":71},"kind":{"type":"string","maxLength":32},
            "title":{"type":"string","maxLength":256},"content":{"type":"string","maxLength":MAX_TEXT},
            "occurred_at":{"type":"string","format":"date-time","maxLength":MAX_DEADLINE},
            "access_level":{"type":"integer","minimum":0,"maximum":9},
            "revision":{"type":"integer","minimum":1}}),
        &[
            "id",
            "scope",
            "kind",
            "title",
            "content",
            "occurred_at",
            "access_level",
            "revision",
        ],
    )
}
/// Authored principal/role selectors; the effective reviewer set is bounded after expansion.
pub(super) fn reviewers() -> Value {
    array(
        json!({"anyOf":[
            object(json!({"kind":{"const":"principal"},"id":uuid()}), &["kind","id"]),
            {"enum":crate::entities::department::DepartmentRole::ALL.iter().map(|role| role.as_str()).chain(["learning_managers"]).collect::<Vec<_>>()}
        ]}),
        1,
        super::super::reviewers::MAX_REVIEWER_SELECTORS,
    )
}
/// Code points are only a coarse bound: `InputCheck::Message` and `CanonicalContent::parse`
/// enforce the canonical 998-byte subject at compilation (literals) and at resolution.
pub(super) fn content() -> Value {
    let subject = json!({"type":"string","maxLength":crate::application::transport::ingress::MAX_SUBJECT_BYTES});
    object(json!({"subject":subject,"body":text(MAX_TEXT)}), &["body"])
}
pub(super) fn uuid() -> Value {
    json!({"type":"string","pattern":"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"})
}
pub(super) fn transcript_attachment_ref() -> Value {
    object(
        json!({"message_id":uuid(),"sha256":text(64)}),
        &["message_id", "sha256"],
    )
}
/// One frozen thread-history message (06-D6 A). `audience` and `entry_kind` keep the
/// message's disclosure boundary as data; nothing beyond internal notes is dropped.
pub(super) fn history_item() -> Value {
    object(
        json!({"message_id":identifier(),"at":{"type":"string","format":"date-time","maxLength":MAX_DEADLINE},
            "role":{"enum":["human","agent","system"]},
            "audience":{"enum":["external_conversation","internal_only"]},
            "entry_kind":{"enum":["conversation","note","delegation","system_event"]},
            "author":{"type":"string","maxLength":MAX_TEXT},"subject":{"type":"string","maxLength":MAX_TEXT},
            "body":{"type":"string","maxLength":MAX_TEXT},"truncated":{"type":"boolean"},
            "transcript_attachment_ref":transcript_attachment_ref()}),
        &[
            "message_id",
            "at",
            "role",
            "audience",
            "entry_kind",
            "author",
            "subject",
            "body",
            "truncated",
        ],
    )
}
/// One entry per destination, in destination order. Only an all-accepted invocation succeeds;
/// a failed receipt fails the step and never reaches downstream references.
pub(super) fn message_result() -> Value {
    let destination = object(
        json!({"kind":{"enum":["user","channel","reply"]},"id":uuid()}),
        &["kind", "id"],
    );
    let entry = object(
        json!({"destination":destination,"message_id":uuid(),"status":{"enum":["accepted","failed"]}}),
        &["destination", "message_id", "status"],
    );
    object(
        json!({"status":{"enum":["accepted","failed"]},"messages":array(entry,1,MAX_MESSAGE_DESTINATIONS)}),
        &["status", "messages"],
    )
}
/// What an HTTP operation call commits: the provider's `{status, headers, body}` result, with
/// `body` held to the operation's authored body schema (finding 02 #2).
pub(crate) fn http_result_schema(body: Value) -> Value {
    object(
        json!({"status":{"type":"integer","minimum":100,"maximum":599},"headers":headers(),"body":body}),
        &["status", "headers", "body"],
    )
}

pub(super) fn headers() -> Value {
    json!({"type":"object","maxProperties":MAX_HEADERS,"propertyNames":{"type":"string","minLength":1,"maxLength":MAX_IDENTIFIER,"pattern":"^[!#$%&'*+.^_`|~0-9A-Za-z-]+$"},"additionalProperties":{"type":"string","maxLength":MAX_TEXT}})
}
