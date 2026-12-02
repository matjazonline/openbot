//! Skill persistence. Every query makes company/library ownership part of the SQL predicate.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    entities::{
        creation::CreationProvenance,
        skill::{Skill, SkillSummary},
        value_objects::SkillSlug,
    },
    use_cases::skill::{SkillManagementPersistence, SkillPage, SkillPageRequest, SkillWrite},
};

pub(crate) const SKILL_COLUMNS: &str = "\
    skill.id, skill.company_id, skill.unit_id, skill.slug::text AS slug, skill.name, \
    skill.description, skill.instructions, skill.created_by, skill.created_at, skill.updated_at, \
    skill.files";

const SKILL_SUMMARY_COLUMNS: &str = "skill.id, skill.company_id, skill.unit_id, skill.slug::text AS slug, \
    skill.name, skill.description, skill.updated_at, jsonb_array_length(skill.files) AS file_count";

#[derive(sqlx::FromRow)]
struct SkillSummaryDb {
    id: Uuid,
    company_id: Option<Uuid>,
    unit_id: Option<Uuid>,
    slug: String,
    name: String,
    description: String,
    updated_at: DateTime<Utc>,
    file_count: i32,
}
impl TryFrom<SkillSummaryDb> for SkillSummary {
    type Error = AppError;
    fn try_from(row: SkillSummaryDb) -> AppResult<Self> {
        let invalid = || AppError::Internal(format!("Invalid skill {} summary", row.id));
        let summary = Self {
            id: row.id,
            company_id: row.company_id,
            unit_id: row.unit_id,
            slug: SkillSlug::parse(&row.slug).map_err(|_| invalid())?,
            name: row.name,
            description: row.description,
            updated_at: row.updated_at,
            file_count: usize::try_from(row.file_count).map_err(|_| invalid())?,
        };
        summary.validate().map_err(|_| invalid())?;
        Ok(summary)
    }
}

#[derive(Debug, sqlx::FromRow)]
pub(crate) struct SkillDb {
    id: Uuid,
    company_id: Option<Uuid>,
    unit_id: Option<Uuid>,
    slug: String,
    name: String,
    description: String,
    instructions: String,
    files: serde_json::Value,
    created_by: serde_json::Value,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct SkillCopyDb {
    #[sqlx(flatten)]
    skill: SkillDb,
    required_tools: Vec<String>,
}

impl TryFrom<SkillDb> for Skill {
    type Error = AppError;

