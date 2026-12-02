//! The Builder's blueprint tools (plan 10 p05, 05A–05B): `read_unit_blueprint`,
//! `plan_blueprint` and the protected `apply_blueprint`. Arguments, bounded results and the
//! typed errors each commits; the adapter reads, plans and applies.
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::preview::Preview;
use crate::application::ports::blueprint::{Application, ApplyRefusal};

pub const READ_UNIT_BLUEPRINT: &str = "read_unit_blueprint";
pub const PLAN_BLUEPRINT: &str = "plan_blueprint";
pub const APPLY_BLUEPRINT: &str = "apply_blueprint";

/// No approval input, reviewers that resolve to no eligible person, or no continuation left.
pub const APPROVAL_UNAVAILABLE: &str = "provisioning.approval_unavailable";
/// A reviewer rejected the proposal; the error carries their feedback (D1.5).
pub const APPROVAL_REJECTED: &str = "provisioning.approval_rejected";
/// The approving decision names no current person member (D1.4).
pub const NO_APPROVER: &str = "blueprint.no_approver";
/// The unit named is not the run's own unit or below it (D1.2).
pub const OUTSIDE_RUN_UNIT: &str = "blueprint.outside_run_unit";

/// A tool result must fit an action result (65,536 canonical bytes); this leaves room for the
/// envelope's own keys.
pub const MAX_BLUEPRINT_RESULT_BYTES: usize = 63 * 1024;
/// A string in a planned operation longer than this is returned as its byte count (05A.5).
pub const MAX_PLANNED_TEXT_BYTES: usize = 256;
/// Each `available` list holds at most this many entries, and says when there were more.
pub const MAX_AVAILABLE_ENTRIES: usize = 100;
/// The most bytes of a proposing agent's label on the application row.
pub const MAX_PROPOSER_LABEL_BYTES: usize = 255;

const MAX_ERROR_MESSAGE: usize = 2000;

/// `read_unit_blueprint` arguments.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadUnitBlueprint {
    pub unit: String,
}

/// `plan_blueprint` arguments: the target unit's slug and the document as a JSON object.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanBlueprint {
    pub target: String,
    pub document: Value,
}

/// `apply_blueprint` arguments: `plan_blueprint`'s and the digest of the plan proposed.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyBlueprint {
    pub target: String,
    pub document: Value,
    pub plan_digest: String,
}

impl ReadUnitBlueprint {
    pub fn parse(arguments: &Value) -> AppResult<Self> {
        serde_json::from_value(arguments.clone()).map_err(|_| invalid_arguments())
    }
}
impl PlanBlueprint {
    pub fn parse(arguments: &Value) -> AppResult<Self> {
        serde_json::from_value(arguments.clone()).map_err(|_| invalid_arguments())
    }
}
impl ApplyBlueprint {
    pub fn parse(arguments: &Value) -> AppResult<Self> {
        serde_json::from_value(arguments.clone()).map_err(|_| invalid_arguments())
    }
    /// The proposal part, which the pre-approval check plans.
    pub fn proposal(&self) -> PlanBlueprint {
        PlanBlueprint {
            target: self.target.clone(),
            document: self.document.clone(),
        }
    }
}

fn invalid_arguments() -> AppError {
    AppError::BadRequest("Invalid blueprint tool arguments".into())
}

/// The document's bytes for `parse` in the JSON encoding.
pub fn document_bytes(document: &Value) -> AppResult<Vec<u8>> {
    serde_json::to_vec(document).map_err(|_| invalid_arguments())
}

/// A typed tool error with a code from the blueprint family.
pub fn blueprint_error(code: &str, message: &str) -> Value {
    json!({"error": {"code": code, "message": bounded(message)}})
}

fn bounded(message: &str) -> String {
    message.chars().take(MAX_ERROR_MESSAGE).collect()
}

/// A deterministic refusal from parse or plan (`BadRequest("blueprint.<code>: …")`) as a tool
/// error; every other error propagates, since it may be transient.
pub fn refusal_error(error: AppError) -> AppResult<Value> {
    match error {
        AppError::BadRequest(message) => match message.split_once(": ") {
            Some((code, rest)) if is_blueprint_code(code) => Ok(blueprint_error(code, rest)),
            _ => Err(AppError::BadRequest(message)),
        },
        other => Err(other),
    }
}

