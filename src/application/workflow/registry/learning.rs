//! Schemas and static compiler gate for `learning.gather` and `learning.apply`
//! (`plan/.archive/feedback-learning/03-analysis-review-and-auto-apply.md`).
use std::collections::{BTreeSet, VecDeque};

use super::*;
use crate::application::learning::limits;
use crate::application::workflow::learning_steps::APPLY_KIND;
use crate::domain::workflow::{Routes, TransitionTarget};

pub(super) fn learning_scope_schema() -> Value {
    json!({
        "oneOf": [
            object(
                json!({
                    "kind": {"const": "department"},
                    "department_id": uuid()
                }),
                &["kind", "department_id"]
            ),
            object(
                json!({
                    "kind": {"const": "desk"},
                    "channel_id": uuid()
                }),
                &["kind", "channel_id"]
            ),
            object(
                json!({
                    "kind": {"const": "step"},
                    "workflow_id": uuid(),
                    "step_key": text(limits::MAX_STEP_KEY_BYTES)
                }),
                &["kind", "workflow_id", "step_key"]
            )
        ]
    })
}

pub(super) fn learning_change_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "op": {"type": "string", "enum": ["add", "edit", "retire", "move_up"]},
            "scope": learning_scope_schema(),
            "target": {"anyOf": [uuid(), {"type": "null"}]},
            "kind": {"type": "string", "enum": ["rule", "example"]},
            "text": {"anyOf": [{"type": "string", "maxLength": limits::MAX_LEARNING_TEXT_BYTES}, {"type": "null"}]},
            "label": {"anyOf": [{"type": "string", "maxLength": limits::MAX_EXAMPLE_LABEL_BYTES}, {"type": "null"}]},
            "level": {"anyOf": [{"type": "integer", "minimum": 0, "maximum": 9}, {"type": "null"}]},
            "sources": array(uuid(), 0, limits::MAX_GATHER_SIGNALS),
            "rationale": {"type": "string", "maxLength": 1000},
            "reason": {"anyOf": [{"type": "string", "maxLength": 64}, {"type": "null"}]},
            "keep": {"type": "boolean"},
            "current_text": {"anyOf": [{"type": "string", "maxLength": limits::MAX_LEARNING_TEXT_BYTES}, {"type": "null"}]},
            "scope_label": {"anyOf": [{"type": "string", "maxLength": 256}, {"type": "null"}]},
            "external": {"type": "boolean"},
            "content_exact": {"type": "boolean"},
            "max_source_level": {"type": "integer", "minimum": 0, "maximum": 9},
            "target_access_level": {"anyOf": [{"type": "integer", "minimum": 0, "maximum": 9}, {"type": "null"}]},
            "digest": {"type": "string", "pattern": "^[0-9a-f]{64}$"}
        },
        "required": ["op", "scope", "kind", "sources", "rationale"],
        "additionalProperties": false
    })
}

pub(super) fn learning_fold_schema() -> Value {
    let target = json!({
        "oneOf": [
            object(
                json!({
                    "kind": {"const": "existing"},
                    "skill_id": uuid(),
                    "expected_revision_id": uuid()
                }),
                &["kind", "skill_id", "expected_revision_id"]
            ),
            object(
                json!({
                    "kind": {"const": "new"},
                    "slug": {"type": "string", "minLength": 1, "maxLength": 64},
                    "name": {"type": "string", "minLength": 1, "maxLength": 120},
                    "description": {"type": "string", "minLength": 1, "maxLength": 500}
                }),
                &["kind", "slug", "name", "description"]
            )
        ]
    });
    json!({
        "type": "object",
        "properties": {
            "scope": learning_scope_schema(),
            "target": target,
            "instructions": {"type": "string", "minLength": 1, "maxLength": limits::MAX_FOLD_INSTRUCTIONS_BYTES},
            "absorbs": array(uuid(), 1, limits::MAX_FOLD_ABSORBS),
            "rationale": {"type": "string", "maxLength": 1000},
            "keep": {"type": "boolean"},
            "scope_label": {"anyOf": [{"type": "string", "maxLength": 256}, {"type": "null"}]},
            "skill_name": {"anyOf": [{"type": "string", "maxLength": 120}, {"type": "null"}]},
            "current_instructions": {"anyOf": [{"type": "string", "maxLength": limits::MAX_FOLD_INSTRUCTIONS_BYTES}, {"type": "null"}]},
            "max_absorbed_level": {"type": "integer", "minimum": 0, "maximum": 9},
            "required_access_level": {"type": "integer", "minimum": 0, "maximum": 9},
            "digest": {"type": "string", "pattern": "^[0-9a-f]{64}$"}
        },
        "required": ["scope", "target", "instructions", "absorbs", "rationale"],
        "additionalProperties": false
    })
}

