//! Reusable skill instructions and their supporting directory files. Native filesystem harnesses
//! can use these assets; storing a script never grants a hosted model a process-execution tool.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::entities::{creation::CreationProvenance, value_objects::SkillSlug};

/// The workflow publication bound on any one prompt text (`registry::MAX_TEXT`), in UTF-8 bytes.
/// Checked here so a skill that saves is a skill that publishes; a static assertion beside the
/// publication check keeps the two from drifting.
pub const MAX_SKILL_INSTRUCTIONS_BYTES: usize = 16_384;
pub const MAX_SKILL_DESCRIPTION_CHARS: usize = 500;
pub const MAX_SKILL_NAME_CHARS: usize = 120;
/// Maximum number of skills attached to one department, desk, or workflow step layer.
pub const MAX_LAYER_SKILLS_PER_TARGET: usize = 8;
/// Inline skill instructions threshold on `agent.run` (8 KiB). Above this, `read_skill` is offered.
pub const INLINE_SKILL_BYTES: usize = 8_192;
/// Maximum total instructions bytes for step skills on `ai.classify` and `decision.agent` steps.
pub const MAX_MODEL_ONLY_STEP_SKILL_BYTES: usize = 4_096;

pub const TOOLS_ON_LAYER_CODE: &str = "skill.tools_on_layer";
pub const TOO_LARGE_FOR_STEP_CODE: &str = "skill.too_large_for_step";

pub(crate) fn model_only_step_skill_limit(step: &str, total: usize) -> Option<String> {
    (total > MAX_MODEL_ONLY_STEP_SKILL_BYTES).then(|| format!(
        "step '{step}' is a model-only step and its attached step skills total {total} bytes (limit {MAX_MODEL_ONLY_STEP_SKILL_BYTES} bytes)."
    ))
}
pub const UNIT_UNAVAILABLE_CODE: &str = "skill.unit_unavailable";

/// One skill as it is stored and edited (projected with its current revision).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    pub id: Uuid,
    /// `None` identifies an operator-managed definition in the global skill library.
    #[serde(default)]
    pub company_id: Option<Uuid>,
    /// The unit that owns a company skill (Plan07); `None` exactly for library skills.
    #[serde(default)]
    pub unit_id: Option<Uuid>,
    pub slug: SkillSlug,
    pub current_revision_id: Uuid,
    pub revision_number: i32,
    pub access_level: super::access_level::AccessLevel,
    pub name: String,
    /// The subtitle a picker shows.
    pub description: String,
    pub instructions: String,
    pub files: Vec<super::skill_bundle::SkillFile>,
    #[serde(default)]
    pub required_tools: Vec<String>,
    pub created_by: CreationProvenance,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Lists and pickers carry metadata; supporting file bytes are explicit detail/publication reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillSummary {
    pub id: Uuid,
    pub company_id: Option<Uuid>,
    #[serde(default)]
    pub unit_id: Option<Uuid>,
    pub slug: SkillSlug,
    pub current_revision_id: Uuid,
    pub revision_number: i32,
    pub access_level: super::access_level::AccessLevel,
    pub name: String,
    pub description: String,
    pub updated_at: DateTime<Utc>,
    pub file_count: usize,
    #[serde(default)]
    pub required_tool_count: usize,
}

/// How a skill revision came into existence (`plan/.archive/feedback-learning` 04 Batch D).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillRevisionSource {
    Manual,
    ReviewedFold,
    Restore,
}

impl SkillRevisionSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::ReviewedFold => "reviewed_fold",
            Self::Restore => "restore",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::ReviewedFold => "Reviewed fold",
            Self::Restore => "Restore",
        }
    }
}

/// One immutable revision of a skill (`public.skill_revisions`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillRevision {
    pub id: Uuid,
    pub company_id: Option<Uuid>,
    pub skill_id: Uuid,
    pub number: i32,
    pub slug: SkillSlug,
    pub access_level: super::access_level::AccessLevel,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub files: Vec<super::skill_bundle::SkillFile>,
    pub required_tools: Vec<String>,
    pub created_by: CreationProvenance,
    pub decision_id: Option<Uuid>,
    pub restored_from_id: Option<Uuid>,
    pub restored_from_number: Option<i32>,
    pub created_at: DateTime<Utc>,
}

