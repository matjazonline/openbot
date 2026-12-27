//! Blueprints (plan 10): a unit's setup as one document, with one implementation each of export,
//! plan and apply. 01 has the document, its two encodings and digest, and export; 02 the plan.
pub mod canonical;
pub mod document;
pub mod export;
pub mod model_format;
pub mod operation;
pub mod parse;
pub mod plan;
pub mod preview;
pub mod samples;
mod yaml_scan;

#[cfg(test)]
mod docs_fields_tests;
#[cfg(test)]
mod document_tests;
#[cfg(test)]
mod export_tests;

use std::sync::Arc;

use uuid::Uuid;

use crate::app_error::AppResult;
use crate::application::ports::administration::{
    AdministrationPersistence, ManagementRole, ManagementTarget, require_management,
};
use crate::application::ports::blueprint::{
    Application, ApplyCommand, ApplyRefusal, BlueprintApply, BlueprintReads,
};
use crate::application::use_cases::agent::SpamScanning;
use crate::application::workflow::WorkflowActor;
use crate::domain::workflow::CompanyId;
use crate::entities::department::DepartmentId;

pub use parse::Encoding;

/// What plan resolves a document's workflows against (plan 10 p04): the shipped templates, and the
/// step kinds this deployment refuses, which a carried procedure is compiled with (B2).
#[derive(Clone)]
pub struct BlueprintDeployment {
    pub catalogue: Arc<crate::application::workflow::templates::TemplateCatalogue>,
    pub refused_kinds: &'static [&'static str],
}

pub struct BlueprintUseCases {
    reads: Arc<dyn BlueprintReads>,
    administration: Arc<dyn AdministrationPersistence>,
    writes: Arc<dyn BlueprintApply>,
    sandbox_setup: Option<Arc<dyn crate::application::ports::sandbox_setup::SandboxSetup>>,
    spam: SpamScanning,
    /// Plan reads each shipped template's role requirements (plan 10 p04).
    deployment: BlueprintDeployment,
}

impl BlueprintUseCases {
    pub fn new(
        reads: Arc<dyn BlueprintReads>,
        administration: Arc<dyn AdministrationPersistence>,
        writes: Arc<dyn BlueprintApply>,
        spam: SpamScanning,
        deployment: BlueprintDeployment,
    ) -> Self {
        Self {
            reads,
            administration,
            writes,
            sandbox_setup: None,
            spam,
            deployment,
        }
    }

    pub fn with_sandbox_setup(
        mut self,
        service: Arc<dyn crate::application::ports::sandbox_setup::SandboxSetup>,
    ) -> Self {
        self.sandbox_setup = Some(service);
        self
    }

    pub fn sandbox_setup(
        &self,
    ) -> Option<&dyn crate::application::ports::sandbox_setup::SandboxSetup> {
        self.sandbox_setup.as_deref()
    }

    /// 01D: the document of a unit the person manages, in the requested encoding. Anyone else,
    /// including a member who reads the unit's desks, gets the stranger's `NotFound`: prompts and
    /// budgets are configuration (plan 10, 01D.2).
    pub async fn export_unit(
        &self,
        actor: Uuid,
        company: Uuid,
        unit: DepartmentId,
        encoding: Encoding,
    ) -> AppResult<Vec<u8>> {
        export::encode(&self.exported(actor, company, unit).await?, encoding)
    }

    /// 06A.2: the export as the department page shows it, YAML beside what the document omits.
    pub async fn export_for_page(
        &self,
        actor: Uuid,
        company: Uuid,
        unit: DepartmentId,
    ) -> AppResult<(String, Vec<document::Omission>)> {
        let blueprint = self.exported(actor, company, unit).await?;
        let yaml =
            String::from_utf8(export::encode(&blueprint, Encoding::Yaml)?).map_err(|_| {
                crate::app_error::AppError::Internal("blueprint YAML is not UTF-8".into())
            })?;
        Ok((yaml, blueprint.omitted))
    }

    /// 06A.2 + Google Sheets literal-ID review warning: export YAML, omissions, and a structural
    /// count of literal Google spreadsheet IDs declared across exported procedures.
    pub async fn export_for_page_with_sheets(
        &self,
        actor: Uuid,
        company: Uuid,
        unit: DepartmentId,
        decoder: &impl crate::application::workflow::compiler::SourceDecoder,
    ) -> AppResult<(String, Vec<document::Omission>, usize)> {
        let blueprint = self.exported(actor, company, unit).await?;
        let declared_spreadsheets = count_unit_spreadsheets(&blueprint.unit, decoder);
        let yaml =
            String::from_utf8(export::encode(&blueprint, Encoding::Yaml)?).map_err(|_| {
                crate::app_error::AppError::Internal("blueprint YAML is not UTF-8".into())
            })?;
        Ok((yaml, blueprint.omitted, declared_spreadsheets))
    }