pub(super) fn gather_contract() -> Contract {
    let signal_item = object(
        json!({
            "id": uuid(),
            "kind": {"type": "string", "enum": ["decision_feedback", "teach", "suggestion", "run_failure"]},
            "text": {"type": "string", "maxLength": limits::MAX_GATHER_SIGNAL_TEXT_BYTES},
            "reason": {"anyOf": [{"type": "string", "maxLength": limits::MAX_SUGGESTION_REASON_CHARS}, {"type": "null"}]},
            "scope_hint": {"anyOf": [{"type": "string", "enum": ["department", "desk", "step"]}, {"type": "null"}]},
            "expected_label": {"anyOf": [{"type": "string", "maxLength": limits::MAX_EXAMPLE_LABEL_BYTES}, {"type": "null"}]},
            "channel_id": uuid(),
            "workflow_id": {"anyOf": [uuid(), {"type": "null"}]},
            "step_key": {"anyOf": [text(limits::MAX_STEP_KEY_BYTES), {"type": "null"}]},
            "external": {"type": "boolean"},
            "content_exact": {"type": "boolean"},
            "access_level": {"type": "integer", "minimum": 0, "maximum": 9},
            "deferrals": {"type": "integer", "minimum": 0, "maximum": 10},
            "created_at": {"type": "string", "format": "date-time", "maxLength": MAX_DEADLINE}
        }),
        &[
            "id",
            "kind",
            "text",
            "channel_id",
            "external",
            "content_exact",
            "access_level",
            "deferrals",
            "created_at",
        ],
    );
    let learning_item = object(
        json!({
            "id": uuid(),
            "scope": learning_scope_schema(),
            "kind": {"type": "string", "enum": ["rule", "example"]},
            "text": text(limits::MAX_LEARNING_TEXT_BYTES),
            "label": {"anyOf": [text(limits::MAX_EXAMPLE_LABEL_BYTES), {"type": "null"}]},
            "access_level": {"type": "integer", "minimum": 0, "maximum": 9},
            "runs_with": {"type": "integer", "minimum": 0},
            "signals_after": {"type": "integer", "minimum": 0},
            "idle": {"type": "boolean"}
        }),
        &[
            "id",
            "scope",
            "kind",
            "text",
            "access_level",
            "runs_with",
            "signals_after",
            "idle",
        ],
    );
    let desk_item = object(
        json!({
            "id": uuid(),
            "slug": {"type": "string", "maxLength": 128},
            "name": {"type": "string", "maxLength": 256},
            "effective_mode": {"type": "string", "enum": ["off", "review", "auto"]},
            "is_public": {"type": "boolean"}
        }),
        &["id", "slug", "name", "effective_mode", "is_public"],
    );
    let step_item = object(
        json!({
            "workflow_id": uuid(),
            "step_key": text(limits::MAX_STEP_KEY_BYTES),
            "step_type": text(64),
            "labels": array(text(limits::MAX_EXAMPLE_LABEL_BYTES), 0, 128)
        }),
        &["workflow_id", "step_key", "step_type", "labels"],
    );
    let cap_usage = object(
        json!({
            "used": {"type": "integer", "minimum": 0},
            "cap": {"type": "integer", "minimum": 1},
            "fold_due": {"type": "boolean"}
        }),
        &["used", "cap", "fold_due"],
    );
    let desk_cap = object(
        json!({
            "channel_id": uuid(),
            "used": {"type": "integer", "minimum": 0},
            "cap": {"type": "integer", "minimum": 1},
            "fold_due": {"type": "boolean"}
        }),
        &["channel_id", "used", "cap", "fold_due"],
    );
    let step_cap = object(
        json!({
            "workflow_id": uuid(),
            "step_key": text(limits::MAX_STEP_KEY_BYTES),
            "rules_used": {"type": "integer", "minimum": 0},
            "rules_cap": {"type": "integer", "minimum": 1},
            "examples_used": {"type": "integer", "minimum": 0},
            "examples_cap": {"type": "integer", "minimum": 1},
            "fold_due": {"type": "boolean"}
        }),
        &[
            "workflow_id",
            "step_key",
            "rules_used",
            "rules_cap",
            "examples_used",
            "examples_cap",
            "fold_due",
        ],
    );
    let fold_skill_item = object(
        json!({
            "scope": learning_scope_schema(),
            "skill_id": uuid(),
            "slug": {"type": "string", "minLength": 1, "maxLength": 64},
            "name": {"type": "string", "minLength": 1, "maxLength": 120},
            "description": {"type": "string", "minLength": 1, "maxLength": 500},
            "revision_id": uuid(),
            "revision_number": {"type": "integer", "minimum": 1},
            "instructions": {"type": "string", "minLength": 1, "maxLength": limits::MAX_FOLD_INSTRUCTIONS_BYTES}
        }),
        &[
            "scope",
            "skill_id",
            "slug",
            "name",
            "description",
            "revision_id",
            "revision_number",
            "instructions",
        ],
    );
    let caps = object(
        json!({
            "department_rules": cap_usage.clone(),
            "department_chain": cap_usage,
            "desks": array(desk_cap, 0, 200),
            "steps": array(step_cap, 0, 100)
        }),
        &["department_rules", "department_chain", "desks", "steps"],
    );
    let parent_dept = json!({
        "anyOf": [
            object(
                json!({
                    "id": uuid(),
                    "name": {"type": "string", "maxLength": 256},
                    "slug": {"type": "string", "maxLength": 128}
                }),
                &["id", "name", "slug"]
            ),
            {"type": "null"}
        ]
    });
    contract(
        json!({"max_signals": integer(limits::MAX_GATHER_SIGNALS)}),
        &["max_signals"],
        object(
            json!({
                "state": {"type": "string", "enum": ["ready", "empty", "busy"]},
                "department_id": uuid(),
                "department_name": {"type": "string", "maxLength": 256},
                "parent_department": parent_dept,
                "review_deadline": {"type": "string", "format": "date-time", "maxLength": MAX_DEADLINE},
                "signals": array(signal_item, 0, limits::MAX_GATHER_SIGNALS),
                "learnings": array(learning_item, 0, 512),
                "desks": array(desk_item, 0, 200),
                "steps": array(step_item, 0, 100),
                "fold_skills": array(fold_skill_item, 0, 128),
                "caps": caps,
                "skipped_above_level": {"type": "integer", "minimum": 0}
            }),
            &[
                "state",
                "department_id",
                "department_name",
                "parent_department",
                "review_deadline",
                "signals",
                "learnings",
                "desks",
                "steps",
                "fold_skills",
                "caps",
                "skipped_above_level",
            ],
        ),
    )
}

