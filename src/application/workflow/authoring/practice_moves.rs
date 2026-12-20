//! Shared model-step and label extraction plus disappearing-step analysis for workflow
//! publication and orphan step learning views (`plan/.archive/feedback-learning/05` Batch D).
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::application::workflow::registry::ModelStep;
use crate::entities::learning::{LearningKind, LearningScope, LearningView};
use crate::entities::skill::{LayerSkillAttachment, LayerSkillTarget};

/// Model step kind and accepted example labels extracted from a workflow source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelStepDescriptor {
    pub step_type: ModelStep,
    /// Enum labels for `ai.classify` (checking both top-level `enum` and `properties.label.enum`)
    /// or choice names from `routes.choices` for `decision.agent`. Empty for `agent.run`.
    pub labels: BTreeSet<String>,
}

/// Validate a rule or an example against the labels exposed by a model step.
pub fn validate_step_learning<'a>(
    step: &str,
    labels: Option<impl IntoIterator<Item = &'a String>>,
    expected_label: Option<&str>,
) -> crate::app_error::AppResult<()> {
    use crate::app_error::AppError;
    let labels = labels.ok_or_else(|| {
        AppError::BadRequest(format!(
            "Step '{step}' is not a model step in this workflow"
        ))
    })?;
    if let Some(label) = expected_label
        && !labels.into_iter().any(|candidate| candidate == label)
    {
        return Err(AppError::BadRequest(format!(
            "Expected label '{label}' is not declared on step '{step}'"
        )));
    }
    Ok(())
}

/// Extracts all model steps (`agent.run`, `ai.classify`, `decision.agent`) and their accepted
/// example labels from a workflow JSON/YAML source string or parsed JSON object.
pub fn extract_model_step_labels_from_str(source: &str) -> BTreeMap<String, ModelStepDescriptor> {
    let parsed: Value = serde_json::from_str(source)
        .or_else(|_| serde_yaml::from_str(source))
        .unwrap_or(Value::Null);
    extract_model_step_labels(&parsed)
}

/// Extracts all model steps and accepted example labels from a parsed workflow JSON `Value`.
///
/// Matches both `ai.classify` (`output_schema.literal.enum` and `output_schema.literal.properties.label.enum`,
/// per `FBL-P05-G1-N7`) and `decision.agent` (`routes.choices` keys, per `FBL-P05-G1-F6`).
pub fn extract_model_step_labels(source: &Value) -> BTreeMap<String, ModelStepDescriptor> {
    let Some(steps) = source.get("steps") else {
        return BTreeMap::new();
    };
    model_step_descriptors(steps)
}

pub fn model_step_descriptors(steps: &Value) -> BTreeMap<String, ModelStepDescriptor> {
    let Some(steps) = steps.as_object() else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (step_key, step) in steps {
        let Some(step_type_str) = step.get("type").and_then(Value::as_str) else {
            continue;
        };
        let Some(step_type) = ModelStep::of(step_type_str) else {
            continue;
        };
        let schema = step
            .pointer("/with/output_schema")
            .map(|schema| schema.get("literal").unwrap_or(schema));
        let choices = step
            .pointer("/routes/choices")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|choices| choices.keys().cloned());
        let labels = extract_labels_from_compiled_step(step_type, schema, choices);
        out.insert(step_key.clone(), ModelStepDescriptor { step_type, labels });
    }
    out
}

/// Extracts classifier/decision labels directly from a compiled step output schema and choices.
pub fn extract_labels_from_compiled_step(
    step_type: ModelStep,
    output_schema: Option<&Value>,
    choice_keys: impl IntoIterator<Item = String>,
) -> BTreeSet<String> {
    let mut labels = BTreeSet::new();
    match step_type {
        ModelStep::Classify => {
            if let Some(schema) = output_schema {
                if schema.get("enum").is_some_and(Value::is_array) {
                    collect_enum_labels(schema, &mut labels);
                } else if let Some(prop_label) =
                    schema.get("properties").and_then(|p| p.get("label"))
                {
                    collect_enum_labels(prop_label, &mut labels);
                }
            }
        }
        ModelStep::Decide => {
            for key in choice_keys {
                let trimmed = key.trim();
                if !trimmed.is_empty() {
                    labels.insert(trimmed.to_owned());
                }
            }
        }
        ModelStep::AgentRun => {}
    }
    labels
}

fn collect_enum_labels(schema: &Value, out: &mut BTreeSet<String>) {
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        for v in values {
            if let Some(s) = v.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    out.insert(trimmed.to_owned());
                }
            }
        }
    }
}

/// One step whose practices or skills are affected because the new draft removes the step or
/// drops one or more classifier/decision labels (`05` Batch D #1–2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisappearingStepGroup {
    pub step_key: String,
    pub step_removed: bool,
    pub rule_count: usize,
    pub example_count: usize,
    pub skill_count: usize,
    pub missing_labels: Vec<String>,
}

/// Publish-view summary comparing a workflow draft's model steps and labels against active step
/// learnings and step skills (`05` Batch D #1–2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisappearingPracticesSummary {
    pub groups: Vec<DisappearingStepGroup>,
    pub target_steps: Vec<(String, ModelStep)>,
}

pub fn analyze_disappearing_practices(
    draft_source: &str,
    active_learnings: &[LearningView],
    active_skills: &[LayerSkillAttachment],
) -> DisappearingPracticesSummary {
    let new_steps = extract_model_step_labels_from_str(draft_source);
    let mut per_step: BTreeMap<String, (usize, usize, usize, BTreeSet<String>)> = BTreeMap::new();

    for l in active_learnings {
        let LearningScope::Step { step_key, .. } = &l.scope else {
            continue;
        };
        let entry = per_step.entry(step_key.clone()).or_default();
        match l.kind {
            LearningKind::Rule => entry.0 += 1,
            LearningKind::Example => {
                entry.1 += 1;
                if let Some(lbl) = l.label.as_deref()
                    && !new_steps
                        .get(step_key)
                        .is_some_and(|d| d.labels.contains(lbl))
                {
                    entry.3.insert(lbl.to_owned());
                }
            }
        }
    }
    for s in active_skills {
        let LayerSkillTarget::Step { step_key, .. } = &s.target else {
            continue;
        };
        per_step.entry(step_key.clone()).or_default().2 += 1;
    }

    let mut groups = Vec::new();
    for (step_key, (rule_count, example_count, skill_count, missing_labels)) in per_step {
        let step_removed = !new_steps.contains_key(&step_key);
        if step_removed || !missing_labels.is_empty() {
            groups.push(DisappearingStepGroup {
                step_key,
                step_removed,
                rule_count,
                example_count,
                skill_count,
                missing_labels: missing_labels.into_iter().collect(),
            });
        }
    }

    let target_steps = new_steps
        .into_iter()
        .map(|(k, d)| (k, d.step_type))
        .collect();

    DisappearingPracticesSummary {
        groups,
        target_steps,
    }
}

/// Returns true when a step learning is orphaned relative to a workflow's active/latest version
/// model steps (`step_key` absent, or `example` whose `label` is absent from that step's labels).
pub fn is_step_learning_orphaned(
    learning: &LearningView,
    active_steps: &BTreeMap<String, ModelStepDescriptor>,
) -> bool {
    let LearningScope::Step { step_key, .. } = &learning.scope else {
        return false;
    };
    let Some(desc) = active_steps.get(step_key) else {
        return true;
    };
    if learning.kind == LearningKind::Example {
        if let Some(lbl) = learning.label.as_deref() {
            return !desc.labels.contains(lbl);
        }
        return desc.step_type == ModelStep::AgentRun;
    }
    false
}
