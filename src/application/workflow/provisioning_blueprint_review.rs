//! What the reviewer of an `apply_blueprint` proposal is shown (plan 10 p05, 05C.3): the plan of
//! the frozen document computed for that reviewer as the apply would compute it if they approved
//! now, its operations grouped by unit with tool grants, budgets, archives and run-as identities
//! called out, the operations the reviewer could not perform, and whether the plan is stale
//! against the proposed digest. A display only: the apply remains the check.
use std::collections::BTreeMap;

use serde_json::{Value, json};
use uuid::Uuid;

use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::operation::{ChangePlan, Refusals};
use crate::application::blueprint::{plan, preview};
use crate::application::ports::blueprint::PlanInputs;

/// The most agent names listed for one archived unit.
pub const MAX_ARCHIVED_AGENTS: usize = 50;
/// Total display bound for the decision page's blueprint review, sized to hold up to 4 carried
/// agent procedures (each up to 16 KiB) with their update diffs, audit callouts, and surrounding
/// plan operations while still bounding the page.
pub const MAX_REVIEW_BYTES: usize = 256 * 1024;
/// Per-procedure source/previous-source display bound on the decision page. Agent-authored
/// procedures are capped at 16 KiB at plan time; anything over this bound cannot be shown in full
/// and disables Approve.
pub const MAX_REVIEW_PROCEDURE_BYTES: usize = 40 * 1024;

/// Full procedure text shown expanded on the blueprint decision page so nothing is approved unseen
/// (`builder-workflow` 03A).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedProcedure {
    pub id: Uuid,
    pub title: String,
    /// Full proposed Workflow YAML source.
    pub source: String,
    /// Live published Workflow YAML source on an update (for rendering a line diff).
    pub previous_source: Option<String>,
}

/// One planned operation as its reviewer sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewedOperation {
    /// The operation's name, e.g. `create_agent`.
    pub op: String,
    /// The operation as planned, long non-procedure texts as their byte counts.
    pub detail: Value,
    /// Whether this reviewer could perform it themselves.
    pub permitted: bool,
    /// What a reviewer must not miss: tool grants, procedure audits, budgets, archives and run-as identities.
    pub notes: Vec<String>,
    /// Expanded procedure source (and previous published source on update) for `create_procedure`
    /// and `update_procedure` operations that this reviewer is permitted to see.
    pub procedure: Option<ReviewedProcedure>,
}

/// The operations on one unit, in plan order.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewedUnit {
    pub unit: String,
    pub operations: Vec<ReviewedOperation>,
}

