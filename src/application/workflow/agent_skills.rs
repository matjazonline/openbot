//! Frozen skills attached to a model step (`plan/.archive/feedback-learning` 04 Batches B & C).
//!
//! `PreparedSkills` records the exact skill revisions and layers included for a prepared step,
//! plus any layer skills withheld due to unit reachability (`skill.unit_unavailable`).
//! On `agent.run`, skills render inline when total instructions bytes `<= INLINE_SKILL_BYTES`
//! (8 KiB) and on demand via `read_skill` above that threshold. `ai.classify` and
//! `decision.agent` steps accept only step skills, always inline, totaling at most
//! `MAX_MODEL_ONLY_STEP_SKILL_BYTES` (4 KiB).

use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{AgentToolTarget, PreparedTool};
use crate::{
    app_error::{AppError, AppResult},
    application::{
        agent::{AgentModelToolName, ResolvedAgentSkill},
        workflow::registry::ModelStep,
    },
    domain::workflow::TypeName,
    entities::{
        agent_capability::{AgentBuiltinTool, AgentToolAlias},
        skill::{
            INLINE_SKILL_BYTES, MAX_MODEL_ONLY_STEP_SKILL_BYTES, MAX_SKILL_INSTRUCTIONS_BYTES,
            TOO_LARGE_FOR_STEP_CODE, UNIT_UNAVAILABLE_CODE,
        },
    },
};

/// Which layer contributed a skill to a prepared step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillLayer {
    Agent,
    Department,
    Desk,
    Step,
}

impl SkillLayer {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Department => "department",
            Self::Desk => "desk",
            Self::Step => "step",
        }
    }
}

/// Whether the step's skills are rendered inline in the preamble or exposed via `read_skill`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillRenderMode {
    #[default]
    Inline,
    OnDemand,
}

impl SkillRenderMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inline => "inline",
            Self::OnDemand => "on_demand",
        }
    }
}

/// One skill revision frozen into a prepared model step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedSkill {
    pub skill_id: Uuid,
    pub revision_id: Uuid,
    pub revision_number: i32,
    pub access_level: crate::entities::access_level::AccessLevel,
    /// Descriptive slug at the time the revision was written.
    pub slug: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub layer: SkillLayer,
}

/// One layer skill withheld at preparation because the run's desk department does not reach
/// the skill's owning unit (`skill.unit_unavailable`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithheldSkill {
    pub skill_id: Uuid,
    pub revision_id: Uuid,
    pub revision_number: i32,
    pub slug: String,
    pub name: String,
    pub layer: SkillLayer,
    pub reason: String,
}

/// Complete frozen skill set for a model step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedSkills {
    pub mode: SkillRenderMode,
    pub items: Vec<PreparedSkill>,
    pub withheld: Vec<WithheldSkill>,
}

impl PreparedSkills {
    pub fn empty() -> Self {
        Self {
            mode: SkillRenderMode::Inline,
            items: Vec::new(),
            withheld: Vec::new(),
        }
    }

    pub fn from_agent_skills(skills: &[ResolvedAgentSkill]) -> Self {
        let items: Vec<PreparedSkill> = skills
            .iter()
            .filter(|assigned| {
                assigned.skill.access_level == crate::entities::access_level::AccessLevel::PUBLIC
            })
            .map(|assigned| PreparedSkill {
                skill_id: assigned.skill.skill_id,
                revision_id: assigned.skill.revision_id,
                revision_number: assigned.skill.revision_number.max(1),
                access_level: assigned.skill.access_level,
                slug: assigned.skill.name.as_str().to_owned(),
                name: if assigned.skill.display_name.is_empty() {
                    assigned.skill.name.as_str().to_owned()
                } else {
                    assigned.skill.display_name.clone()
                },
                description: assigned.skill.description.clone(),
                instructions: assigned.skill.instructions.clone(),
                layer: SkillLayer::Agent,
            })
            .collect();
        let total_bytes: usize = items.iter().map(|s| s.instructions.len()).sum();
        let mode = if total_bytes <= INLINE_SKILL_BYTES {
            SkillRenderMode::Inline
        } else {
            SkillRenderMode::OnDemand
        };
        Self {
            mode,
            items,
            withheld: Vec::new(),
        }
    }

    pub fn from_collected(
        step: ModelStep,
        items: Vec<PreparedSkill>,
        withheld: Vec<WithheldSkill>,
    ) -> AppResult<Self> {
        let total_bytes: usize = items.iter().map(|s| s.instructions.len()).sum();
        let mode = match step {
            ModelStep::AgentRun => {
                if total_bytes <= INLINE_SKILL_BYTES {
                    SkillRenderMode::Inline
                } else {
                    SkillRenderMode::OnDemand
                }
            }
            ModelStep::Classify | ModelStep::Decide => SkillRenderMode::Inline,
        };
        let prepared = Self {
            mode,
            items,
            withheld,
        };
        prepared.validate_for_step(step)?;
        Ok(prepared)
    }