pub(super) fn apply_contract() -> Contract {
    let applied_item = object(
        json!({
            "op": {"type": "string", "enum": ["add", "edit", "retire", "move_up"]},
            "scope": learning_scope_schema(),
            "learning_id": {"anyOf": [uuid(), {"type": "null"}]},
            "signal_id": {"anyOf": [uuid(), {"type": "null"}]},
            "target": {"anyOf": [uuid(), {"type": "null"}]},
            "origin": {"type": "string", "enum": ["automatic", "reviewed"]}
        }),
        &["op", "scope", "origin"],
    );
    let applied_fold = object(
        json!({
            "scope": learning_scope_schema(),
            "skill_id": uuid(),
            "skill_slug": {"type": "string", "maxLength": 64},
            "revision_id": uuid(),
            "revision_number": {"type": "integer", "minimum": 1},
            "retired_learnings": array(uuid(), 1, limits::MAX_FOLD_ABSORBS)
        }),
        &[
            "scope",
            "skill_id",
            "skill_slug",
            "revision_id",
            "revision_number",
            "retired_learnings",
        ],
    );
    let refused_item = object(
        json!({
            "index": {"type": "integer", "minimum": 0},
            "code": text(128),
            "message": text(512)
        }),
        &["index", "code", "message"],
    );
    contract(
        json!({
            "changes": array(learning_change_schema(), 0, limits::MAX_PROPOSED_CHANGES),
            "folds": array(learning_fold_schema(), 0, limits::MAX_FOLDS_PER_PASS),
            "handled": array(uuid(), 0, limits::MAX_HANDLED_SIGNALS),
            "approval_step": identifier()
        }),
        &["changes", "handled"],
        object(
            json!({
                "applied": array(applied_item, 0, limits::MAX_PROPOSED_CHANGES),
                "needs_review": array(learning_change_schema(), 0, limits::MAX_PROPOSED_CHANGES),
                "refused": array(refused_item.clone(), 0, limits::MAX_PROPOSED_CHANGES),
                "applied_folds": array(applied_fold, 0, limits::MAX_FOLDS_PER_PASS),
                "needs_review_folds": array(learning_fold_schema(), 0, limits::MAX_FOLDS_PER_PASS),
                "refused_folds": array(refused_item, 0, limits::MAX_FOLDS_PER_PASS),
                "needs_review_signal_ids": array(uuid(), 0, limits::MAX_HANDLED_SIGNALS),
                "dismissals": array(uuid(), 0, limits::MAX_GATHER_SIGNALS),
                "dismissal_refusal": {"anyOf": [text(1024), {"type":"null"}]},
                "refused_signal_ids": array(uuid(), 0, limits::MAX_GATHER_SIGNALS)
            }),
            &[
                "applied",
                "needs_review",
                "refused",
                "applied_folds",
                "needs_review_folds",
                "refused_folds",
                "needs_review_signal_ids",
                "dismissals",
                "dismissal_refusal",
                "refused_signal_ids",
            ],
        ),
    )
}