impl SkillRevision {
    pub fn source(&self) -> SkillRevisionSource {
        if self.restored_from_id.is_some() {
            SkillRevisionSource::Restore
        } else if self.decision_id.is_some() {
            SkillRevisionSource::ReviewedFold
        } else {
            SkillRevisionSource::Manual
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillRevisionSummary {
    pub id: Uuid,
    pub number: i32,
    pub access_level: super::access_level::AccessLevel,
    pub readable: bool,
    pub created_by: Option<CreationProvenance>,
    pub source: Option<SkillRevisionSource>,
    pub restored_from_id: Option<Uuid>,
    pub restored_from_number: Option<i32>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Default, Serialize)]
pub struct SkillRevisionPage {
    pub entries: Vec<SkillRevisionSummary>,
    pub next_before: Option<i32>,
}

/// Where a skill can be attached outside an agent (`public.layer_skills`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerSkillLayer {
    Department,
    Desk,
    Step,
}

impl LayerSkillLayer {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Department => "department",
            Self::Desk => "desk",
            Self::Step => "step",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "department" => Some(Self::Department),
            "desk" => Some(Self::Desk),
            "step" => Some(Self::Step),
            _ => None,
        }
    }
}

/// Target scope of a layer skill attachment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "layer", rename_all = "snake_case")]
pub enum LayerSkillTarget {
    Department { department_id: Uuid },
    Desk { channel_id: Uuid },
    Step { workflow_id: Uuid, step_key: String },
}

impl LayerSkillTarget {
    pub const fn layer(&self) -> LayerSkillLayer {
        match self {
            Self::Department { .. } => LayerSkillLayer::Department,
            Self::Desk { .. } => LayerSkillLayer::Desk,
            Self::Step { .. } => LayerSkillLayer::Step,
        }
    }
}

/// One attached skill on a department, desk, or workflow step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerSkillAttachment {
    pub id: Uuid,
    pub company_id: Uuid,
    pub skill_id: Uuid,
    pub skill_slug: SkillSlug,
    pub skill_name: String,
    pub skill_description: String,
    pub skill_access_level: super::access_level::AccessLevel,
    pub restricted: bool,
    pub skill_unit_id: Uuid,
    pub current_revision_id: Uuid,
    pub current_revision_number: i32,
    pub instructions_bytes: usize,
    pub target: LayerSkillTarget,
    pub position: i16,
    pub created_by: CreationProvenance,
    pub created_at: DateTime<Utc>,
}

/// Non-blocking warning when attaching a step skill that a bound desk in another department
/// would withhold (`plan/.archive/feedback-learning` 04 B5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerSkillWarning {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<Uuid>,
    pub channel_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub department_id: Option<Uuid>,
    pub department_name: String,
    pub message: String,
}

/// Access-scoped "Where used" entry for a layer attachment on the company skills page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillLayerUse {
    pub attachment_id: Uuid,
    pub layer: LayerSkillLayer,
    pub target_label: String,
    pub step_key: Option<String>,
    pub position: i16,
}

/// Access-scoped "Where used" entry for an agent revision pinning a skill revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillAgentRevisionUse {
    pub agent_id: Uuid,
    pub agent_name: String,
    pub agent_revision_id: Uuid,
    pub is_active: bool,
    pub skill_revision_id: Uuid,
    pub skill_revision_number: Option<i32>,
}

/// Access-scoped usage overview for one company skill (`FBL-P04-G1-F6`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillWhereUsed {
    pub layers: Vec<SkillLayerUse>,
    pub agent_revisions: Vec<SkillAgentRevisionUse>,
    pub hidden_layer_count: u64,
    pub hidden_count: u64,
}

impl SkillSummary {
    pub fn validate(&self) -> Result<(), String> {
        validate_bounded_text("A skill name", &self.name, MAX_SKILL_NAME_CHARS)?;
        validate_bounded_text(
            "A skill description",
            &self.description,
            MAX_SKILL_DESCRIPTION_CHARS,
        )?;
        if self.file_count > super::skill_bundle::MAX_SKILL_FILES {
            return Err("Invalid skill file count.".into());
        }
        Ok(())
    }
}