    async fn exported(
        &self,
        actor: Uuid,
        company: Uuid,
        unit: DepartmentId,
    ) -> AppResult<document::Blueprint> {
        let company = CompanyId::new(company);
        require_management(
            self.administration.as_ref(),
            actor,
            company,
            ManagementTarget::Unit(unit),
        )
        .await?;
        let state = self
            .reads
            .unit_state(company, unit, &self.deployment.catalogue)
            .await?;
        export::export(&state)
    }

    /// That the person manages the unit, before a page reads a document they send for it (06A);
    /// anyone else gets the stranger's `NotFound`. Each use case checks again.
    pub async fn require_management(
        &self,
        actor: Uuid,
        company: Uuid,
        unit: DepartmentId,
    ) -> AppResult<()> {
        require_management(
            self.administration.as_ref(),
            actor,
            CompanyId::new(company),
            ManagementTarget::Unit(unit),
        )
        .await
        .map(|_| ())
    }

    /// 06A.5: the newest documents applied with this unit as their target, for a person who
    /// manages it (an apply to a department above that changed it is listed there); anyone else
    /// gets the stranger's `NotFound`.
    pub async fn history(
        &self,
        actor: Uuid,
        company: Uuid,
        unit: DepartmentId,
    ) -> AppResult<Vec<crate::application::ports::blueprint::AppliedDocument>> {
        let company = CompanyId::new(company);
        require_management(
            self.administration.as_ref(),
            actor,
            company,
            ManagementTarget::Unit(unit),
        )
        .await?;
        self.reads.applications(company, unit).await
    }

    /// 02D: the plan of a document against a unit the person manages, read in one snapshot, with
    /// each operation marked by whether this person could perform it. Nothing is written. Anyone
    /// else gets the stranger's `NotFound`.
    pub async fn preview(
        &self,
        actor: Uuid,
        company: Uuid,
        target: DepartmentId,
        source: &[u8],
        encoding: Encoding,
    ) -> AppResult<preview::Preview> {
        let company = CompanyId::new(company);
        require_management(
            self.administration.as_ref(),
            actor,
            company,
            ManagementTarget::Unit(target),
        )
        .await?;
        let blueprint = parse::parse(source, encoding)?;
        let document_digest = canonical::document_digest(&blueprint)?;
        let inputs = self
            .reads
            .plan_inputs(
                company,
                target,
                &plan::names(&blueprint),
                actor,
                &self.deployment,
            )
            .await?;
        let outcome = plan::plan(
            &blueprint,
            &inputs,
            &operation::Origin::Person,
            &self.deployment.catalogue,
        )?;
        let root_role = self
            .administration
            .management_role(actor, company, ManagementTarget::Root)
            .await?;
        let viewer = plan::Viewer {
            managed: self
                .administration
                .managed_units(actor, company)
                .await?
                .into_iter()
                .collect(),
            owner: root_role == Some(ManagementRole::Owner),
            company_admin: matches!(
                root_role,
                Some(ManagementRole::Owner | ManagementRole::Admin)
            ),
            principal: inputs.actor,
        };
        preview::view(outcome, document_digest, &inputs, &viewer)
    }

    /// Apply the document whose plan the person previewed as `plan_digest` (03B, 03D). Managers
    /// of the target only; every step's owner checks its own authority again.
    #[allow(clippy::too_many_arguments)]
    pub async fn apply(
        &self,
        actor: Uuid,
        company: Uuid,
        target: DepartmentId,
        source: &[u8],
        encoding: Encoding,
        plan_digest: String,
        key: String,
    ) -> AppResult<Result<Application, ApplyRefusal>> {
        let company = CompanyId::new(company);
        require_management(
            self.administration.as_ref(),
            actor,
            company,
            ManagementTarget::Unit(target),
        )
        .await?;
        if key.is_empty()
            || key.len() > crate::application::workflow::provisioning::MAX_COMMAND_KEY_BYTES
        {
            return Err(crate::app_error::AppError::BadRequest(
                "blueprint.invalid: the key is 1 to 128 bytes".into(),
            ));
        }
        let blueprint = parse::parse(source, encoding)?;
        let document_digest = canonical::document_digest(&blueprint)?;
        self.writes
            .apply(ApplyCommand {
                company,
                actor: WorkflowActor::authenticated(actor)?,
                target,
                blueprint,
                document_digest,
                plan_digest,
                key,
                spam: self.spam,
                origin: crate::application::ports::blueprint::ApplyOrigin::Person,
            })
            .await
    }
}

pub fn count_unit_spreadsheets(
    unit: &document::UnitSpec,
    decoder: &impl crate::application::workflow::compiler::SourceDecoder,
) -> usize {
    let mut total: usize = unit
        .procedures
        .iter()
        .map(|proc| {
            crate::application::workflow::authoring::declared_spreadsheets(decoder, &proc.source)
                .len()
        })
        .sum();
    for child in &unit.units {
        total = total.saturating_add(count_unit_spreadsheets(child, decoder));
    }
    total
}