/// The reviewer's view of the proposal.
#[derive(Debug, Clone, PartialEq)]
pub enum BlueprintReview {
    Plan(ReviewedPlan),
    /// The plan could not be computed for this reviewer; the code and message say why.
    Unavailable {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewedPlan {
    /// The digest the agent proposed and the approval would apply.
    pub proposed_digest: String,
    /// The digest the same document plans to now; `None` when it is refused.
    pub current_digest: Option<String>,
    pub units: Vec<ReviewedUnit>,
    pub refusals: Vec<Value>,
    pub not_permitted: usize,
    /// Operations left out to keep the view within [`super::MAX_LISTING_BYTES`].
    pub omitted: usize,
}

impl BlueprintReview {
    /// The plan no longer matches what was proposed, or cannot be computed.
    pub fn stale(&self) -> bool {
        match self {
            Self::Plan(plan) => plan.current_digest.as_deref() != Some(&plan.proposed_digest),
            Self::Unavailable { .. } => true,
        }
    }

    /// Approve is offered only for a current plan this reviewer could perform in full.
    pub fn approvable(&self) -> bool {
        matches!(self, Self::Plan(plan) if plan.not_permitted == 0 && plan.omitted == 0)
            && !self.stale()
    }
}

/// The review of `outcome`, the frozen document's plan with origin `Agent` for `viewer`.
/// `archived` lists, for each unit an operation archives, the agents placed in its subtree.
pub fn review(
    outcome: Result<ChangePlan, Refusals>,
    inputs: &PlanInputs,
    viewer: &plan::Viewer,
    proposed_digest: String,
    archived: &BTreeMap<Uuid, Vec<String>>,
) -> AppResult<BlueprintReview> {
    let change = match outcome {
        Ok(change) => change,
        Err(refusals) => {
            let refusals = refusals
                .list
                .iter()
                .map(|refusal| serde_json::to_value(refusal).map_err(encoding))
                .collect::<AppResult<_>>()?;
            return Ok(BlueprintReview::Plan(ReviewedPlan {
                proposed_digest,
                current_digest: None,
                units: Vec::new(),
                refusals,
                not_permitted: 0,
                omitted: 0,
            }));
        }
    };
    let mut reviewed = Vec::with_capacity(change.steps.len());
    let mut not_permitted = 0usize;
    let mut unshown_procedures = 0usize;
    for step in &change.steps {
        let permitted = plan::permitted(step, viewer, inputs);
        let mut detail = serde_json::to_value(&step.operation).map_err(encoding)?;
        let op = detail["op"].as_str().unwrap_or_default().to_owned();
        let mut procedure = None;
        if permitted {
            if let Some(extracted) = reviewed_procedure(&step.operation, inputs) {
                match extracted {
                    Ok(proc_review) => {
                        strip_procedure_source(&mut detail);
                        procedure = Some(proc_review);
                    }
                    Err(()) => {
                        unshown_procedures += 1;
                    }
                }
            }
            lengths(&mut detail);
            if let Value::Object(fields) = &mut detail {
                fields.remove("op");
            }
        } else {
            // The live state of something the viewer does not manage stays hidden: an operation
            // they could not perform shows its kind only (B3-R1-F1). The frozen document above
            // already shows what the agent stated.
            not_permitted += 1;
            detail = Value::Null;
        }
        reviewed.push((
            preview::unit_label(step, inputs),
            ReviewedOperation {
                op,
                notes: if permitted {
                    preview::callouts_for_plan(
                        &step.operation,
                        inputs,
                        Some(archived),
                        &change.live_desk_switches,
                        &change.steps,
                        change.agent_origin,
                    )
                } else {
                    Vec::new()
                },
                detail,
                permitted,
                procedure,
            },
        ));
    }
    let has_procedures = reviewed.iter().any(|(_, op)| op.procedure.is_some());
    let limit = if has_procedures {
        MAX_REVIEW_BYTES
    } else {
        super::MAX_LISTING_BYTES
    };
    let (units, omitted) = group(reviewed, limit)?;
    Ok(BlueprintReview::Plan(ReviewedPlan {
        proposed_digest,
        current_digest: Some(change.plan_digest),
        units,
        refusals: Vec::new(),
        not_permitted,
        omitted: omitted + unshown_procedures,
    }))
}

/// Extract the full YAML source (and previous published source on updates) for carried procedures,
/// returning `Err(())` whenever the procedure's source, previous source, or audit cannot be shown
/// in full within [`MAX_REVIEW_PROCEDURE_BYTES`] (which disables Approve).
fn reviewed_procedure(
    operation: &crate::application::blueprint::operation::Operation,
    inputs: &PlanInputs,
) -> Option<Result<ReviewedProcedure, ()>> {
    use crate::application::blueprint::operation::Operation;
    match operation {
        Operation::CreateProcedure { id, content, .. } => {
            let has_audit = inputs
                .carried
                .iter()
                .find(|entry| entry.id == *id)
                .is_some_and(|entry| entry.compiled.is_ok());
            if !has_audit || content.source.len() > MAX_REVIEW_PROCEDURE_BYTES {
                return Some(Err(()));
            }
            Some(Ok(ReviewedProcedure {
                id: *id,
                title: content.title.clone(),
                source: content.source.clone(),
                previous_source: None,
            }))
        }
        Operation::UpdateProcedure {
            procedure, changes, ..
        } => {
            let live_pub = inputs
                .procedures
                .iter()
                .find(|p| p.id == *procedure)
                .and_then(|p| p.published.as_ref());
            let has_audit = inputs
                .carried
                .iter()
                .find(|entry| entry.id == *procedure)
                .is_some_and(|entry| entry.compiled.is_ok())
                || live_pub.is_some_and(|p| p.audit.is_some());
            let source = changes
                .source
                .as_ref()
                .map(|c| c.to.clone())
                .or_else(|| live_pub.map(|p| p.source.clone()));
            let previous_source = changes
                .source
                .as_ref()
                .map(|c| c.from.clone())
                .or_else(|| live_pub.map(|p| p.source.clone()));
            let Some(source) = source else {
                return Some(Err(()));
            };
            if !has_audit
                || source.len() > MAX_REVIEW_PROCEDURE_BYTES
                || previous_source
                    .as_ref()
                    .is_some_and(|prev| prev.len() > MAX_REVIEW_PROCEDURE_BYTES)
            {
                return Some(Err(()));
            }
            let title = changes
                .title
                .as_ref()
                .map(|c| c.to.clone())
                .or_else(|| live_pub.map(|p| p.title.clone()))
                .unwrap_or_else(|| procedure.to_string());
            Some(Ok(ReviewedProcedure {
                id: *procedure,
                title,
                source,
                previous_source,
            }))
        }
        _ => None,
    }
}

/// Remove `source` from the JSON detail payload when it is rendered in full via
/// [`ReviewedOperation::procedure`] so the decision page never shows a `{"bytes": n}` placeholder.
fn strip_procedure_source(detail: &mut Value) {
    if let Some(content) = detail.get_mut("content").and_then(Value::as_object_mut) {
        content.remove("source");
    }
    if let Some(changes) = detail.get_mut("changes").and_then(Value::as_object_mut) {
        changes.remove("source");
    }
}

/// Operations grouped by unit in plan order, within `limit` bytes of detail, notes and procedure
/// texts; the count of operations left out.
fn group(
    operations: Vec<(String, ReviewedOperation)>,
    limit: usize,
) -> AppResult<(Vec<ReviewedUnit>, usize)> {
    let mut units: Vec<ReviewedUnit> = Vec::new();
    let mut size = 0usize;
    let mut omitted = 0usize;
    for (unit, operation) in operations {
        let procedure_bytes = operation.procedure.as_ref().map_or(0, |proc| {
            proc.title.len()
                + proc.source.len()
                + proc.previous_source.as_ref().map_or(0, String::len)
        });
        let added = serde_json::to_vec(&operation.detail)
            .map_err(encoding)?
            .len()
            + operation.op.len()
            + operation.notes.iter().map(String::len).sum::<usize>()
            + procedure_bytes;
        if size + added > limit {
            omitted += 1;
            continue;
        }
        size += added;
        match units.iter_mut().find(|group| group.unit == unit) {
            Some(group) => group.operations.push(operation),
            None => units.push(ReviewedUnit {
                unit,
                operations: vec![operation],
            }),
        }
    }
    Ok((units, omitted))
}

fn encoding(error: serde_json::Error) -> AppError {
    AppError::Internal(format!("blueprint review encoding failed: {error}"))
}

/// Long texts as their byte counts, as the plan tool returns them.
fn lengths(value: &mut Value) {
    match value {
        Value::String(text) if text.len() > super::blueprint::MAX_PLANNED_TEXT_BYTES => {
            *value = json!({"bytes": text.len()});
        }
        Value::Array(items) => items.iter_mut().for_each(lengths),
        Value::Object(fields) => fields.values_mut().for_each(lengths),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operation(op: &str, bytes: usize) -> ReviewedOperation {
        ReviewedOperation {
            op: op.into(),
            detail: json!({"text": "x".repeat(bytes)}),
            permitted: true,
            notes: Vec::new(),
            procedure: None,
        }
    }

    /// B3-R1-F2: operations past the byte bound are counted, grouping keeps plan order, and a
    /// plan with any left out cannot be approved.
    #[test]
    fn blueprint_review_bound_omits_what_does_not_fit_and_blocks_approve() {
        let (units, omitted) = group(
            vec![
                ("ops".into(), operation("update_unit", 40)),
                ("sales".into(), operation("create_desk", 40)),
                ("ops".into(), operation("set_budget", 40)),
                ("ops".into(), operation("archive_unit", 400)),
            ],
            200,
        )
        .unwrap();
        assert_eq!(omitted, 1);
        let names: Vec<(&str, Vec<&str>)> = units
            .iter()
            .map(|unit| {
                (
                    unit.unit.as_str(),
                    unit.operations.iter().map(|op| op.op.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                ("ops", vec!["update_unit", "set_budget"]),
                ("sales", vec!["create_desk"])
            ]
        );
        let digest = "a".repeat(64);
        let plan = |omitted| {
            BlueprintReview::Plan(ReviewedPlan {
                proposed_digest: digest.clone(),
                current_digest: Some(digest.clone()),
                units: units.clone(),
                refusals: Vec::new(),
                not_permitted: 0,
                omitted,
            })
        };
        assert!(plan(0).approvable());
        assert!(!plan(omitted).approvable() && !plan(omitted).stale());
    }
}
