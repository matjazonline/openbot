//! One database predicate shared by preflights and locked management writes.
use async_trait::async_trait;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{PostgresPersistence, department::PostgresDepartments};
use crate::{
    app_error::{AppError, AppResult},
    application::ports::administration::{
        AdministrationPersistence, ManagedUnit, ManagementRole, ManagementTarget,
    },
    domain::workflow::CompanyId,
    entities::department::DepartmentId,
};

fn decode(role: Option<String>) -> AppResult<Option<ManagementRole>> {
    role.map(|role| match role.as_str() {
        "owner" => Ok(ManagementRole::Owner),
        "admin" => Ok(ManagementRole::Admin),
        _ => role
            .split_once(':')
            .and_then(|(kind, unit)| Some((kind, DepartmentId::new(Uuid::parse_str(unit).ok()?))))
            .and_then(|(kind, unit)| match kind {
                "lead" => Some(ManagementRole::Lead(unit)),
                "sponsor" => Some(ManagementRole::Sponsor(unit)),
                _ => None,
            })
            .ok_or_else(|| AppError::Internal("Invalid stored management role".into())),
    })
    .transpose()
}

pub(in crate::adapters::persistence) async fn creating_department_on(
    db: &mut PgConnection,
    actor: Uuid,
    company: CompanyId,
) -> AppResult<DepartmentId> {
    sqlx::query_scalar::<_, Option<Uuid>>("SELECT public.default_unit($1,$2)")
        .bind(actor)
        .bind(company.as_uuid())
        .fetch_one(db)
        .await?
        .map(DepartmentId::new)
        .ok_or_else(|| AppError::NotFound("Creating department not found".into()))
}

pub(in crate::adapters::persistence) async fn management_role_on(
    db: &mut PgConnection,
    actor: Uuid,
    company: CompanyId,
    target: ManagementTarget,
) -> AppResult<Option<ManagementRole>> {
    let role = match target {
        ManagementTarget::DefinitionCreation(workflow) => {
            // Plan 11 04C: guard `default_unit IS NOT NULL` so NULL is never interpreted by
            // `unit_management_role(..., NULL)` as root management.
            sqlx::query_scalar(
                "SELECT CASE WHEN EXISTS(SELECT 1 FROM workflow_definitions WHERE company_id=$2 AND id=$3) \
                 THEN workflow_definition_management_role($1,$2,$3) \
                 WHEN public.default_unit($1,$2) IS NOT NULL \
                 THEN unit_management_role($1,$2,public.default_unit($1,$2)) END",
            )
                .bind(actor)
                .bind(company.as_uuid())
                .bind(workflow.as_uuid())
                .fetch_one(db)
                .await?
        }
        ManagementTarget::Definition(workflow) => {
            sqlx::query_scalar("SELECT workflow_definition_management_role($1,$2,$3)")
                .bind(actor)
                .bind(company.as_uuid())
                .bind(workflow.as_uuid())
                .fetch_one(db)
                .await?
        }
        ManagementTarget::AnyUnit => {
            sqlx::query_scalar("SELECT any_unit_management_role($1,$2)")
                .bind(actor)
                .bind(company.as_uuid())
                .fetch_one(db)
                .await?
        }
        ManagementTarget::Root | ManagementTarget::Unit(_) => {
            let unit = match target {
                ManagementTarget::Unit(unit) => Some(unit.as_uuid()),
                _ => None,
            };
            sqlx::query_scalar("SELECT unit_management_role($1,$2,$3)")
                .bind(actor)
                .bind(company.as_uuid())
                .bind(unit)
                .fetch_one(db)
                .await?
        }
        ManagementTarget::Agent(agent) => {
            sqlx::query_scalar("SELECT agent_management_role($1,$2,$3)")
                .bind(actor)
                .bind(company.as_uuid())
                .bind(agent.as_uuid())
                .fetch_one(db)
                .await?
        }
    };
    decode(role)
}

#[async_trait]
impl AdministrationPersistence for PostgresPersistence {
    async fn management_role(
        &self,
        actor: Uuid,
        company: CompanyId,
        target: ManagementTarget,
    ) -> AppResult<Option<ManagementRole>> {
        super::company::sandbox::enter_operator(self, actor, company.as_uuid()).await?;
        let mut tx = super::agent_publication::begin_bounded(self).await?;
        let role = management_role_on(&mut tx, actor, company, target).await?;
        tx.commit().await?;
        Ok(role)
    }

    async fn managed_units(&self, actor: Uuid, company: CompanyId) -> AppResult<Vec<DepartmentId>> {
        super::company::sandbox::enter_operator(self, actor, company.as_uuid()).await?;
        let units: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM departments WHERE company_id=$2 \
             AND unit_management_role($1,$2,id) IS NOT NULL ORDER BY id",
        )
        .bind(actor)
        .bind(company.as_uuid())
        .fetch_all(self.pool())
        .await?;
        Ok(units.into_iter().map(DepartmentId::new).collect())
    }

    async fn managed_unit_choices(
        &self,
        actor: Uuid,
        company: CompanyId,
        archived: crate::entities::department::ArchivedUnits,
    ) -> AppResult<Vec<ManagedUnit>> {
        super::company::sandbox::enter_operator(self, actor, company.as_uuid()).await?;
        let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(
            "SELECT id, name, is_root FROM departments WHERE company_id=$2 \
             AND ($3 OR archived_at IS NULL) \
             AND unit_management_role($1,$2,id) IS NOT NULL ORDER BY is_root DESC, name, id",
        )
        .bind(actor)
        .bind(company.as_uuid())
        .bind(archived.included())
        .fetch_all(self.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, name, is_root)| ManagedUnit {
                id: DepartmentId::new(id),
                name,
                is_root,
            })
            .collect())
    }

    async fn default_resource_unit(
        &self,
        actor: Uuid,
        company: CompanyId,
    ) -> AppResult<Option<DepartmentId>> {
        super::company::sandbox::enter_operator(self, actor, company.as_uuid()).await?;
        let unit: Option<Uuid> = sqlx::query_scalar("SELECT public.default_unit($1,$2)")
            .bind(actor)
            .bind(company.as_uuid())
            .fetch_one(self.pool())
            .await?;
        Ok(unit.map(DepartmentId::new))
    }
}

#[async_trait]
impl AdministrationPersistence for PostgresDepartments {
    async fn management_role(
        &self,
        actor: Uuid,
        company: CompanyId,
        target: ManagementTarget,
    ) -> AppResult<Option<ManagementRole>> {
        self.persistence
            .management_role(actor, company, target)
            .await
    }

    async fn managed_units(&self, actor: Uuid, company: CompanyId) -> AppResult<Vec<DepartmentId>> {
        self.persistence.managed_units(actor, company).await
    }

    async fn managed_unit_choices(
        &self,
        actor: Uuid,
        company: CompanyId,
        archived: crate::entities::department::ArchivedUnits,
    ) -> AppResult<Vec<ManagedUnit>> {
        self.persistence
            .managed_unit_choices(actor, company, archived)
            .await
    }

    async fn default_resource_unit(
        &self,
        actor: Uuid,
        company: CompanyId,
    ) -> AppResult<Option<DepartmentId>> {
        self.persistence.default_resource_unit(actor, company).await
    }
}
