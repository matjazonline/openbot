//! Skill persistence with immutable revisions and layer attachments
//! (`plan/.archive/feedback-learning` 04 Batches A & B).

pub(crate) mod layer_skills;
pub(crate) mod revisions;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::{PostgresPersistence, workflow::management},
    app_error::{AppError, AppResult},
    application::{ports::administration::ManagementTarget, workflow::WorkflowActor},
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel,
        creation::CreationProvenance,
        department::DepartmentId,
        skill::{
            LayerSkillAttachment, LayerSkillTarget, Skill, SkillRevision, SkillSummary,
            SkillWhereUsed, TOOLS_ON_LAYER_CODE,
        },
        value_objects::SkillSlug,
    },
    use_cases::skill::{
        AttachLayerSkillResult, SkillManagementPersistence, SkillPage, SkillPageRequest, SkillWrite,
    },
};

pub(crate) const SKILL_JOIN: &str =
    "JOIN skill_revisions AS rev ON rev.skill_id = skill.id AND rev.id = skill.current_revision_id";

pub(crate) const SKILL_COLUMNS: &str = "\
    skill.id, skill.company_id, skill.unit_id, skill.slug::text AS slug, \
    skill.current_revision_id, rev.number AS revision_number, rev.access_level::smallint AS access_level, \
    rev.name, rev.description, rev.instructions, rev.files, rev.required_tools, \
    skill.created_by, skill.created_at, skill.updated_at";

pub(crate) const SKILL_SUMMARY_COLUMNS: &str = "\
    skill.id, skill.company_id, skill.unit_id, skill.slug::text AS slug, \
    skill.current_revision_id, rev.number AS revision_number, rev.access_level::smallint AS access_level, \
    rev.name, rev.description, skill.updated_at, \
    jsonb_array_length(rev.files) AS file_count, \
    cardinality(rev.required_tools) AS required_tool_count";