    fn try_from(row: SkillDb) -> AppResult<Self> {
        let id = row.id;
        let skill = Skill {
            id,
            company_id: row.company_id,
            unit_id: row.unit_id,
            slug: SkillSlug::parse(&row.slug)
                .map_err(|error| AppError::Internal(format!("Invalid skill {id} slug: {error}")))?,
            name: row.name,
            description: row.description,
            instructions: row.instructions,
            files: serde_json::from_value(row.files)
                .map_err(|_| AppError::Internal(format!("Invalid skill {id} supporting files")))?,
            created_by: serde_json::from_value(row.created_by).map_err(|error| {
                AppError::Internal(format!("Invalid skill {id} creation provenance: {error}"))
            })?,
            created_at: row.created_at,
            updated_at: row.updated_at,
        };
        skill
            .validate()
            .map_err(|error| AppError::Internal(format!("Invalid skill {id}: {error}")))?;
        Ok(skill)
    }
}

fn encode_provenance(write: &SkillWrite) -> AppResult<serde_json::Value> {
    serde_json::to_value(
        write
            .created_by
            .clone()
            .unwrap_or_else(CreationProvenance::system),
    )
    .map_err(|error| AppError::Internal(error.to_string()))
}

fn write_error(error: sqlx::Error) -> AppError {
    let Some(database) = error.as_database_error() else {
        return AppError::from(error);
    };
    if super::refused_for_archived_unit(&error) {
        return AppError::UnitArchived;
    }
    match database.code().as_deref() {
        Some("23505") => {
            AppError::Conflict("A skill with that slug already exists in this library.".into())
        }
        Some("23514") => AppError::BadRequest(
            "The skill relationship does not belong to the same company.".into(),
        ),
        _ => AppError::from(error),
    }
}

fn delete_error(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .and_then(|database| database.code())
        .as_deref()
        == Some("23503")
    {
        return AppError::Conflict(
            "This library skill is still used by one or more agents; remove it from them first."
                .into(),
        );
    }
    AppError::from(error)
}

async fn insert_skill<'e, E>(
    executor: E,
    owner: Option<(Uuid, Uuid)>,
    write: &SkillWrite,
) -> AppResult<Skill>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    let mut validated = write.clone();
    validated.normalize()?;
    let created_by = encode_provenance(&validated)?;
    let row = sqlx::query_as::<_, SkillDb>(&format!(
        "INSERT INTO skills AS skill \
             (id, company_id, unit_id, slug, name, description, instructions, created_by, required_tools, files) \
         VALUES ($1, $2, $10, $3, $4, $5, $6, $7, COALESCE($8, '{{}}'::text[]), $9) \
         RETURNING {SKILL_COLUMNS}"
    ))
    .bind(Uuid::new_v4())
    .bind(owner.map(|(company, _)| company))
    .bind(&validated.slug)
    .bind(&validated.name)
    .bind(&validated.description)
    .bind(&validated.instructions)
    .bind(created_by)
    .bind(validated.required_tools.as_ref().map(|names| {
        names
            .iter()
            .map(|name| name.as_str().to_owned())
            .collect::<Vec<_>>()
    }))
    .bind(serde_json::to_value(validated.files.as_deref().unwrap_or_default())
        .map_err(|_| AppError::BadRequest("Invalid skill assets".into()))?)
    .bind(owner.map(|(_, unit)| unit))
    .fetch_one(executor)
    .await
    .map_err(write_error)?;
    row.try_into()
}

fn copied_slug(original: &str, suffix: u8) -> String {
    if suffix == 1 {
        return original.to_string();
    }
    let ending = format!("-{suffix}");
    let stem_len = SkillSlug::MAX_CHARS - ending.len();
    format!("{}{}", &original[..original.len().min(stem_len)], ending)
}