fn is_blueprint_code(code: &str) -> bool {
    code.strip_prefix("blueprint.").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    })
}

/// `ApprovalRequired` as the model sees it (D1.8 r2 F6): nothing was written.
pub fn approval_unavailable() -> Value {
    blueprint_error(
        APPROVAL_UNAVAILABLE,
        "No person can approve this apply: every listed approver must be a current company \
         member, and one is not (one such approver disables the whole list); or the step has no \
         approval input, or its run has no continuation left",
    )
}

/// A rejected approval, with the reviewer's feedback (D1.5 r2 F6).
pub fn approval_rejected(feedback: &str) -> Value {
    json!({"error": {
        "code": APPROVAL_REJECTED,
        "message": "A reviewer rejected this proposal. Revise the document from their feedback \
                    and propose it again; an unchanged proposal returns this rejection.",
        "feedback": bounded(feedback),
    }})
}

/// `read_unit_blueprint`'s result: the document and what it may reference, or `too_large`
/// naming the child units to read one at a time (D1.6 r2).
pub fn read_result(document: Value, available: Value, children: Vec<String>) -> AppResult<Value> {
    let whole = json!({"document": document, "available": available});
    if encoded_len(&whole)? <= MAX_BLUEPRINT_RESULT_BYTES {
        return Ok(whole);
    }
    let mut units = Vec::new();
    for child in children {
        units.push(child);
        if encoded_len(&json!(units))? > MAX_BLUEPRINT_RESULT_BYTES / 2 {
            units.pop();
            break;
        }
    }
    Ok(json!({"too_large": {
        "message": "This unit's document is larger than one tool result. Read its child units one \
                    at a time.",
        "units": units,
    }}))
}

/// `plan_blueprint`'s result from a preview: digest, operations with long texts as byte counts,
/// refusals, and the cost, within [`super::MAX_LISTING_BYTES`] (D1.6).
pub fn plan_result(preview: Preview) -> AppResult<Value> {
    let mut operations = Vec::with_capacity(preview.operations.len());
    let mut truncated = preview.truncated;
    let mut result = json!({
        "plan_digest": preview.plan_digest,
        "document_digest": preview.document_digest,
        "operations": [],
        "refusals": preview.refusals,
        "cost": preview.cost,
        "max_cost": preview.max_cost,
        "truncated": false,
    });
    let mut size = encoded_len(&result)?;
    if size > super::MAX_LISTING_BYTES {
        result["refusals"] = json!([]);
        truncated = true;
        size = encoded_len(&result)?;
    }
    for mut operation in preview.operations {
        text_lengths(&mut operation);
        let added = encoded_len(&operation)? + 1;
        if size + added > super::MAX_LISTING_BYTES {
            truncated = true;
            break;
        }
        size += added;
        operations.push(operation);
    }
    result["operations"] = Value::Array(operations);
    result["truncated"] = Value::Bool(truncated);
    Ok(result)
}

/// Replace every string longer than [`MAX_PLANNED_TEXT_BYTES`] by `{"bytes": n}`.
fn text_lengths(value: &mut Value) {
    match value {
        Value::String(text) if text.len() > MAX_PLANNED_TEXT_BYTES => {
            *value = json!({"bytes": text.len()});
        }
        Value::Array(items) => items.iter_mut().for_each(text_lengths),
        Value::Object(fields) => fields.values_mut().for_each(text_lengths),
        _ => {}
    }
}

fn encoded_len(value: &Value) -> AppResult<usize> {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .map_err(|error| AppError::Internal(format!("blueprint result encoding failed: {error}")))
}