#[derive(sqlx::FromRow)]
pub(crate) struct SkillSummaryDb {
    id: Uuid,
    company_id: Option<Uuid>,
    unit_id: Option<Uuid>,
    slug: String,
    current_revision_id: Uuid,
    revision_number: i32,
    access_level: i16,
    name: String,
    description: String,
    updated_at: DateTime<Utc>,
    file_count: i32,
    required_tool_count: i32,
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
            current_revision_id: row.current_revision_id,
            revision_number: row.revision_number,
            access_level: AccessLevel::try_from(row.access_level).map_err(|_| invalid())?,
            name: row.name,
            description: row.description,
            updated_at: row.updated_at,
            file_count: usize::try_from(row.file_count).map_err(|_| invalid())?,
            required_tool_count: usize::try_from(row.required_tool_count.max(0))
                .map_err(|_| invalid())?,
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
    current_revision_id: Uuid,
    revision_number: i32,
    access_level: i16,
    name: String,
    description: String,
    instructions: String,
    files: serde_json::Value,
    required_tools: Vec<String>,
    created_by: serde_json::Value,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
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
            current_revision_id: row.current_revision_id,
            revision_number: row.revision_number,
            access_level: AccessLevel::try_from(row.access_level).map_err(|error| {
                AppError::Internal(format!("Invalid skill {id} access level: {error}"))
            })?,
            name: row.name,
            description: row.description,
            instructions: row.instructions,
            files: serde_json::from_value(row.files)
                .map_err(|_| AppError::Internal(format!("Invalid skill {id} supporting files")))?,
            required_tools: row.required_tools,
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

fn encode_provenance(provenance: &CreationProvenance) -> AppResult<serde_json::Value> {
    serde_json::to_value(provenance).map_err(|error| AppError::Internal(error.to_string()))
}

fn write_error(error: sqlx::Error) -> AppError {
    let Some(database) = error.as_database_error() else {
        return AppError::from(error);
    };
    if database.constraint() == Some("sandbox_clone_only_setup") {
        return AppError::from(error);
    }
    if super::refused_for_archived_unit(&error) {
        return AppError::UnitArchived;
    }
    if database.message().contains(TOOLS_ON_LAYER_CODE) {
        return AppError::BadRequest(format!(
            "{TOOLS_ON_LAYER_CODE}: detach this skill from all layers before adding required tools."
        ));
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

async fn fetch_skill_on(tx: &mut Transaction<'_, Postgres>, skill_id: Uuid) -> AppResult<Skill> {
    let row = sqlx::query_as::<_, SkillDb>(&format!(
        "SELECT {SKILL_COLUMNS} FROM skills AS skill {SKILL_JOIN} WHERE skill.id = $1"
    ))
    .bind(skill_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)?;
    row.try_into()
}

/// The portable content of a selected older public revision. Owning and publication identities
/// are assigned locally by the installer.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence) struct SetupSkillRevision {
    pub slug: crate::domain::workflow::TypeName,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub files: Vec<crate::entities::skill_bundle::SkillFile>,
    pub required_tools: Vec<crate::domain::workflow::TypeName>,
}

impl SetupSkillRevision {
    pub(in crate::adapters::persistence) fn from_snapshot(
        skill: &crate::application::agent::SkillSnapshot,
    ) -> Self {
        Self {
            slug: skill.name.clone(),
            name: skill.display_name.clone(),
            description: skill.description.clone(),
            instructions: skill.instructions.clone(),
            files: skill.files.clone(),
            required_tools: skill.required_tools.clone(),
        }
    }

    pub(in crate::adapters::persistence) fn validated_write(&self) -> AppResult<SkillWrite> {
        let mut write = SkillWrite {
            slug: self.slug.to_string(),
            name: self.name.clone(),
            description: self.description.clone(),
            instructions: self.instructions.clone(),
            files: Some(self.files.clone()),
            required_tools: Some(self.required_tools.clone()),
            access_level: Some(AccessLevel::PUBLIC),
            created_by: None,
        };
        write.normalize()?;
        if write.slug != self.slug.as_str()
            || write.name != self.name
            || write.description != self.description
            || write.instructions != self.instructions
            || write.required_tools.as_ref() != Some(&self.required_tools)
            || write.files.as_ref() != Some(&self.files)
        {
            return Err(AppError::BadRequest(
                "A selected skill revision is not canonical.".into(),
            ));
        }
        Ok(write)
    }
}

/// The installed identity used by the installer and checked against a historical selection.
pub(in crate::adapters::persistence) struct SkillIdentity {
    pub id: Uuid,
    current_revision_id: Uuid,
    unit_id: Option<Uuid>,
}

impl From<&Skill> for SkillIdentity {
    fn from(skill: &Skill) -> Self {
        Self {
            id: skill.id,
            current_revision_id: skill.current_revision_id,
            unit_id: skill.unit_id,
        }
    }
}

/// A selected older revision minted by the owner from a brand-new local skill. The witness
/// expires with its installation and can only resolve a verified assignment of that skill.
pub(in crate::adapters::persistence) struct SetupSkillPin {
    company: CompanyId,
    unit: DepartmentId,
    skill: Uuid,
    current: Uuid,
    revision: Uuid,
    transaction: String,
}

impl SetupSkillPin {
    pub(in crate::adapters::persistence) fn skill(&self) -> Uuid {
        self.skill
    }

    pub(in crate::adapters::persistence) fn revision(&self) -> Uuid {
        self.revision
    }

    pub(in crate::adapters::persistence) async fn load_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        company: CompanyId,
        expected: &SkillIdentity,
    ) -> AppResult<SkillDb> {
        if self.company != company
            || self.skill != expected.id
            || self.current != expected.current_revision_id
            || Some(self.unit.as_uuid()) != expected.unit_id
        {
            return Err(setup_skill_unavailable());
        }
        sqlx::query_as(
            "SELECT skill.id, skill.company_id, skill.unit_id, revision.slug::text AS slug,
                    revision.id AS current_revision_id, revision.number AS revision_number,
                    revision.access_level::smallint AS access_level, revision.name,
                    revision.description, revision.instructions, revision.files,
                    revision.required_tools, skill.created_by, skill.created_at, skill.updated_at
               FROM skills AS skill JOIN skill_revisions AS revision
                 ON (revision.company_id,revision.skill_id)=(skill.company_id,skill.id)
               JOIN sandbox_companies AS setup ON setup.company_id=skill.company_id
              WHERE skill.company_id=$1 AND skill.id=$2 AND skill.current_revision_id=$3
                AND skill.unit_id=$4 AND revision.id=$5 AND revision.id<>skill.current_revision_id
                AND revision.access_level=0 AND setup.status='creating'
                AND setup.creation_xact=pg_current_xact_id_if_assigned()
                AND setup.creation_xact::text=$6 AND setup.expires_at>clock_timestamp()",
        )
        .bind(company.as_uuid())
        .bind(self.skill)
        .bind(self.current)
        .bind(self.unit.as_uuid())
        .bind(self.revision)
        .bind(&self.transaction)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(setup_skill_unavailable)
    }
}

fn setup_skill_unavailable() -> AppError {
    AppError::BadRequest("A sandbox skill revision selection is no longer available.".into())
}

async fn insert_skill_on(
    tx: &mut Transaction<'_, Postgres>,
    owner: Option<(Uuid, Uuid)>,
    write: &SkillWrite,
) -> AppResult<Skill> {
    let (skill, _) = insert_initial_history_on(tx, owner, write, &[]).await?;
    fetch_skill_on(tx, skill.id).await
}

async fn insert_initial_history_on(
    tx: &mut Transaction<'_, Postgres>,
    owner: Option<(Uuid, Uuid)>,
    write: &SkillWrite,
    history: &[SetupSkillRevision],
) -> AppResult<(SkillIdentity, Vec<Uuid>)> {
    let mut validated = write.clone();
    validated.normalize()?;
    let history = history
        .iter()
        .map(SetupSkillRevision::validated_write)
        .collect::<AppResult<Vec<_>>>()?;
    let provenance = validated
        .created_by
        .clone()
        .unwrap_or_else(CreationProvenance::system);
    let created_by = encode_provenance(&provenance)?;
    let skill_id = Uuid::new_v4();
    let revision_id = Uuid::new_v4();
    let company_id = owner.map(|(company, _)| company);
    let unit_id = owner.map(|(_, unit)| unit);
    let access_level = validated.access_level.unwrap_or(AccessLevel::PUBLIC);
    if company_id.is_none() && access_level != AccessLevel::PUBLIC {
        return Err(AppError::BadRequest(
            "Library skills must be public.".into(),
        ));
    }
    let final_number = i32::try_from(history.len())
        .ok()
        .and_then(|history| history.checked_add(1))
        .ok_or_else(setup_skill_unavailable)?;
    sqlx::query(
        "INSERT INTO skills (id, company_id, unit_id, slug, current_revision_id, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(skill_id)
    .bind(company_id)
    .bind(unit_id)
    .bind(&validated.slug)
    .bind(revision_id)
    .bind(&created_by)
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;

    let mut revisions: Vec<Uuid> = Vec::with_capacity(history.len());
    for (number, item) in (1..final_number).zip(&history) {
        let historical = Uuid::new_v4();
        insert_initial_revision_on(
            tx,
            company_id,
            skill_id,
            historical,
            number,
            item,
            &created_by,
        )
        .await?;
        revisions.push(historical);
    }
    insert_initial_revision_on(
        tx,
        company_id,
        skill_id,
        revision_id,
        final_number,
        &validated,
        &created_by,
    )
    .await?;
    Ok((
        SkillIdentity {
            id: skill_id,
            current_revision_id: revision_id,
            unit_id,
        },
        revisions,
    ))
}

async fn insert_initial_revision_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Option<Uuid>,
    skill: Uuid,
    revision: Uuid,
    number: i32,
    validated: &SkillWrite,
    provenance: &serde_json::Value,
) -> AppResult<()> {
    let required_tools: Vec<_> = validated
        .required_tools
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|name| name.as_str())
        .collect();
    let files_json = serde_json::to_value(validated.files.as_deref().unwrap_or_default())
        .map_err(|_| AppError::BadRequest("Invalid skill assets".into()))?;
    sqlx::query(
        "INSERT INTO skill_revisions
            (id, company_id, skill_id, number, name, description, instructions, files,
             required_tools, created_by, slug, access_level)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(revision)
    .bind(company)
    .bind(skill)
    .bind(number)
    .bind(&validated.name)
    .bind(&validated.description)
    .bind(&validated.instructions)
    .bind(files_json)
    .bind(required_tools)
    .bind(provenance)
    .bind(&validated.slug)
    .bind(
        validated
            .access_level
            .unwrap_or(AccessLevel::PUBLIC)
            .as_i16(),
    )
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;
    Ok(())
}

pub(in crate::adapters::persistence) async fn create_setup_skill_on(
    tx: &mut Transaction<'_, Postgres>,
    authority: &super::company::sandbox::BindingSetupAuthority,
    actor: WorkflowActor,
    company: CompanyId,
    unit: DepartmentId,
    write: &SkillWrite,
    history: &[SetupSkillRevision],
) -> AppResult<(SkillIdentity, Vec<SetupSkillPin>)> {
    authority.verify_unit_on(tx, company, actor, unit).await?;
    let (skill, ids) = insert_initial_history_on(
        tx,
        Some((company.as_uuid(), unit.as_uuid())),
        write,
        history,
    )
    .await?;
    if ids.is_empty() {
        return Ok((skill, Vec::new()));
    }
    let transaction: String = sqlx::query_scalar("SELECT pg_current_xact_id()::text")
        .fetch_one(&mut **tx)
        .await?;
    let pins = ids
        .into_iter()
        .map(|revision| SetupSkillPin {
            company,
            unit,
            skill: skill.id,
            current: skill.current_revision_id,
            revision,
            transaction: transaction.clone(),
        })
        .collect();
    Ok((skill, pins))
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
/// Creates the new company skill with revision number 1 (`plan/.archive/feedback-learning` 04 A5).
pub(crate) async fn copy_library_skill_on(
    transaction: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    unit_id: Uuid,
    skill_id: Uuid,
    created_by: &CreationProvenance,
) -> AppResult<Skill> {
    // Capture every copied value in one statement; collision retries must not reread a newer
    // source's files or tool requirements alongside the original instructions.
    let captured = sqlx::query_as::<_, SkillDb>(&format!(
        "SELECT {SKILL_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
          WHERE skill.company_id IS NULL AND skill.id = $1"
    ))
    .bind(skill_id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(AppError::from)?
    .ok_or_else(|| AppError::NotFound("Library skill not found.".into()))?;
    let source: Skill = captured.try_into()?;
    let provenance = encode_provenance(created_by)?;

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
        let new_skill_id = Uuid::new_v4();
        let new_revision_id = Uuid::new_v4();
        let inserted: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO skills (id, company_id, unit_id, slug, current_revision_id, created_by) \
             SELECT $1, $2, $3, $4, $5, $6 \
               FROM skills AS source WHERE source.id = $7 AND source.company_id IS NULL \
             ON CONFLICT (company_id, slug) DO NOTHING \
             RETURNING id",
        )
        .bind(new_skill_id)
        .bind(company_id)
        .bind(unit_id)
        .bind(&candidate)
        .bind(new_revision_id)
        .bind(&provenance)
        .bind(skill_id)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(write_error)?;

        if let Some(id) = inserted {
            sqlx::query(
                "INSERT INTO skill_revisions \
                    (id, company_id, skill_id, number, name, description, instructions, files, required_tools, created_by, slug, access_level) \
                 VALUES ($1, $2, $3, 1, $4, $5, $6, $7, $8, $9, $10, $11)",
            )
            .bind(new_revision_id)
            .bind(company_id)
            .bind(id)
            .bind(&source.name)
            .bind(&source.description)
            .bind(&instructions)
            .bind(sqlx::types::Json(&source.files))
            .bind(&source.required_tools)
            .bind(&provenance)
            .bind(&candidate)
            .bind(source.access_level.as_i16())
            .execute(&mut **transaction)
            .await
            .map_err(write_error)?;
            return fetch_skill_on(transaction, id).await;
        }
    }

    Err(AppError::Conflict(
        "Could not choose an available slug after 100 bounded attempts.".into(),
    ))
}

/// Locks a company skill row, verifies the actor manages its current unit, enforces
/// `expected_revision_id`, checks layer constraints (`skill.tools_on_layer` &
/// `skill.too_large_for_step`), appends a new immutable revision, and advances
/// `skills.current_revision_id`.
///
/// Caller holds the company write lock (`management::begin` or `blueprint_apply`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn update_company_skill_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company: CompanyId,
    expected_unit: Option<DepartmentId>,
    skill_id: Uuid,
    expected_revision_id: Uuid,
    write: &SkillWrite,
    decision_id: Option<Uuid>,
    sources: Option<&revisions::SkillStepSources>,
) -> AppResult<Skill> {
    let mut validated = write.clone();
    validated.normalize()?;

    #[derive(sqlx::FromRow)]
    struct LockedSkill {
        unit_id: Option<Uuid>,
        current_revision_id: Uuid,
    }
    // Lock `skills` without joining `skill_revisions` so PostgreSQL EvalPlanQual returns the
    // freshly committed `current_revision_id` to a waiting concurrent editor instead of
    // dropping the row when the new revision is invisible to the waiter's snapshot.
    let locked: LockedSkill = sqlx::query_as(
        "SELECT unit_id, current_revision_id FROM skills \
          WHERE company_id = $1 AND id = $2 \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(skill_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Skill not found in this company.".into()))?;
    let unit = DepartmentId::new(
        locked
            .unit_id
            .ok_or_else(|| AppError::Internal("Company skill missing unit".into()))?,
    );
    if let Some(expected_unit) = expected_unit
        && unit != expected_unit
    {
        return Err(AppError::NotFound(
            "Skill not found in this company.".into(),
        ));
    }
    require_unit_management_on(tx, actor, company, unit).await?;

    if locked.current_revision_id != expected_revision_id {
        return Err(AppError::Conflict(
            "Skill was modified concurrently; reload the latest revision and retry.".into(),
        ));
    }

    let current: Skill = sqlx::query_as::<_, SkillDb>(&format!(
        "SELECT {SKILL_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
          WHERE skill.company_id = $1 AND skill.id = $2"
    ))
    .bind(company.as_uuid())
    .bind(skill_id)
    .fetch_one(&mut **tx)
    .await?
    .try_into()?;
    let access_level = validated.access_level.unwrap_or(current.access_level);
    require_skill_clearance_on(tx, actor, company, access_level.max(current.access_level)).await?;

    let merged_files = validated.files.unwrap_or(current.files);
    let merged_tools: Vec<String> = match validated.required_tools {
        Some(names) => names.into_iter().map(|n| n.as_str().to_owned()).collect(),
        None => current.required_tools,
    };

    revisions::check_revision_layer_constraints_on(
        tx,
        company,
        skill_id,
        &merged_tools,
        validated.instructions.len(),
        sources,
    )
    .await?;

    let revision_id = Uuid::new_v4();
    let next_number = current
        .revision_number
        .checked_add(1)
        .ok_or_else(|| AppError::Internal("Skill revision number overflow".into()))?;
    let provenance = validated
        .created_by
        .unwrap_or_else(|| CreationProvenance::user(actor.user_id()));
    let created_by = encode_provenance(&provenance)?;
    let files_json = serde_json::to_value(&merged_files)
        .map_err(|_| AppError::BadRequest("Invalid skill assets".into()))?;

    sqlx::query(
        "INSERT INTO skill_revisions \
            (id, company_id, skill_id, number, name, description, instructions, files, required_tools, created_by, decision_id, slug, access_level) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(revision_id)
    .bind(company.as_uuid())
    .bind(skill_id)
    .bind(next_number)
    .bind(&validated.name)
    .bind(&validated.description)
    .bind(&validated.instructions)
    .bind(files_json)
    .bind(&merged_tools)
    .bind(&created_by)
    .bind(decision_id)
    .bind(&validated.slug)
    .bind(access_level.as_i16())
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;

    sqlx::query(
        "UPDATE skills SET slug = $1, current_revision_id = $2, updated_at = CURRENT_TIMESTAMP \
          WHERE company_id = $3 AND id = $4",
    )
    .bind(&validated.slug)
    .bind(revision_id)
    .bind(company.as_uuid())
    .bind(skill_id)
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;

    fetch_skill_on(tx, skill_id).await
}