/// Static compiler gate (`03` Batch A):
/// - Every `learning.apply` step with `approval_step` must provide a literal step name that
///   identifies an existing `decision.human` step in the same workflow.
/// - That `decision.human` step must strictly dominate `learning.apply` in the workflow DAG
///   (every path from `entry` to `learning.apply` passes through `approval_step` earlier).
pub(super) fn validate_learning_apply_steps(parsed: &ParsedWorkflow) -> Result<(), Diagnostic> {
    let steps = &parsed.definition.steps;
    for (step_id, step) in steps {
        if step.step_type.as_str() != APPLY_KIND {
            continue;
        }
        let Some(binding) = step.inputs.get("approval_step") else {
            continue;
        };
        let path = format!("/steps/{step_id}/with/approval_step");
        let span = parsed
            .locations
            .get(&path)
            .copied()
            .unwrap_or(parsed.locations[""]);
        let Binding::Literal(Value::String(target_name)) = binding else {
            return Err(Diagnostic::at(
                "registry.learning_approval_step",
                "learning.apply approval_step must be a literal decision.human step name",
                &path,
                span,
            ));
        };
        let Ok(approval_id) = StepId::parse(target_name) else {
            return Err(Diagnostic::at(
                "registry.learning_approval_step",
                "learning.apply approval_step is not a valid step identifier",
                &path,
                span,
            ));
        };
        let Some(approval_step) = steps.get(&approval_id) else {
            return Err(Diagnostic::at(
                "registry.learning_approval_step",
                "learning.apply approval_step must name an existing step in this workflow",
                &path,
                span,
            ));
        };
        if approval_step.step_type.as_str() != "decision.human" {
            return Err(Diagnostic::at(
                "registry.learning_approval_step",
                "learning.apply approval_step must name a decision.human step",
                &path,
                span,
            ));
        }
        if approval_id == *step_id || !strictly_dominates(parsed, &approval_id, step_id) {
            return Err(Diagnostic::at(
                "registry.learning_approval_step",
                "learning.apply approval_step must precede this step on every path from entry",
                &path,
                span,
            ));
        }
    }
    Ok(())
}