/// Copy one library row inside the caller's transaction, retrying only slug occupancy.
pub(crate) async fn copy_library_skill_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Uuid,
    unit_id: Uuid,
    skill_id: Uuid,
    created_by: &CreationProvenance,
) -> AppResult<Skill> {
    // Capture every copied value in one statement; collision retries must not reread a newer
    // source's files or tool requirements alongside the original instructions.
    let captured = sqlx::query_as::<_, SkillCopyDb>(&format!(
        "SELECT {SKILL_COLUMNS}, skill.required_tools FROM skills AS skill \
         WHERE skill.company_id IS NULL AND skill.id = $1"
    ))
    .bind(skill_id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(AppError::from)?
    .ok_or_else(|| AppError::NotFound("Library skill not found.".into()))?;
    let source: Skill = captured.skill.try_into()?;
    let provenance =
        serde_json::to_value(created_by).map_err(|error| AppError::Internal(error.to_string()))?;

    for suffix in 1..=100 {
        let candidate = copied_slug(source.slug.as_str(), suffix);
        let instructions =
            crate::entities::skill_bundle::rename_skill_markdown(&source.instructions, &candidate)
                .map_err(AppError::BadRequest)?;
        if instructions.len() > crate::entities::skill::MAX_SKILL_INSTRUCTIONS_BYTES {
            return Err(AppError::BadRequest(
                "The copied skill's renamed SKILL.md exceeds 16 KiB; shorten its source first."
                    .into(),
            ));
        }
        let row = sqlx::query_as::<_, SkillDb>(&format!(
            "INSERT INTO skills AS skill \
                 (id, company_id, unit_id, slug, name, description, instructions, created_by, required_tools, files) \
             SELECT $1, $2, $11, $3, $4, $5, $6, $7, $8, $9 \
             FROM skills AS source WHERE source.id = $10 AND source.company_id IS NULL \
             ON CONFLICT (company_id, slug) DO NOTHING \
             RETURNING {SKILL_COLUMNS}"
        ))
        .bind(Uuid::new_v4())
        .bind(company_id)
        .bind(candidate)
        .bind(&source.name)
        .bind(&source.description)
        .bind(&instructions)
        .bind(&provenance)
        .bind(&captured.required_tools)
        .bind(sqlx::types::Json(&source.files))
        .bind(skill_id)
        .bind(unit_id)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(write_error)?;
        if let Some(row) = row {
            return row.try_into();
        }
    }

    Err(AppError::Conflict(
        "Could not choose an available slug after 100 bounded attempts.".into(),
    ))
}

#[async_trait]
impl SkillManagementPersistence for PostgresPersistence {
    async fn create_company(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill> {
        insert_skill(&self.pool, Some((company_id, unit_id)), &write).await
    }

    async fn create_library(&self, write: SkillWrite) -> AppResult<Skill> {
        insert_skill(&self.pool, None, &write).await
    }

    async fn copy_library_to_company(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        skill_id: Uuid,
        created_by: CreationProvenance,
    ) -> AppResult<Skill> {
        let mut transaction = self.pool.begin().await.map_err(AppError::from)?;
        let skill =
            copy_library_skill_on(&mut transaction, company_id, unit_id, skill_id, &created_by)
                .await?;
        transaction.commit().await.map_err(AppError::from)?;
        Ok(skill)
    }

    async fn get_company(&self, company_id: Uuid, skill_id: Uuid) -> AppResult<Option<Skill>> {
        let row = sqlx::query_as::<_, SkillDb>(&format!(
            "SELECT {SKILL_COLUMNS} FROM skills AS skill \
             WHERE skill.company_id = $1 AND skill.id = $2"
        ))
        .bind(company_id)
        .bind(skill_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(AppError::from)?;
        row.map(TryInto::try_into).transpose()
    }

    async fn get_library(&self, skill_id: Uuid) -> AppResult<Option<Skill>> {
        let row = sqlx::query_as::<_, SkillDb>(&format!(
            "SELECT {SKILL_COLUMNS} FROM skills AS skill \
             WHERE skill.company_id IS NULL AND skill.id = $1"
        ))
        .bind(skill_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(AppError::from)?;
        row.map(TryInto::try_into).transpose()
    }

    async fn list_authoring_page(
        &self,
        company_id: Uuid,
        author: Uuid,
        agent: Option<Uuid>,
        page: SkillPageRequest,
    ) -> AppResult<SkillPage> {
        let before_at = page.before.map(|cursor| cursor.updated_at);
        let before_id = page.before.map(|cursor| cursor.id);
        let rows = sqlx::query_as::<_, SkillSummaryDb>(&format!(
            "SELECT {SKILL_SUMMARY_COLUMNS} FROM skills AS skill \
             WHERE skill.company_id = $1 \
               AND CASE WHEN $6::uuid IS NOT NULL THEN agent_reaches($1, $6, skill.unit_id) \
                   ELSE EXISTS (SELECT 1 FROM departments AS unit WHERE unit.company_id = $1 \
                       AND unit_management_role($5, $1, unit.id) IS NOT NULL \
                       AND unit_reaches($1, unit.id, skill.unit_id)) END \
               AND ($2::timestamptz IS NULL OR (skill.updated_at, skill.id) < ($2, $3)) \
             ORDER BY skill.updated_at DESC, skill.id DESC LIMIT $4"
        ))
        .bind(company_id)
        .bind(before_at)
        .bind(before_id)
        .bind(i64::from(page.limit) + 1)
        .bind(author)
        .bind(agent)
        .fetch_all(&self.pool)
        .await
        .map_err(AppError::from)?;
        let skills = rows
            .into_iter()
            .map(TryInto::try_into)
            .collect::<AppResult<Vec<_>>>()?;
        Ok(SkillPage::from_probe(skills, page.limit))
    }

    async fn list_company_page(
        &self,
        company_id: Uuid,
        units: &[Uuid],
        page: SkillPageRequest,
    ) -> AppResult<SkillPage> {
        let before_at = page.before.map(|cursor| cursor.updated_at);
        let before_id = page.before.map(|cursor| cursor.id);
        let rows = sqlx::query_as::<_, SkillSummaryDb>(&format!(
            "SELECT {SKILL_SUMMARY_COLUMNS} FROM skills AS skill \
             WHERE skill.company_id = $1 AND skill.unit_id = ANY($5) \
               AND ($2::timestamptz IS NULL OR (skill.updated_at, skill.id) < ($2, $3)) \
             ORDER BY skill.updated_at DESC, skill.id DESC LIMIT $4"
        ))
        .bind(company_id)
        .bind(before_at)
        .bind(before_id)
        .bind(i64::from(page.limit) + 1)
        .bind(units)
        .fetch_all(&self.pool)
        .await
        .map_err(AppError::from)?;
        let skills = rows
            .into_iter()
            .map(TryInto::try_into)
            .collect::<AppResult<Vec<_>>>()?;
        Ok(SkillPage::from_probe(skills, page.limit))
    }

    async fn count_company(&self, company_id: Uuid, units: &[Uuid]) -> AppResult<u64> {
        let count = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM skills WHERE company_id = $1 AND unit_id = ANY($2)",
        )
        .bind(company_id)
        .bind(units)
        .fetch_one(&self.pool)
        .await
        .map_err(AppError::from)?;
        u64::try_from(count)
            .map_err(|_| AppError::Internal("A company skill count was negative.".into()))
    }

    async fn list_library_page(&self, page: SkillPageRequest) -> AppResult<SkillPage> {
        let before_at = page.before.map(|cursor| cursor.updated_at);
        let before_id = page.before.map(|cursor| cursor.id);
        let rows = sqlx::query_as::<_, SkillSummaryDb>(&format!(
            "SELECT {SKILL_SUMMARY_COLUMNS} FROM skills AS skill \
             WHERE skill.company_id IS NULL \
               AND ($1::timestamptz IS NULL OR (skill.updated_at, skill.id) < ($1, $2)) \
             ORDER BY skill.updated_at DESC, skill.id DESC LIMIT $3"
        ))
        .bind(before_at)
        .bind(before_id)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(AppError::from)?;
        let skills = rows
            .into_iter()
            .map(TryInto::try_into)
            .collect::<AppResult<Vec<_>>>()?;
        Ok(SkillPage::from_probe(skills, page.limit))
    }

    async fn update_company(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        skill_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill> {
        update_skill(&self.pool, Some((company_id, unit_id)), skill_id, &write).await
    }

    async fn update_library(&self, skill_id: Uuid, write: SkillWrite) -> AppResult<Skill> {
        update_skill(&self.pool, None, skill_id, &write).await
    }

    async fn delete_company(
        &self,
        company_id: Uuid,
        unit_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<()> {
        // The unit is the one whose manager was authorized; a concurrent move leaves nothing.
        let result =
            sqlx::query("DELETE FROM skills WHERE company_id = $1 AND id = $2 AND unit_id = $3")
                .bind(company_id)
                .bind(skill_id)
                .bind(unit_id)
                .execute(&self.pool)
                .await
                .map_err(delete_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(
                "Skill not found in this company.".into(),
            ));
        }
        Ok(())
    }

    async fn move_company(
        &self,
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        target: Uuid,
    ) -> AppResult<crate::application::ports::unit_resources::MovedResource> {
        let mut tx = self.pool.begin().await?;
        let moved = super::unit_resources::move_resource_on(
            &mut tx,
            crate::application::workflow::WorkflowActor::authenticated(actor)?,
            crate::domain::workflow::CompanyId::new(company_id),
            crate::application::ports::unit_resources::UnitResourceKind::Skill,
            skill_id,
            crate::entities::department::DepartmentId::new(target),
        )
        .await?;
        tx.commit().await?;
        Ok(moved)
    }

    async fn delete_library(&self, skill_id: Uuid) -> AppResult<()> {
        let result = sqlx::query("DELETE FROM skills WHERE company_id IS NULL AND id = $1")
            .bind(skill_id)
            .execute(&self.pool)
            .await
            .map_err(delete_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound("Library skill not found.".into()));
        }
        Ok(())
    }
}

async fn update_skill<'e, E>(
    executor: E,
    owner: Option<(Uuid, Uuid)>,
    skill_id: Uuid,
    write: &SkillWrite,
) -> AppResult<Skill>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    let mut validated = write.clone();
    validated.normalize()?;
    let row = sqlx::query_as::<_, SkillDb>(&format!(
        "UPDATE skills AS skill SET slug = $1, name = $2, description = $3, \
             instructions = $4, required_tools = COALESCE($7, skill.required_tools), \
             files = COALESCE($8, skill.files), updated_at = CURRENT_TIMESTAMP \
         WHERE skill.id = $5 AND skill.company_id IS NOT DISTINCT FROM $6 \
           AND skill.unit_id IS NOT DISTINCT FROM $9 \
         RETURNING {SKILL_COLUMNS}"
    ))
    .bind(&validated.slug)
    .bind(&validated.name)
    .bind(&validated.description)
    .bind(&validated.instructions)
    .bind(skill_id)
    .bind(owner.map(|(company, _)| company))
    .bind(validated.required_tools.as_ref().map(|names| {
        names
            .iter()
            .map(|name| name.as_str().to_owned())
            .collect::<Vec<_>>()
    }))
    .bind(
        validated
            .files
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| AppError::BadRequest("Invalid skill assets".into()))?,
    )
    .bind(owner.map(|(_, unit)| unit))
    .fetch_optional(executor)
    .await
    .map_err(write_error)?
    .ok_or_else(|| AppError::NotFound("Skill not found in this library.".into()))?;
    row.try_into()
}

