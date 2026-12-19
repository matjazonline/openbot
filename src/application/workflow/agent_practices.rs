//! Practices (trusted learnings) frozen into every model step's preparation
//! (`plan/.archive/feedback-learning/01-learning-records-and-prompt-layers.md`).
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::workflow::registry::ModelStep,
    entities::{
        access_level::AccessLevel,
        learning::{LearningKind, LearningOriginKind},
    },
};

/// The scope layer a group of practices belongs to, rendered from least to most specific.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PracticeScope {
    Company,
    Department {
        id: Uuid,
        name: String,
        slug: String,
    },
    Desk {
        channel_id: Uuid,
    },
    Step {
        workflow_id: Uuid,
        step_key: String,
    },
}

impl PracticeScope {
    pub fn display_label(&self) -> String {
        match self {
            Self::Company => "Company".to_owned(),
            Self::Department { name, slug, .. } => format!("Department {name} ({slug})"),
            Self::Desk { .. } => "This desk".to_owned(),
            Self::Step { step_key, .. } => format!("This step ({step_key})"),
        }
    }
}

/// One frozen learning entry rendered into a model step's preamble.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedPractice {
    pub id: Uuid,
    pub kind: LearningKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub access_level: AccessLevel,
    pub origin: LearningOriginKind,
}

/// One ordered layer of frozen practices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PracticeGroup {
    pub scope: PracticeScope,
    pub entries: Vec<PreparedPractice>,
}

/// All practices frozen with a model step, ordered root -> department chain -> desk -> step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedPractices {
    pub groups: Vec<PracticeGroup>,
}

impl PreparedPractices {
    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|group| group.entries.is_empty())
    }

    pub fn max_access_level(&self) -> Option<AccessLevel> {
        self.groups
            .iter()
            .flat_map(|group| group.entries.iter())
            .map(|entry| entry.access_level)
            .max()
    }

    pub fn validate_for_step(&self, step: ModelStep) -> AppResult<()> {
        for group in &self.groups {
            if step != ModelStep::AgentRun && !matches!(group.scope, PracticeScope::Step { .. }) {
                return Err(AppError::BadRequest(
                    "Only step practices are allowed on classify and decide steps".into(),
                ));
            }
            for entry in &group.entries {
                match entry.kind {
                    LearningKind::Rule => {
                        if entry.label.is_some() {
                            return Err(AppError::BadRequest(
                                "Rule practices cannot carry an example label".into(),
                            ));
                        }
                    }
                    LearningKind::Example => {
                        if step == ModelStep::AgentRun
                            || !matches!(group.scope, PracticeScope::Step { .. })
                            || entry.label.as_deref().is_none_or(|l| l.trim().is_empty())
                        {
                            return Err(AppError::BadRequest(
                                "Example practices require a step scope on classify or decide"
                                    .into(),
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn render(&self, text: &mut String) {
        if self.is_empty() {
            return;
        }
        text.push_str(
            "\n\nPractices this company asks you to follow; later entries are more specific:",
        );
        for group in &self.groups {
            if group.entries.is_empty() {
                continue;
            }
            text.push('\n');
            text.push_str(&group.scope.display_label());
            text.push(':');
            for entry in group
                .entries
                .iter()
                .filter(|entry| entry.kind == LearningKind::Rule)
            {
                text.push_str("\n- ");
                text.push_str(&entry.text);
            }
            let mut examples = group
                .entries
                .iter()
                .filter(|entry| entry.kind == LearningKind::Example)
                .peekable();
            if examples.peek().is_some() {
                text.push_str("\nExample data (JSON input → label):");
                for entry in examples {
                    text.push('\n');
                    text.push_str(&json_string(&entry.text));
                    text.push_str(" → ");
                    text.push_str(&json_string(entry.label.as_deref().unwrap_or_default()));
                }
                text.push_str("\nEnd example data.");
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn rendered_text(&self) -> String {
        let mut out = String::new();
        self.render(&mut out);
        out
    }
}

fn json_string(value: &str) -> String {
    serde_json::Value::String(value.to_owned())
        .to_string()
        .replace('\u{0085}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}