/// The receipt of an apply (05B.8): the application and the addresses it created, or the typed
/// refusal it committed in their place.
pub fn apply_result(outcome: Result<Application, ApplyRefusal>) -> AppResult<Value> {
    match outcome {
        Ok(application) => Ok(json!({
            "application": application.id,
            "replayed": application.replayed,
            "operations": application.operations.len(),
            "created": application.created(),
        })),
        Err(ApplyRefusal::Stale { plan_digest }) => Ok(json!({"error": {
            "code": "blueprint.stale",
            "message": "The unit changed since this plan was proposed. Plan the document again \
                        and propose the new plan.",
            "plan_digest": plan_digest,
        }})),
        Err(ApplyRefusal::Refused(refusals)) => Ok(json!({"error": {
            "code": "blueprint.refused",
            "message": "The document no longer plans.",
            "refusals": refusals.list,
        }})),
        Err(ApplyRefusal::KeyConflict) => Ok(blueprint_error(
            "blueprint.key_conflict",
            "This call was already applied with another document",
        )),
        Err(ApplyRefusal::Deadline) => Ok(blueprint_error(
            "blueprint.too_large",
            "The apply ran past its time bound and changed nothing. This approval is spent: \
             propose part of the document first.",
        )),
        Err(ApplyRefusal::Operation { index, op, error }) => {
            let message = match error {
                AppError::BadRequest(message)
                | AppError::Conflict(message)
                | AppError::Forbidden(message)
                | AppError::NotFound(message) => message,
                other => return Err(other),
            };
            Ok(json!({"error": {
                "code": "blueprint.operation_refused",
                "message": bounded(&format!("operation {index} ({op}): {message}")),
            }}))
        }
    }
}

/// The schemas of the three tools: input, and the success shape (the error shape is shared).
pub(super) fn schemas(name: &str) -> (Value, Value) {
    let unit = json!({"type":"string","minLength":1,"maxLength":63});
    match name {
        READ_UNIT_BLUEPRINT => (
            json!({"type":"object","properties":{"unit":unit},
                "required":["unit"],"additionalProperties":false}),
            json!({"oneOf":[
                {"type":"object","properties":{"document":{"type":"object"},
                    "available":{"type":"object"}},
                    "required":["document","available"],"additionalProperties":false},
                {"type":"object","properties":{"too_large":{"type":"object","properties":{
                    "message":{"type":"string"},"units":{"type":"array","items":{"type":"string"}}},
                    "required":["message","units"],"additionalProperties":false}},
                    "required":["too_large"],"additionalProperties":false}
            ]}),
        ),
        PLAN_BLUEPRINT => (
            json!({"type":"object","properties":{"target":unit,"document":{"type":"object"}},
                "required":["target","document"],"additionalProperties":false}),
            json!({"type":"object","properties":{
                "plan_digest":{"type":["string","null"]},"document_digest":{"type":"string"},
                "operations":{"type":"array","items":{"type":"object"}},
                "refusals":{"type":"array","items":{"type":"object"}},
                "cost":{"type":"integer"},"max_cost":{"type":"integer"},
                "truncated":{"type":"boolean"}},
                "required":["plan_digest","document_digest","operations","refusals","cost",
                    "max_cost","truncated"],"additionalProperties":false}),
        ),
        _ => (
            json!({"type":"object","properties":{"target":unit,"document":{"type":"object"},
                "plan_digest":{"type":"string","minLength":1,"maxLength":128}},
                "required":["target","document","plan_digest"],"additionalProperties":false}),
            json!({"type":"object","properties":{
                "application":{"type":"string"},"replayed":{"type":"boolean"},
                "operations":{"type":"integer"},
                "created":{"type":"array","items":{"type":"string"}}},
                "required":["application","replayed","operations","created"],
                "additionalProperties":false}),
        ),
    }
}

/// The error shape the blueprint tools commit: a provisioning or blueprint code, a message,
/// and what the code carries.
pub(super) fn error_schema() -> Value {
    json!({"type":"object","properties":{"error":{"type":"object","properties":{
        "code":{"type":"string","pattern":"^(workflow|provisioning|blueprint)\\.[a-z_]+$"},
        "message":{"type":"string","maxLength":MAX_ERROR_MESSAGE},
        "feedback":{"type":"string"},
        "plan_digest":{"type":["string","null"]},
        "refusals":{"type":"array","items":{"type":"object"}}
    },"required":["code","message"],"additionalProperties":false}},
    "required":["error"],"additionalProperties":false})
}

/// The check before a person is asked (D1.8 r2–r3): whether this proposal may park at all.
/// `Some` is the tool error to return in its place, with nothing written.
#[async_trait::async_trait]
pub trait BlueprintProposals: Send + Sync {
    /// Runs only when nothing is recorded for the invocation (r3): a reopen or replay answers
    /// from the saved decision and receipt instead.
    async fn check_proposal(
        &self,
        request: &super::ActionRequest,
        subject: &super::ApprovalSubject,
    ) -> AppResult<Option<Value>>;
}

#[cfg(test)]
#[path = "provisioning_blueprint_tests.rs"]
mod tests;