#[cfg(test)]
#[path = "skill_tests.rs"]
mod tests;

/// A company skill write on a caller's transaction (plan 10 03C.5): the persistence recheck that
/// the actor manages the owning unit — the rule the use case applies through `manages_unit` —
/// then the insert the product's create runs. The caller holds the company write lock.
pub(crate) async fn create_company_skill_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: crate::application::workflow::WorkflowActor,
    company: crate::domain::workflow::CompanyId,
    unit: crate::entities::department::DepartmentId,
    write: &SkillWrite,
) -> AppResult<Skill> {
    require_unit_management_on(tx, actor, company, unit).await?;
    insert_skill(&mut **tx, Some((company.as_uuid(), unit.as_uuid())), write).await
}

/// [`create_company_skill_on`]'s update: the skill stays with `unit`, which the actor manages.
pub(crate) async fn update_company_skill_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: crate::application::workflow::WorkflowActor,
    company: crate::domain::workflow::CompanyId,
    unit: crate::entities::department::DepartmentId,
    skill: Uuid,
    write: &SkillWrite,
) -> AppResult<Skill> {
    require_unit_management_on(tx, actor, company, unit).await?;
    update_skill(
        &mut **tx,
        Some((company.as_uuid(), unit.as_uuid())),
        skill,
        write,
    )
    .await
}

async fn require_unit_management_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: crate::application::workflow::WorkflowActor,
    company: crate::domain::workflow::CompanyId,
    unit: crate::entities::department::DepartmentId,
) -> AppResult<()> {
    use crate::application::ports::administration::ManagementTarget;
    super::administration::management_role_on(
        tx,
        actor.user_id(),
        company,
        ManagementTarget::Unit(unit),
    )
    .await?
    .map(|_| ())
    .ok_or_else(|| AppError::NotFound("Skill not found".into()))
}
