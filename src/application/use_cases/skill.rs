//! Authorized skill-library operations and the capability snapshot used by agent execution.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tracing::instrument;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    entities::{
        agent::Agent,
        creation::CreationProvenance,
        skill::{
            LayerSkillAttachment, LayerSkillTarget, LayerSkillWarning, Skill, SkillRevision,
            SkillSummary, SkillWhereUsed,
        },
        user::Caller,
        value_objects::SkillSlug,
    },
    use_cases::{caller::require_operator, company::CompanyPersistence},
};

/// Result of attaching a skill to a department, desk, or workflow step layer.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AttachLayerSkillResult {
    pub attachment: LayerSkillAttachment,
    pub warnings: Vec<LayerSkillWarning>,
}

pub const MAX_SKILL_PAGE_SIZE: u16 = 100;

#[derive(Debug, Clone)]
pub struct SkillWrite {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    /// Omit on an edit to keep the current revision's level.
    pub access_level: Option<crate::entities::access_level::AccessLevel>,
    /// None preserves stored assets on update; an explicit empty list clears them.
    pub files: Option<Vec<crate::entities::skill_bundle::SkillFile>>,
    /// Workflow tools an agent must grant for this skill (06-D5); `None` keeps them.
    pub required_tools: Option<Vec<crate::domain::workflow::TypeName>>,
    pub created_by: Option<CreationProvenance>,
}

