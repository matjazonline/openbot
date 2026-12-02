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

/// One planned operation as its reviewer sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewedOperation {
    /// The operation's name, e.g. `create_agent`.
    pub op: String,
    /// The operation as planned, long texts as their byte counts.
    pub detail: Value,
    /// Whether this reviewer could perform it themselves.
    pub permitted: bool,
    /// What a reviewer must not miss: tool grants, budgets, archives and run-as identities.
    pub notes: Vec<String>,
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
    for step in &change.steps {
        let permitted = plan::permitted(step, viewer, inputs);
        let mut detail = serde_json::to_value(&step.operation).map_err(encoding)?;
        let op = detail["op"].as_str().unwrap_or_default().to_owned();
        if permitted {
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
                    preview::callouts(&step.operation, inputs, Some(archived))
                } else {
                    Vec::new()
                },
                detail,
                permitted,
            },
        ));
    }
    let (units, omitted) = group(reviewed, super::MAX_LISTING_BYTES)?;
    Ok(BlueprintReview::Plan(ReviewedPlan {
        proposed_digest,
        current_digest: Some(change.plan_digest),
        units,
        refusals: Vec::new(),
        not_permitted,
        omitted,
    }))
}

/// Operations grouped by unit in plan order, within `limit` bytes of detail and notes; the
/// count of operations left out.
fn group(
    operations: Vec<(String, ReviewedOperation)>,
    limit: usize,
) -> AppResult<(Vec<ReviewedUnit>, usize)> {
    let mut units: Vec<ReviewedUnit> = Vec::new();
    let mut size = 0usize;
    let mut omitted = 0usize;
    for (unit, operation) in operations {
        let added = serde_json::to_vec(&operation.detail)
            .map_err(encoding)?
            .len()
            + operation.op.len()
            + operation.notes.iter().map(String::len).sum::<usize>();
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