/// True iff `dominator` is reachable from `entry`, `dominator != target`, `target` is reachable
/// from `dominator`, and `target` is NOT reachable from `entry` when `dominator` is removed.
fn strictly_dominates(parsed: &ParsedWorkflow, dominator: &StepId, target: &StepId) -> bool {
    if dominator == target {
        return false;
    }
    let reachable_without = reachable(parsed, &parsed.definition.entry, Some(dominator));
    if reachable_without.contains(target) {
        return false;
    }
    let reachable_from_entry = reachable(parsed, &parsed.definition.entry, None);
    if !reachable_from_entry.contains(dominator) || !reachable_from_entry.contains(target) {
        return false;
    }
    reachable(parsed, dominator, None).contains(target)
}

fn reachable(parsed: &ParsedWorkflow, start: &StepId, skip: Option<&StepId>) -> BTreeSet<StepId> {
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    if skip.is_some_and(|s| s == start) {
        return visited;
    }
    visited.insert(start.clone());
    queue.push_back(start.clone());
    while let Some(current) = queue.pop_front() {
        let Some(step) = parsed.definition.steps.get(&current) else {
            continue;
        };
        for next in step_targets(&step.routes) {
            if skip.is_some_and(|s| s == next) {
                continue;
            }
            if visited.insert(next.clone()) {
                queue.push_back(next.clone());
            }
        }
    }
    visited
}