impl From<&Skill> for SkillSummary {
    fn from(skill: &Skill) -> Self {
        Self {
            id: skill.id,
            company_id: skill.company_id,
            unit_id: skill.unit_id,
            slug: skill.slug.clone(),
            current_revision_id: skill.current_revision_id,
            revision_number: skill.revision_number,
            access_level: skill.access_level,
            name: skill.name.clone(),
            description: skill.description.clone(),
            updated_at: skill.updated_at,
            file_count: skill.files.len(),
            required_tool_count: skill.required_tools.len(),
        }
    }
}
impl From<Skill> for SkillSummary {
    fn from(skill: Skill) -> Self {
        (&skill).into()
    }
}

impl Skill {
    pub fn is_library(&self) -> bool {
        self.company_id.is_none()
    }

    /// Whether this skill is one a harness can be asked to run, with the reason if it is not.
    ///
    /// Pure and synchronous: no `async`, no persistence, no mocks in its tests. Every rule here is
    /// a run-time failure moved to write time, where it can be shown on the form that caused it
    /// instead of ending a mail thread in silence.
    pub fn validate(&self) -> Result<(), String> {
        validate_bounded_text("A skill name", &self.name, MAX_SKILL_NAME_CHARS)?;
        validate_bounded_text(
            "A skill description",
            &self.description,
            MAX_SKILL_DESCRIPTION_CHARS,
        )?;

        if self.instructions.trim().is_empty() {
            return Err("A skill's instructions are required.".to_string());
        }
        if self.instructions.len() > MAX_SKILL_INSTRUCTIONS_BYTES {
            return Err(format!(
                "A skill's instructions may be at most {MAX_SKILL_INSTRUCTIONS_BYTES} bytes."
            ));
        }
        super::skill_bundle::validate_skill_files(&self.files)?;
        super::skill_bundle::native_skill_markdown(
            self.slug.as_str(),
            &self.description,
            &self.instructions,
        )?;
        Ok(())
    }
}

fn validate_bounded_text(subject: &str, value: &str, max_chars: usize) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{subject} is required."));
    }
    if value.chars().count() > max_chars {
        return Err(format!("{subject} may be at most {max_chars} characters."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(instructions: &str) -> Skill {
        Skill {
            access_level: crate::entities::access_level::AccessLevel::PUBLIC,
            unit_id: None,
            files: Vec::new(),
            required_tools: Vec::new(),
            id: Uuid::new_v4(),
            company_id: Some(Uuid::new_v4()),
            slug: SkillSlug::parse("triage-invoice").expect("a well-formed slug"),
            current_revision_id: Uuid::new_v4(),
            revision_number: 1,
            name: "Triage an invoice".to_string(),
            description: "Decide whether an invoice needs a human.".to_string(),
            instructions: instructions.to_string(),
            created_by: CreationProvenance::system(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn a_skill_with_instructions_is_accepted() {
        assert_eq!(
            skill("Read the invoice.\n\nSummarise it.").validate(),
            Ok(())
        );
    }

    #[test]
    fn blank_instructions_are_refused() {
        let error = skill("   ").validate().expect_err("no instructions");
        assert!(error.contains("required"), "{error}");
    }

    /// The bound is the publication one, in bytes: text that fits in characters but not in bytes
    /// would save and then fail every workflow that names the skill.
    #[test]
    fn instructions_are_bounded_in_bytes_not_characters() {
        assert_eq!(
            skill(&"x".repeat(MAX_SKILL_INSTRUCTIONS_BYTES)).validate(),
            Ok(())
        );
        let multibyte = "é".repeat(MAX_SKILL_INSTRUCTIONS_BYTES / 2 + 1);
        assert!(multibyte.chars().count() < MAX_SKILL_INSTRUCTIONS_BYTES);
        let error = skill(&multibyte).validate().expect_err("too many bytes");
        assert!(error.contains("bytes"), "{error}");
    }

    #[test]
    fn a_blank_description_is_refused() {
        let mut blank = skill("Answer.");
        blank.description = " ".into();
        assert!(blank.validate().is_err());
    }
}