async fn restore_company_skill_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company: CompanyId,
    skill_id: Uuid,
    expected_revision_id: Uuid,
    source_revision_id: Uuid,
    sources: &revisions::SkillStepSources,
) -> AppResult<Skill> {
    #[derive(sqlx::FromRow)]
    struct LockedSkill {
        unit_id: Option<Uuid>,
        current_revision_id: Uuid,
    }
    let locked: LockedSkill = sqlx::query_as(
        "SELECT unit_id, current_revision_id FROM skills \
          WHERE company_id = $1 AND id = $2 \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(skill_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Skill not found in this company.".into()))?;
    let unit = DepartmentId::new(
        locked
            .unit_id
            .ok_or_else(|| AppError::Internal("Company skill missing unit".into()))?,
    );
    require_unit_management_on(tx, actor, company, unit).await?;

    if locked.current_revision_id != expected_revision_id {
        return Err(AppError::Conflict(
            "Skill was modified concurrently; reload the latest revision and retry.".into(),
        ));
    }
    let current = fetch_skill_on(tx, skill_id).await?;

    #[derive(sqlx::FromRow)]
    struct SourceRev {
        slug: String,
        access_level: i16,
        name: String,
        description: String,
        instructions: String,
        files: serde_json::Value,
        required_tools: Vec<String>,
    }
    let source: SourceRev = sqlx::query_as(
        "SELECT slug::text AS slug, access_level::smallint AS access_level, name, description, instructions, files, required_tools \
           FROM skill_revisions \
          WHERE company_id = $1 AND skill_id = $2 AND id = $3",
    )
    .bind(company.as_uuid())
    .bind(skill_id)
    .bind(source_revision_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Skill revision not found.".into()))?;

    let access_level = AccessLevel::try_from(source.access_level)
        .map_err(|error| AppError::Internal(error.into()))?;
    require_skill_clearance_on(tx, actor, company, access_level.max(current.access_level)).await?;
    let restored = Skill {
        slug: SkillSlug::parse(&source.slug).map_err(AppError::BadRequest)?,
        access_level,
        name: source.name,
        description: source.description,
        instructions: source.instructions,
        files: serde_json::from_value(source.files)
            .map_err(|_| AppError::BadRequest("Invalid skill assets.".into()))?,
        required_tools: source.required_tools,
        ..current
    };
    restored.validate().map_err(AppError::BadRequest)?;
    revisions::check_revision_layer_constraints_on(
        tx,
        company,
        skill_id,
        &restored.required_tools,
        restored.instructions.len(),
        Some(sources),
    )
    .await?;

    let revision_id = Uuid::new_v4();
    let next_number = restored
        .revision_number
        .checked_add(1)
        .ok_or_else(|| AppError::Internal("Skill revision number overflow".into()))?;
    let created_by = encode_provenance(&CreationProvenance::user(actor.user_id()))?;

    sqlx::query(
        "INSERT INTO skill_revisions \
            (id, company_id, skill_id, number, name, description, instructions, files, required_tools, created_by, restored_from_id, slug, access_level) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(revision_id)
    .bind(company.as_uuid())
    .bind(skill_id)
    .bind(next_number)
    .bind(&restored.name)
    .bind(&restored.description)
    .bind(&restored.instructions)
    .bind(sqlx::types::Json(&restored.files))
    .bind(&restored.required_tools)
    .bind(&created_by)
    .bind(source_revision_id)
    .bind(restored.slug.as_str())
    .bind(access_level.as_i16())
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;

    sqlx::query(
        "UPDATE skills SET slug = $4, current_revision_id = $1, updated_at = CURRENT_TIMESTAMP \
          WHERE company_id = $2 AND id = $3",
    )
    .bind(revision_id)
    .bind(company.as_uuid())
    .bind(skill_id)
    .bind(restored.slug.as_str())
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;

    fetch_skill_on(tx, skill_id).await
}

async fn update_library_skill_on(
    tx: &mut Transaction<'_, Postgres>,
    skill_id: Uuid,
    expected_revision_id: Uuid,
    write: &SkillWrite,
) -> AppResult<Skill> {
    let mut validated = write.clone();
    validated.normalize()?;
    if validated
        .access_level
        .is_some_and(|level| level != AccessLevel::PUBLIC)
    {
        return Err(AppError::BadRequest(
            "Library skills must be public.".into(),
        ));
    }
    let locked_rev: Option<Uuid> = sqlx::query_scalar(
        "SELECT current_revision_id FROM skills \
          WHERE company_id IS NULL AND id = $1 \
          FOR UPDATE",
    )
    .bind(skill_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(locked_rev) = locked_rev else {
        return Err(AppError::NotFound(
            "Skill not found in this library.".into(),
        ));
    };
    if locked_rev != expected_revision_id {
        return Err(AppError::Conflict(
            "Skill was modified concurrently; reload the latest revision and retry.".into(),
        ));
    }
    let current: Skill = sqlx::query_as::<_, SkillDb>(&format!(
        "SELECT {SKILL_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
          WHERE skill.company_id IS NULL AND skill.id = $1"
    ))
    .bind(skill_id)
    .fetch_one(&mut **tx)
    .await?
    .try_into()?;

    let merged_files = validated.files.unwrap_or(current.files);
    let merged_tools: Vec<String> = match validated.required_tools {
        Some(names) => names.into_iter().map(|n| n.as_str().to_owned()).collect(),
        None => current.required_tools,
    };
    let revision_id = Uuid::new_v4();
    let next_number = current
        .revision_number
        .checked_add(1)
        .ok_or_else(|| AppError::Internal("Skill revision number overflow".into()))?;
    let provenance = validated
        .created_by
        .unwrap_or_else(CreationProvenance::system);
    let created_by = encode_provenance(&provenance)?;
    let files_json = serde_json::to_value(&merged_files)
        .map_err(|_| AppError::BadRequest("Invalid skill assets".into()))?;

    sqlx::query(
        "INSERT INTO skill_revisions \
            (id, company_id, skill_id, number, name, description, instructions, files, required_tools, created_by, slug) \
         VALUES ($1, NULL, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(revision_id)
    .bind(skill_id)
    .bind(next_number)
    .bind(&validated.name)
    .bind(&validated.description)
    .bind(&validated.instructions)
    .bind(files_json)
    .bind(&merged_tools)
    .bind(&created_by)
    .bind(&validated.slug)
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;

    sqlx::query(
        "UPDATE skills SET slug = $1, current_revision_id = $2, updated_at = CURRENT_TIMESTAMP \
          WHERE company_id IS NULL AND id = $3",
    )
    .bind(&validated.slug)
    .bind(revision_id)
    .bind(skill_id)
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;

    fetch_skill_on(tx, skill_id).await
}

#[async_trait]
impl SkillManagementPersistence for PostgresPersistence {
    async fn create_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        unit_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        let skill = create_company_skill_on(
            &mut tx,
            WorkflowActor::authenticated(user_id)?,
            CompanyId::new(company_id),
            DepartmentId::new(unit_id),
            &write,
        )
        .await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(skill)
    }

    async fn create_library(&self, write: SkillWrite) -> AppResult<Skill> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        let skill = insert_skill_on(&mut tx, None, &write).await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(skill)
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

    async fn get_company(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<Option<Skill>> {
        let row = sqlx::query_as::<_, SkillDb>(&format!(
            "SELECT {SKILL_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
              WHERE skill.company_id = $1 AND skill.id = $2
                AND rev.access_level <= public.skill_reader_level($3, $1)"
        ))
        .bind(company_id)
        .bind(skill_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(AppError::from)?;
        row.map(TryInto::try_into).transpose()
    }

    async fn managed_skill_unit(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<Option<Uuid>> {
        Ok(sqlx::query_scalar(&format!(
            "SELECT skill.unit_id FROM skills AS skill {SKILL_JOIN}
              WHERE skill.company_id = $1 AND skill.id = $2
                AND public.unit_management_role($3, $1, skill.unit_id) IS NOT NULL
                AND rev.access_level <= public.skill_reader_level($3, $1)"
        ))
        .bind(company_id)
        .bind(skill_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn get_library(&self, skill_id: Uuid) -> AppResult<Option<Skill>> {
        let row = sqlx::query_as::<_, SkillDb>(&format!(
            "SELECT {SKILL_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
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
            "SELECT {SKILL_SUMMARY_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
              WHERE skill.company_id = $1 \
                AND rev.access_level <= public.skill_reader_level($5, $1) \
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
        user_id: Uuid,
        company_id: Uuid,
        units: &[Uuid],
        page: SkillPageRequest,
    ) -> AppResult<SkillPage> {
        let before_at = page.before.map(|cursor| cursor.updated_at);
        let before_id = page.before.map(|cursor| cursor.id);
        let rows = sqlx::query_as::<_, SkillSummaryDb>(&format!(
            "SELECT {SKILL_SUMMARY_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
              WHERE skill.company_id = $1 AND skill.unit_id = ANY($5) \
                AND rev.access_level <= public.skill_reader_level($6, $1) \
                AND ($2::timestamptz IS NULL OR (skill.updated_at, skill.id) < ($2, $3)) \
              ORDER BY skill.updated_at DESC, skill.id DESC LIMIT $4"
        ))
        .bind(company_id)
        .bind(before_at)
        .bind(before_id)
        .bind(i64::from(page.limit) + 1)
        .bind(units)
        .bind(user_id)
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
            "SELECT {SKILL_SUMMARY_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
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
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill> {
        let company = CompanyId::new(company_id);
        let actor = WorkflowActor::authenticated(actor)
            .map_err(|_| AppError::NotFound("Skill not found in this company.".into()))?;
        let sources = revisions::SkillStepSources::prefetch_on(
            &mut *self.pool.acquire().await?,
            company,
            skill_id,
        )
        .await?;
        let mut tx = management::begin(self, company, actor).await?;
        super::workflow::authority::authorize_person_with_locks(
            &mut tx,
            company,
            actor,
            super::workflow::row_locks::RowLocks::Wait,
        )
        .await?;
        let skill = update_company_skill_on(
            &mut tx,
            actor,
            company,
            None,
            skill_id,
            expected_revision_id,
            &write,
            None,
            Some(&sources),
        )
        .await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(skill)
    }

    async fn restore_company(
        &self,
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        source_revision_id: Uuid,
    ) -> AppResult<Skill> {
        let company = CompanyId::new(company_id);
        let actor = WorkflowActor::authenticated(actor)
            .map_err(|_| AppError::NotFound("Skill not found in this company.".into()))?;
        let sources = revisions::SkillStepSources::prefetch_on(
            &mut *self.pool.acquire().await?,
            company,
            skill_id,
        )
        .await?;
        let mut tx = management::begin(self, company, actor).await?;
        super::workflow::authority::authorize_person_with_locks(
            &mut tx,
            company,
            actor,
            super::workflow::row_locks::RowLocks::Wait,
        )
        .await?;
        let skill = restore_company_skill_on(
            &mut tx,
            actor,
            company,
            skill_id,
            expected_revision_id,
            source_revision_id,
            &sources,
        )
        .await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(skill)
    }

    async fn list_revisions(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        before: Option<i32>,
    ) -> AppResult<crate::entities::skill::SkillRevisionPage> {
        revisions::list_revisions_on(&self.pool, user_id, company_id, skill_id, before).await
    }

    async fn get_revision(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
        revision_id: Uuid,
    ) -> AppResult<Option<SkillRevision>> {
        revisions::get_revision_on(&self.pool, user_id, company_id, skill_id, revision_id).await
    }

    async fn where_used(
        &self,
        actor: Uuid,
        company_id: Uuid,
        skill_id: Uuid,
    ) -> AppResult<SkillWhereUsed> {
        revisions::where_used_on(&self.pool, actor, company_id, skill_id).await
    }

    async fn update_library(
        &self,
        skill_id: Uuid,
        expected_revision_id: Uuid,
        write: SkillWrite,
    ) -> AppResult<Skill> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        let skill =
            update_library_skill_on(&mut tx, skill_id, expected_revision_id, &write).await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(skill)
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
            WorkflowActor::authenticated(actor)?,
            CompanyId::new(company_id),
            crate::application::ports::unit_resources::UnitResourceKind::Skill,
            skill_id,
            DepartmentId::new(target),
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

    async fn list_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
    ) -> AppResult<Vec<LayerSkillAttachment>> {
        layer_skills::list_layer_skills(self, actor, company_id, target).await
    }

    async fn list_workflow_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        workflow_id: Uuid,
    ) -> AppResult<Vec<LayerSkillAttachment>> {
        layer_skills::list_workflow_layer_skills(self, actor, company_id, workflow_id).await
    }

    async fn list_attachable_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
    ) -> AppResult<Vec<SkillSummary>> {
        layer_skills::list_attachable_layer_skills(self, actor, company_id, target).await
    }

    async fn attach_layer_skill(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        skill_id: Uuid,
    ) -> AppResult<AttachLayerSkillResult> {
        layer_skills::attach_layer_skill(self, actor, company_id, target, skill_id).await
    }

    async fn reorder_layer_skills(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        attachment_ids: &[Uuid],
    ) -> AppResult<Vec<LayerSkillAttachment>> {
        layer_skills::reorder_layer_skills(self, actor, company_id, target, attachment_ids).await
    }

    async fn detach_layer_skill(
        &self,
        actor: Uuid,
        company_id: Uuid,
        target: LayerSkillTarget,
        attachment_id: Uuid,
    ) -> AppResult<()> {
        layer_skills::detach_layer_skill(self, actor, company_id, target, attachment_id).await
    }
}

#[cfg(test)]
#[path = "skill_tests.rs"]
mod tests;

/// A company skill write on a caller's transaction (plan 10 03C.5): the persistence recheck that
/// the actor manages the owning unit — the rule the use case applies through `manages_unit` —
/// then the insert the product's create runs. The caller holds the company write lock.
pub(crate) async fn create_company_skill_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company: CompanyId,
    unit: DepartmentId,
    write: &SkillWrite,
) -> AppResult<Skill> {
    require_unit_management_on(tx, actor, company, unit).await?;
    require_skill_clearance_on(
        tx,
        actor,
        company,
        write.access_level.unwrap_or(AccessLevel::PUBLIC),
    )
    .await?;
    insert_skill_on(tx, Some((company.as_uuid(), unit.as_uuid())), write).await
}

async fn require_skill_clearance_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company: CompanyId,
    level: AccessLevel,
) -> AppResult<()> {
    let clearance =
        super::workflow::knowledge::actor_level_on(tx, company, Some(actor.user_id())).await?;
    if clearance < level {
        return Err(AppError::Forbidden(
            "Skill revision exceeds your access level.".into(),
        ));
    }
    Ok(())
}

async fn require_unit_management_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company: CompanyId,
    unit: DepartmentId,
) -> AppResult<()> {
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