fn step_targets(routes: &Routes) -> Vec<&StepId> {
    let mut out = Vec::new();
    match routes {
        Routes::Success(TransitionTarget::Step(id)) => out.push(id),
        Routes::Success(TransitionTarget::End) => {}
        Routes::Choices(choices) => {
            for (_, target) in choices {
                if let TransitionTarget::Step(id) = target {
                    out.push(id);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(source: &Value) -> DecodedSource {
        crate::adapters::workflow_source::decode(&source.to_string()).unwrap()
    }

    fn base_workflow(steps: Value, entry: &str) -> Value {
        json!({
            "format_version": 1,
            "workflow_id": "00000000-0000-0000-0000-000000000099",
            "input_schema": true,
            "parameter_schema": true,
            "output_schema": true,
            "resources": [],
            "entry": entry,
            "steps": steps,
            "limits": {"max_steps": 20, "max_context_bytes": 65536}
        })
    }

    fn compile_json(source: &Value) -> Result<CompiledWorkflow, Diagnostic> {
        let wf_id = WorkflowId::new(
            uuid::Uuid::parse_str(source["workflow_id"].as_str().unwrap()).unwrap(),
        );
        let deps = BTreeMap::from([(wf_id, BTreeSet::new())]);
        compile(
            decode(source),
            VersionId::new(uuid::Uuid::nil()),
            &CatalogueFacts::default(),
            &deps,
        )
    }

    fn review_step(approve_target: &str, reject_target: &str) -> Value {
        json!({
            "type": "decision.human",
            "with": {
                "proposal": {"literal": {"items": []}},
                "reviewers": {"literal": ["lead"]},
                "deadline": {"literal": "2030-01-01T00:00:00Z"},
                "data_schema": {"literal": {"type": "object"}}
            },
            "routes": {"choices": {"approve": approve_target, "reject": reject_target}}
        })
    }

    fn apply_step(approval_step: Option<Value>, next: &str) -> Value {
        let mut with = json!({
            "changes": {"literal": []},
            "handled": {"literal": []}
        });
        if let Some(step) = approval_step {
            with["approval_step"] = step;
        }
        json!({
            "type": "learning.apply",
            "with": with,
            "routes": {"success": next}
        })
    }

    #[test]
    fn learning_apply_compiler_gate_requires_earlier_dominating_decision_human() {
        // Valid: review -> apply_review -> $end.
        let valid = base_workflow(
            json!({
                "review": review_step("apply_review", "$end"),
                "apply_review": apply_step(Some(json!({"literal": "review"})), "$end")
            }),
            "review",
        );
        compile_json(&valid).expect("valid earlier decision.human should compile");

        // Invalid: approval_step names a missing step.
        let missing = base_workflow(
            json!({
                "apply_review": apply_step(Some(json!({"literal": "nonexistent"})), "$end")
            }),
            "apply_review",
        );
        assert_eq!(
            compile_json(&missing).err().unwrap().code,
            "registry.learning_approval_step"
        );

        // Invalid: approval_step names a non-human step (learning.gather).
        let wrong_kind = base_workflow(
            json!({
                "gather": {
                    "type": "learning.gather",
                    "with": {"max_signals": {"literal": 25}},
                    "routes": {"success": "apply_review"}
                },
                "apply_review": apply_step(Some(json!({"literal": "gather"})), "$end")
            }),
            "gather",
        );
        assert_eq!(
            compile_json(&wrong_kind).err().unwrap().code,
            "registry.learning_approval_step"
        );

        // Invalid: approval_step comes AFTER apply_review.
        let later = base_workflow(
            json!({
                "apply_review": apply_step(Some(json!({"literal": "review"})), "review"),
                "review": review_step("$end", "$end")
            }),
            "apply_review",
        );
        assert_eq!(
            compile_json(&later).err().unwrap().code,
            "registry.learning_approval_step"
        );

        // Invalid: bypassable path from entry directly to apply_review without passing through review.
        let bypassable = base_workflow(
            json!({
                "gate": {
                    "type": "decision.rule",
                    "with": {
                        "data": {"literal": "go"},
                        "data_schema": {"literal": {"type": "string"}}
                    },
                    "rule": {
                        "cases": [{"when": {"literal": true}, "choice": "direct"}],
                        "default": "reviewed"
                    },
                    "routes": {"choices": {"direct": "apply_review", "reviewed": "review"}}
                },
                "review": review_step("apply_review", "$end"),
                "apply_review": apply_step(Some(json!({"literal": "review"})), "$end")
            }),
            "gate",
        );
        assert_eq!(
            compile_json(&bypassable).err().unwrap().code,
            "registry.learning_approval_step"
        );

        // Invalid: dynamic (non-literal) approval_step.
        let dynamic = base_workflow(
            json!({
                "review": review_step("apply_review", "$end"),
                "apply_review": apply_step(Some(json!({"ref": "/input/step"})), "$end")
            }),
            "review",
        );
        assert!(compile_json(&dynamic).is_err());

        // Invalid: learning.gather max_signals out of bounds (26) or non-literal.
        let over_limit = base_workflow(
            json!({
                "gather": {
                    "type": "learning.gather",
                    "with": {"max_signals": {"literal": 26}},
                    "routes": {"success": "$end"}
                }
            }),
            "gather",
        );
        assert!(compile_json(&over_limit).is_err());
    }
}