impl SkillWrite {
    pub(crate) fn normalize(&mut self) -> AppResult<()> {
        super::agent::validate_workflow_names(self.required_tools.as_deref(), "required tools")?;
        self.slug = self.slug.trim().to_ascii_lowercase();
        self.name = self.name.trim().to_string();
        self.description = self.description.trim().to_string();
        // SKILL.md is a file: preserve its body and final newline exactly.
        if let Some(files) = &mut self.files {
            files.sort_by(|a, b| a.path.cmp(&b.path));
        }

        let slug = SkillSlug::parse(&self.slug).map_err(AppError::BadRequest)?;
        let now = Utc::now();
        let candidate = Skill {
            id: Uuid::nil(),
            company_id: None,
            unit_id: None,
            slug,
            current_revision_id: Uuid::nil(),
            revision_number: 1,
            access_level: self
                .access_level
                .unwrap_or(crate::entities::access_level::AccessLevel::PUBLIC),
            name: self.name.clone(),
            description: self.description.clone(),
            instructions: self.instructions.clone(),
            files: self.files.clone().unwrap_or_default(),
            required_tools: self
                .required_tools
                .as_ref()
                .map(|tools| tools.iter().map(|t| t.as_str().to_owned()).collect())
                .unwrap_or_default(),
            created_by: CreationProvenance::system(),
            created_at: now,
            updated_at: now,
        };
        candidate.validate().map_err(AppError::BadRequest)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillCursor {
    pub updated_at: DateTime<Utc>,
    pub id: Uuid,
}

#[derive(Debug, Clone, Copy)]
pub struct SkillPageRequest {
    pub before: Option<SkillCursor>,
    pub limit: u16,
}

impl SkillPageRequest {
    pub fn validate(self) -> AppResult<Self> {
        if self.limit == 0 || self.limit > MAX_SKILL_PAGE_SIZE {
            return Err(AppError::BadRequest(format!(
                "Skill page size must be between 1 and {MAX_SKILL_PAGE_SIZE}."
            )));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SkillPage {
    pub items: Vec<SkillSummary>,
    pub next: Option<SkillCursor>,
}

impl SkillPage {
    pub fn from_probe(mut items: Vec<SkillSummary>, limit: u16) -> Self {
        let has_more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        let next = has_more.then(|| {
            let last = items
                .last()
                .expect("a non-empty probed page has a last item");
            SkillCursor {
                updated_at: last.updated_at,
                id: last.id,
            }
        });
        Self { items, next }
    }
}

#[async_trait]
pub trait SkillManagementPersistence: Send + Sync {
    async fn create_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        unit_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill>;
    async fn create_library(&self, write: SkillWrite) -> AppResult<Skill>;
    async fn copy_library_to_company(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        skill_id: Uuid,
        created_by: CreationProvenance,
    ) -> AppResult<Skill>;
    async fn get_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<Option<Skill>>;
    async fn managed_skill_unit(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<Option<Uuid>>;
    async fn get_library(&self, skill_id: Uuid) -> AppResult<Option<Skill>>;
    /// Company skills owned by one of `units`.
    async fn list_company_page(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        units: &[Uuid],
        page: SkillPageRequest,
    ) -> AppResult<SkillPage>;
    async fn count_company(&self, company_id: Uuid, units: &[Uuid]) -> AppResult<u64>;
    /// The skills offered for an agent (Plan07 decision d): those in the agent's own reach, or,
    /// for an agent not created yet, in reach of a unit `author` manages (where it can be placed).
    async fn list_authoring_page(
        &self,
        company_id: Uuid,
        author: Uuid,
        agent: Option<Uuid>,
        page: SkillPageRequest,
    ) -> AppResult<SkillPage>;
    async fn list_library_page(&self, page: SkillPageRequest) -> AppResult<SkillPage>;
    /// Writes apply atomically under `workflow::management::begin`, verifying the actor manages
    /// the skill's current unit, checking `expected_revision_id`, enforcing layer constraints,
    /// appending a new immutable revision with `CreationProvenance::user(actor)`, and advancing
    /// `skills.current_revision_id`.
    async fn update_company(
        &self,
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill>;
    /// Restore a prior revision by appending a copy with `restored_from_id = source_revision_id`.
    async fn restore_company(
        &self,
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        source_revision_id: Uuid,
    ) -> AppResult<Skill>;
    async fn list_revisions(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        before: Option<i32>,
    ) -> AppResult<crate::entities::skill::SkillRevisionPage>;
    async fn get_revision(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        revision_id: Uuid,
    ) -> AppResult<Option<SkillRevision>>;
    async fn where_used(
        &self,
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<SkillWhereUsed>;
    async fn update_library(
        &self,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill>;
    async fn delete_company(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<()>;
    async fn delete_library(&self, skill_id: Uuid) -> AppResult<()>;
    /// Move a company skill to another unit; the actor must manage both (Plan07 01B.4).
    async fn move_company(
        &self,
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        target: Uuid,
    ) -> AppResult<crate::application::ports::unit_resources::MovedResource>;
    async fn list_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
    ) -> AppResult<Vec<LayerSkillAttachment>>;
    async fn list_workflow_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        workflow_id: Uuid,
    ) -> AppResult<Vec<LayerSkillAttachment>>;
    async fn list_attachable_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
    ) -> AppResult<Vec<SkillSummary>>;
    async fn attach_layer_skill(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        skill_id: Uuid,
    ) -> AppResult<AttachLayerSkillResult>;
    async fn reorder_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        attachment_ids: &[Uuid],
    ) -> AppResult<Vec<LayerSkillAttachment>>;
    async fn detach_layer_skill(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        attachment_id: Uuid,
    ) -> AppResult<()>;
}

#[derive(Debug, Clone)]
pub struct StoredAgentCapabilities {
    pub agent: Agent,
    pub skills: Vec<SkillSummary>,
}

#[async_trait]
pub trait AgentCapabilityReader: Send + Sync {
    async fn load_capabilities(
        &self,
        company_id: Uuid,
        agent_id: Uuid,
        viewer: Option<Uuid>,
    ) -> AppResult<Option<StoredAgentCapabilities>>;
}

fn skill_not_found() -> AppError {
    AppError::NotFound("Skill not found in this company.".into())
}

pub struct SkillUseCases {
    persistence: Arc<dyn SkillManagementPersistence>,
    companies: Arc<dyn CompanyPersistence>,
    capabilities: Arc<dyn AgentCapabilityReader>,
}

impl SkillUseCases {
    pub fn new(
        persistence: Arc<dyn SkillManagementPersistence>,
        companies: Arc<dyn CompanyPersistence>,
        capabilities: Arc<dyn AgentCapabilityReader>,
    ) -> Self {
        Self {
            persistence,
            companies,
            capabilities,
        }
    }

    /// A skill belongs to a unit, and whoever manages that unit configures it (Plan07, user
    /// decision a). Entry needs some unit; each skill is then checked against its own unit.
    pub async fn verify_skill_manager(&self, user_id: Uuid, company_id: Uuid) -> AppResult<()> {
        crate::application::ports::administration::require_management(
            self.companies.as_ref(),
            user_id,
            crate::domain::workflow::CompanyId::new(company_id),
            crate::application::ports::administration::ManagementTarget::AnyUnit,
        )
        .await?;
        Ok(())
    }

    /// Whether this person configures any unit's skills: the Skills tab is editable for them.
    pub async fn manages_skills(&self, user_id: Uuid, company_id: Uuid) -> AppResult<bool> {
        match self.verify_skill_manager(user_id, company_id).await {
            Ok(()) => Ok(true),
            Err(AppError::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// The units whose skills this person configures.
    async fn managed_units(&self, user_id: Uuid, company_id: Uuid) -> AppResult<Vec<Uuid>> {
        self.verify_skill_manager(user_id, company_id).await?;
        Ok(self
            .companies
            .managed_units(user_id, crate::domain::workflow::CompanyId::new(company_id))
            .await?
            .into_iter()
            .map(|unit| unit.as_uuid())
            .collect())
    }

    /// The company skill and its unit, when this person manages that unit; otherwise the same
    /// not-found as a skill of another company.
    async fn managed_skill(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<Option<(Skill, Uuid)>> {
        self.verify_skill_manager(user_id, company_id).await?;
        let Some(skill) = self
            .persistence
            .get_company(user_id, company_id, skill_id)
            .await?
        else {
            return Ok(None);
        };
        let unit = skill
            .unit_id
            .ok_or_else(|| AppError::Internal("A company skill has no unit".into()))?;
        let managed = crate::application::ports::administration::manages_unit(
            self.companies.as_ref(),
            user_id,
            crate::domain::workflow::CompanyId::new(company_id),
            crate::entities::department::DepartmentId::new(unit),
        )
        .await?;
        Ok(managed.then_some((skill, unit)))
    }

    async fn require_managed_skill_unit(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<Uuid> {
        self.verify_skill_manager(user_id, company_id).await?;
        self.persistence
            .managed_skill_unit(user_id, company_id, skill_id)
            .await?
            .ok_or_else(skill_not_found)
    }

    async fn creation_unit(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        unit: Option<Uuid>,
    ) -> AppResult<Uuid> {
        Ok(
            crate::application::ports::administration::resource_creation_unit(
                self.companies.as_ref(),
                user_id,
                crate::domain::workflow::CompanyId::new(company_id),
                unit.map(crate::entities::department::DepartmentId::new),
            )
            .await?
            .as_uuid(),
        )
    }

    pub fn verify_library_operator(&self, caller: &Caller) -> AppResult<()> {
        require_operator(caller)
    }

    /// The ordered capability relationships stored for one company agent, for its manager's
    /// editor. The capability reader scopes the agent in the same query; the second check keeps a
    /// global library agent from being mistaken for a company-owned one.
    pub async fn company_agent_capabilities(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        agent_id: Uuid,
    ) -> AppResult<Option<StoredAgentCapabilities>> {
        crate::application::ports::administration::require_management(
            self.companies.as_ref(),
            user_id,
            crate::domain::workflow::CompanyId::new(company_id),
            crate::application::ports::administration::ManagementTarget::Agent(
                crate::entities::agent_capability::AgentId::new(agent_id),
            ),
        )
        .await?;
        Ok(self
            .capabilities
            .load_capabilities(company_id, agent_id, Some(user_id))
            .await?
            .filter(|stored| stored.agent.company_id == Some(company_id)))
    }

    /// The ordered skills attached to an operator-managed library agent. Passing a nil execution
    /// company is deliberate: global agents are selectable for every company and the persistence
    /// predicate admits only the global row when no company has that id.
    pub async fn library_agent_capabilities(
        &self,
        agent_id: Uuid,
    ) -> AppResult<Option<StoredAgentCapabilities>> {
        Ok(self
            .capabilities
            .load_capabilities(Uuid::nil(), agent_id, None)
            .await?
            .filter(|stored| stored.agent.is_library()))
    }

    #[instrument(skip_all, fields(%user_id, %company_id))]
    pub async fn create_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        unit: Option<Uuid>,
        mut write: SkillWrite,
    ) -> AppResult<Skill> {
        let unit = self.creation_unit(user_id, company_id, unit).await?;
        write.created_by = Some(CreationProvenance::user(user_id));
        write.normalize()?;
        self.persistence
            .create_company(user_id, company_id, unit, write)
            .await
    }

    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn get_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<Option<Skill>> {
        Ok(self
            .managed_skill(user_id, company_id, skill_id)
            .await?
            .map(|(skill, _)| skill))
    }

    #[instrument(skip_all, fields(%user_id, %company_id))]
    pub async fn list_company_page(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        page: SkillPageRequest,
    ) -> AppResult<SkillPage> {
        let units = self.managed_units(user_id, company_id).await?;
        self.persistence
            .list_company_page(user_id, company_id, &units, page.validate()?)
            .await
    }

    /// The skills offered when choosing an agent's skills: any unit manager may read them
    /// (Plan06 U3), limited to what the agent can use (Plan07 decision d), unlike the
    /// configuration list, which shows only managed units' skills.
    pub async fn list_authoring_page(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        agent: Option<Uuid>,
        page: SkillPageRequest,
    ) -> AppResult<SkillPage> {
        self.verify_skill_manager(user_id, company_id).await?;
        self.persistence
            .list_authoring_page(company_id, user_id, agent, page.validate()?)
            .await
    }

    pub async fn count_company(&self, user_id: Uuid, company_id: Uuid) -> AppResult<u64> {
        let units = self.managed_units(user_id, company_id).await?;
        self.persistence.count_company(company_id, &units).await
    }

    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn update_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        mut write: SkillWrite,
    ) -> AppResult<Skill> {
        write.created_by = Some(CreationProvenance::user(user_id));
        write.normalize()?;
        self.persistence
            .update_company(user_id, company_id, skill_id, expected_revision_id, write)
            .await
    }

    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn restore_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        source_revision_id: Uuid,
    ) -> AppResult<Skill> {
        self.persistence
            .restore_company(
                user_id,
                company_id,
                skill_id,
                expected_revision_id,
                source_revision_id,
            )
            .await
    }

    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn list_revisions(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        before: Option<i32>,
    ) -> AppResult<crate::entities::skill::SkillRevisionPage> {
        self.require_managed_skill_unit(user_id, company_id, skill_id)
            .await?;
        self.persistence
            .list_revisions(user_id, company_id, skill_id, before)
            .await
    }

    pub async fn get_revision(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        revision_id: Uuid,
    ) -> AppResult<SkillRevision> {
        self.require_managed_skill_unit(user_id, company_id, skill_id)
            .await?;
        self.persistence
            .get_revision(user_id, company_id, skill_id, revision_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Skill revision not found.".into()))
    }

    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn where_used(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<SkillWhereUsed> {
        self.require_managed_skill_unit(user_id, company_id, skill_id)
            .await?;
        self.persistence
            .where_used(user_id, company_id, skill_id)
            .await
    }

    pub async fn list_layer_skills(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
    ) -> AppResult<Vec<LayerSkillAttachment>> {
        self.persistence
            .list_layer_skills(user_id, company_id, target)
            .await
    }

    pub async fn list_workflow_layer_skills(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        workflow_id: Uuid,
    ) -> AppResult<Vec<LayerSkillAttachment>> {
        self.persistence
            .list_workflow_layer_skills(user_id, company_id, workflow_id)
            .await
    }

    pub async fn list_attachable_layer_skills(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
    ) -> AppResult<Vec<SkillSummary>> {
        self.persistence
            .list_attachable_layer_skills(user_id, company_id, target)
            .await
    }

    pub async fn attach_layer_skill(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        skill_id: Uuid,
    ) -> AppResult<AttachLayerSkillResult> {
        self.persistence
            .attach_layer_skill(user_id, company_id, target, skill_id)
            .await
    }

    pub async fn reorder_layer_skills(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        attachment_ids: &[Uuid],
    ) -> AppResult<Vec<LayerSkillAttachment>> {
        self.persistence
            .reorder_layer_skills(user_id, company_id, target, attachment_ids)
            .await
    }

    pub async fn detach_layer_skill(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        attachment_id: Uuid,
    ) -> AppResult<()> {
        self.persistence
            .detach_layer_skill(user_id, company_id, target, attachment_id)
            .await
    }

    /// The units this person may put a skill in, and the one a new skill gets by default.
    pub async fn unit_choices(
        &self,
        user_id: Uuid,
        company_id: Uuid,
    ) -> AppResult<(
        Vec<crate::application::ports::administration::ManagedUnit>,
        Option<Uuid>,
    )> {
        self.verify_skill_manager(user_id, company_id).await?;
        let company = crate::domain::workflow::CompanyId::new(company_id);
        let units = self
            .companies
            .managed_unit_choices(
                user_id,
                company,
                crate::entities::department::ArchivedUnits::Exclude,
            )
            .await?;
        let default = self
            .companies
            .default_resource_unit(user_id, company)
            .await?
            .map(|unit| unit.as_uuid());
        Ok((units, default))
    }

    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn move_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        target: Uuid,
    ) -> AppResult<crate::application::ports::unit_resources::MovedResource> {
        self.verify_skill_manager(user_id, company_id).await?;
        self.persistence
            .move_company(user_id, company_id, skill_id, target)
            .await
    }

    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn delete_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<()> {
        let unit = self
            .require_managed_skill_unit(user_id, company_id, skill_id)
            .await?;
        self.persistence
            .delete_company(company_id, unit, skill_id)
            .await
    }

    /// Insert a company-owned copy of a global library skill.
    #[instrument(skip_all, fields(%user_id, %company_id, %skill_id))]
    pub async fn create_skill_from_library(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        unit: Option<Uuid>,
        skill_id: Uuid,
    ) -> AppResult<Skill> {
        let unit = self.creation_unit(user_id, company_id, unit).await?;
        self.persistence
            .copy_library_to_company(
                company_id,
                unit,
                skill_id,
                CreationProvenance::user(user_id),
            )
            .await
    }

    /// Operator only: a library skill is offered to every company.
    #[instrument(skip_all)]
    pub async fn create_library(&self, caller: &Caller, mut write: SkillWrite) -> AppResult<Skill> {
        require_operator(caller)?;
        write.created_by = Some(CreationProvenance::system());
        write.normalize()?;
        self.persistence.create_library(write).await
    }

    #[instrument(skip_all)]
    pub async fn get_library(&self, skill_id: Uuid) -> AppResult<Option<Skill>> {
        self.persistence.get_library(skill_id).await
    }

    #[instrument(skip_all)]
    pub async fn list_library_page(&self, page: SkillPageRequest) -> AppResult<SkillPage> {
        self.persistence.list_library_page(page.validate()?).await
    }

    /// The library as its manager reads it, for the operator workspace and its API. Companies
    /// browse the same rows through [`Self::list_library_page`] to copy them.
    #[instrument(skip_all)]
    pub async fn library_page_for(
        &self,
        caller: &Caller,
        page: SkillPageRequest,
    ) -> AppResult<SkillPage> {
        require_operator(caller)?;
        self.list_library_page(page).await
    }

    /// One library skill, for the operator workspace and its API.
    #[instrument(skip_all)]
    pub async fn library_skill_for(
        &self,
        caller: &Caller,
        skill_id: Uuid,
    ) -> AppResult<Option<Skill>> {
        require_operator(caller)?;
        self.get_library(skill_id).await
    }

    /// Operator only.
    #[instrument(skip_all)]
    pub async fn update_library(
        &self,
        caller: &Caller,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        mut write: SkillWrite,
    ) -> AppResult<Skill> {
        require_operator(caller)?;
        write.created_by = Some(CreationProvenance::system());
        write.normalize()?;
        self.persistence
            .update_library(skill_id, expected_revision_id, write)
            .await
    }

    /// Operator only.
    #[instrument(skip_all)]
    pub async fn delete_library(&self, caller: &Caller, skill_id: Uuid) -> AppResult<()> {
        require_operator(caller)?;
        self.persistence.delete_library(skill_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::skill::Skill;

    fn write(instructions: &str) -> SkillWrite {
        SkillWrite {
            access_level: None,
            files: None,
            required_tools: None,
            slug: "  REVIEW-Invoice  ".into(),
            name: " Review invoice ".into(),
            description: " Decide what it needs. ".into(),
            instructions: instructions.into(),
            created_by: None,
        }
    }

    #[tokio::test]
    async fn nonoperators_cannot_read_or_write_the_skill_library_management_surface() {
        use crate::adapters::persistence::{PostgresPersistence, test_support::own_database};
        use crate::use_cases::company_test_support::MockCompanyPersistence;
        let Some(database) = own_database().await else {
            return;
        };
        let persistence = Arc::new(PostgresPersistence::new(database.pool.clone()));
        let use_cases = SkillUseCases::new(
            persistence.clone(),
            Arc::new(MockCompanyPersistence::failing()),
            persistence.clone(),
        );
        let caller = Caller::user(Uuid::new_v4());
        let draft = || write("Review it.");
        assert!(matches!(
            use_cases.create_library(&caller, draft()).await,
            Err(AppError::NotFound(_))
        ));
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM skills")
            .fetch_one(&database.pool)
            .await
            .unwrap();
        assert_eq!(count, 0, "denied create writes nothing");
        let stored = use_cases
            .create_library(&Caller::operator(caller.user_id), draft())
            .await
            .unwrap();
        assert!(matches!(
            use_cases.library_skill_for(&caller, stored.id).await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            use_cases
                .library_page_for(
                    &caller,
                    SkillPageRequest {
                        before: None,
                        limit: 20
                    }
                )
                .await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            use_cases
                .update_library(&caller, stored.id, stored.current_revision_id, draft())
                .await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            use_cases.delete_library(&caller, stored.id).await,
            Err(AppError::NotFound(_))
        ));
        assert_eq!(
            use_cases
                .get_library(stored.id)
                .await
                .unwrap()
                .unwrap()
                .name,
            stored.name
        );
    }

    #[test]
    fn normalize_trims_metadata_and_preserves_instruction_file_bytes() {
        let mut candidate = write(" Reply clearly. ");
        candidate.normalize().unwrap();
        assert_eq!(candidate.slug, "review-invoice");
        assert_eq!(candidate.name, "Review invoice");
        assert_eq!(candidate.description, "Decide what it needs.");
        assert_eq!(candidate.instructions, " Reply clearly. ");
    }

    fn skill() -> Skill {
        let now = Utc::now();
        Skill {
            access_level: crate::entities::access_level::AccessLevel::PUBLIC,
            unit_id: None,
            files: Vec::new(),
            required_tools: Vec::new(),
            id: Uuid::new_v4(),
            company_id: Some(Uuid::new_v4()),
            slug: SkillSlug::parse("delegate").unwrap(),
            current_revision_id: Uuid::new_v4(),
            revision_number: 1,
            name: "Delegate".into(),
            description: "Delegate work.".into(),
            instructions: "Reply.".into(),
            created_by: CreationProvenance::system(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn a_page_cursor_is_emitted_only_when_the_probe_found_another_row() {
        let first = skill();
        let second = skill();

        let final_page = SkillPage::from_probe(vec![first.clone().into()], 1);
        assert_eq!(final_page.items.len(), 1);
        assert!(final_page.next.is_none());

        let page_with_more = SkillPage::from_probe(vec![first.clone().into(), second.into()], 1);
        assert_eq!(
            page_with_more.items.as_slice(),
            std::slice::from_ref(&SkillSummary::from(&first))
        );
        assert_eq!(
            page_with_more.next,
            Some(SkillCursor {
                updated_at: first.updated_at,
                id: first.id,
            })
        );
    }
}