    pub fn total_instructions_bytes(&self) -> usize {
        self.items.iter().map(|s| s.instructions.len()).sum()
    }

    pub fn max_access_level(&self) -> Option<crate::entities::access_level::AccessLevel> {
        self.items.iter().map(|skill| skill.access_level).max()
    }

    pub fn validate_for_step(&self, step: ModelStep) -> AppResult<()> {
        if self.items.len() > 128 || self.withheld.len() > 128 {
            return Err(AppError::BadRequest(
                "Prepared step exceeds maximum skill count".into(),
            ));
        }
        let mut total_bytes: usize = 0;
        for item in &self.items {
            if item.revision_number < 1
                || item.slug.trim().is_empty()
                || item.instructions.is_empty()
                || item.instructions.len() > MAX_SKILL_INSTRUCTIONS_BYTES
            {
                return Err(AppError::BadRequest(
                    "Prepared skill entry is invalid".into(),
                ));
            }
            if step != ModelStep::AgentRun && item.layer != SkillLayer::Step {
                return Err(AppError::BadRequest(
                    "Model-only steps accept only step skills".into(),
                ));
            }
            total_bytes = total_bytes.saturating_add(item.instructions.len());
        }
        for withheld in &self.withheld {
            if withheld.revision_number < 1
                || !matches!(
                    withheld.reason.as_str(),
                    UNIT_UNAVAILABLE_CODE | "skill.above_read_ceiling" | "skill.pinned"
                )
            {
                return Err(AppError::BadRequest(
                    "Withheld skill entry is invalid".into(),
                ));
            }
            if step != ModelStep::AgentRun && withheld.layer != SkillLayer::Step {
                return Err(AppError::BadRequest(
                    "Model-only steps only track step skills".into(),
                ));
            }
        }
        match step {
            ModelStep::AgentRun => {
                let expected = if total_bytes <= INLINE_SKILL_BYTES {
                    SkillRenderMode::Inline
                } else {
                    SkillRenderMode::OnDemand
                };
                if self.mode != expected {
                    return Err(AppError::BadRequest(
                        "Prepared skills render mode disagrees with instruction byte total".into(),
                    ));
                }
            }
            ModelStep::Classify | ModelStep::Decide => {
                if self.mode != SkillRenderMode::Inline {
                    return Err(AppError::BadRequest(
                        "Model-only steps must render step skills inline".into(),
                    ));
                }
                if total_bytes > MAX_MODEL_ONLY_STEP_SKILL_BYTES {
                    return Err(AppError::BadRequest(format!(
                        "{TOO_LARGE_FOR_STEP_CODE}: step skills total {total_bytes} bytes, exceeding the {MAX_MODEL_ONLY_STEP_SKILL_BYTES}-byte limit for model-only steps."
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn render(&self, text: &mut String) {
        if self.items.is_empty() {
            return;
        }
        match self.mode {
            SkillRenderMode::Inline => {
                for skill in &self.items {
                    text.push_str("\n\nSkill ");
                    text.push_str(&skill.slug);
                    text.push_str(" (");
                    text.push_str(skill.layer.as_str());
                    text.push_str("):\n");
                    text.push_str(&skill.instructions);
                }
            }
            SkillRenderMode::OnDemand => {
                text.push_str("\n\nAvailable skills (call read_skill with a listed revision_id to read its full instructions):");
                for skill in &self.items {
                    text.push_str("\n- ");
                    text.push_str(&skill.slug);
                    text.push_str(" (");
                    text.push_str(skill.layer.as_str());
                    text.push_str("): ");
                    text.push_str(&skill.description);
                    text.push_str(" [revision_id: ");
                    text.push_str(&skill.revision_id.to_string());
                    text.push(']');
                }
            }
        }
    }

    pub fn find_revision(&self, revision_id: Uuid) -> Option<&PreparedSkill> {
        self.items
            .iter()
            .find(|skill| skill.revision_id == revision_id)
    }
}

/// Built-in `read_skill` tool injected automatically on `agent.run` when `skills.mode == OnDemand`.
pub fn read_skill_prepared_tool() -> AppResult<PreparedTool> {
    let alias = AgentToolAlias::parse(AgentBuiltinTool::ReadSkill.name())
        .map_err(|_| AppError::Internal("Invalid read_skill alias".into()))?;
    let name = TypeName::parse(AgentBuiltinTool::ReadSkill.name())
        .map_err(|_| AppError::Internal("Invalid read_skill name".into()))?;
    Ok(PreparedTool {
        declared: AgentModelToolName::for_alias(&alias)?,
        origin: None,
        name,
        input_schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["revision_id"],
            "properties": {
                "revision_id": {
                    "type": "string",
                    "format": "uuid",
                    "description": "Revision identifier listed in the step's available skills."
                }
            }
        }),
        target: AgentToolTarget::ReadSkill,
    })
}
