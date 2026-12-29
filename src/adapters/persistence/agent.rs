use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    entities::{
        agent::Agent, creation::CreationProvenance, skill::Skill, value_objects::AvatarUrl,
    },
    use_cases::{
        agent::{AgentPersistence, AgentWrite},
        builtin_agent_library::{
            BuiltinAgentDefinition, BuiltinAgentInstallOutcome, BuiltinAgentLibraryPersistence,
        },
        skill::{AgentCapabilityReader, StoredAgentCapabilities},
    },
};

pub(crate) const AGENT_COLUMNS: &str = "\
    agent.id, agent.company_id, agent.name, agent.slug::text AS slug, agent.provider, agent.model, \
    agent.system_prompt, agent.description, agent.avatar_url, agent.created_by, agent.created_at, agent.draft_revision, agent.native_permissions, \
    (SELECT ARRAY(SELECT selected.user_id FROM agent_selected_users AS selected \
                   WHERE selected.company_id=principal.company_id AND selected.principal_id=principal.id \
                   ORDER BY selected.user_id) FROM principals AS principal \
      WHERE principal.company_id=agent.company_id AND principal.agent_id=agent.id \
        AND principal.selected_users_only) AS selected_user_ids, \
    COALESCE((SELECT principal.open_to_public FROM principals AS principal \
      WHERE principal.company_id = agent.company_id AND principal.agent_id = agent.id \
        AND principal.kind = 'agent'), false) AS open_to_public";

#[derive(sqlx::FromRow, Debug, Serialize)]
pub struct AgentDb {
    pub id: Uuid,
    pub company_id: Option<Uuid>,
    pub name: String,
    pub slug: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub system_prompt: Option<String>,
    pub native_permissions: String,
    pub description: Option<String>,
    pub avatar_url: Option<String>,
    pub created_by: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub draft_revision: i64,
    pub open_to_public: bool,
    pub selected_user_ids: Option<Vec<Uuid>>,
}

#[derive(sqlx::FromRow)]
struct AssignedSkillIdentity {
    skill_id: Uuid,
    assignment_id: Uuid,
}

impl TryFrom<AgentDb> for Agent {
    type Error = AppError;

    fn try_from(db: AgentDb) -> AppResult<Self> {
        Ok(Agent {
            id: db.id,
            draft_revision: u64::try_from(db.draft_revision)
                .ok()
                .and_then(|value| {
                    crate::entities::agent_capability::AgentDraftRevision::new(value).ok()
                })
                .ok_or_else(|| AppError::Internal("Invalid agents.draft_revision".into()))?,
            company_id: db.company_id,
            open_to_public: db.open_to_public,
            selected_user_ids: db.selected_user_ids,
            name: db.name,
            slug: db.slug,
            provider: db.provider,
            model: db.model,
            system_prompt: db.system_prompt,
            native_permissions: crate::domain::local_agents::LocalPermissions::parse(
                &db.native_permissions,
            )
            .map_err(|error| {
                AppError::Internal(format!("Invalid agents.native_permissions: {error}"))
            })?,
            description: db.description,
            avatar_url: db.avatar_url.map(AvatarUrl::from),
            created_by: serde_json::from_value(db.created_by).map_err(|err| {
                AppError::Internal(format!("Invalid agents.created_by provenance: {err}"))
            })?,
            created_at: db.created_at,
        })
    }
}

/// The provenance column for a write, after re-running its validation.
///
/// Application use cases normalize first, but persistence is also called by provisioning adapters
/// and maintenance code. Re-running the bounded, fail-closed validation before any SQL means an
/// alternate caller cannot store a value the normal write path would reject.
fn validated_created_by(write: &AgentWrite) -> AppResult<serde_json::Value> {
    let mut validated = write.clone();
    validated.normalize()?;
    serde_json::to_value(
        write
            .created_by
            .clone()
            .unwrap_or_else(CreationProvenance::system),
    )
    .map_err(|error| AppError::Internal(error.to_string()))
}

pub(crate) async fn insert_agent_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    company_id: Option<Uuid>,
    write: &AgentWrite,
) -> AppResult<()> {
    let created_by = validated_created_by(write)?;
    if company_id.is_none() && (write.open_to_public || write.selected_user_ids.is_some()) {
        return Err(AppError::BadRequest(
            "Library agents have no direct address to open.".into(),
        ));
    }
    sqlx::query(
        r#"INSERT INTO agents
           (id, company_id, name, slug, provider, model, system_prompt, description,
            avatar_url, created_by, native_permissions)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)"#,
    )
    .bind(id)
    .bind(company_id)
    .bind(&write.name)
    .bind(&write.slug)
    .bind(&write.provider)
    .bind(&write.model)
    .bind(&write.system_prompt)
    .bind(&write.description)
    .bind(write.avatar_url.as_ref().map(AvatarUrl::as_str))
    .bind(created_by)
    .bind(write.native_permissions.as_str())
    .execute(&mut **transaction)
    .await
    .map_err(|error| {
        if error
            .as_database_error()
            .and_then(|database| database.code())
            .as_deref()
            == Some("23505")
        {
            AppError::Conflict("An agent with that slug already exists.".into())
        } else {
            AppError::from(error)
        }
    })?;
    replace_agent_capabilities_on(transaction, company_id, id, write).await
}

pub(crate) async fn validate_agent_capabilities_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Option<Uuid>,
    write: &AgentWrite,
) -> AppResult<Vec<Skill>> {
    let mut skills = Vec::with_capacity(write.skill_ids.len());
    for skill_id in &write.skill_ids {
        let row = sqlx::query_as::<_, crate::adapters::persistence::skill::SkillDb>(&format!(
            "SELECT {} FROM skills AS skill {} \
             WHERE skill.id = $1 AND skill.company_id IS NOT DISTINCT FROM $2 \
             FOR KEY SHARE OF skill",
            crate::adapters::persistence::skill::SKILL_COLUMNS,
            crate::adapters::persistence::skill::SKILL_JOIN,
        ))
        .bind(skill_id)
        .bind(company_id)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(AppError::from)?
        .ok_or_else(|| {
            AppError::BadRequest(format!(
                "Skill {skill_id} does not belong to the agent's library."
            ))
        })?;
        skills.push(row.try_into()?);
    }

    Ok(skills)
}

pub(crate) async fn replace_agent_capabilities_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Option<Uuid>,
    agent_id: Uuid,
    write: &AgentWrite,
) -> AppResult<()> {
    let _ = validate_agent_capabilities_on(transaction, company_id, write).await?;
    if let Some(bindings) = &write.tool_bindings {
        super::agent_capability::replace_bindings_on(transaction, company_id, agent_id, bindings)
            .await?;
    }
    let previous: Vec<AssignedSkillIdentity> =
        sqlx::query_as("SELECT skill_id,assignment_id FROM agent_skills WHERE agent_id=$1")
            .bind(agent_id)
            .fetch_all(&mut **transaction)
            .await?;
    sqlx::query("DELETE FROM agent_skills WHERE agent_id = $1")
        .bind(agent_id)
        .execute(&mut **transaction)
        .await
        .map_err(AppError::from)?;

    // A statement per row, deliberately. This list comes from a person editing the agent form -- a
    // handful of skills -- so an `unnest` rewrite would buy nothing measurable. The collections
    // that arrive from outside (message participants, inbound associations) are the ones written
    // as one statement; `plan/db_audit/phase2.md` has the reasoning.
    for (position, skill_id) in write.skill_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO agent_skills (company_id, agent_id, skill_id, position, assignment_id) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(company_id)
        .bind(agent_id)
        .bind(skill_id)
        .bind(position as i32)
        .bind(
            previous
                .iter()
                .find(|assigned| &assigned.skill_id == skill_id)
                .map(|assigned| assigned.assignment_id)
                .unwrap_or_else(Uuid::new_v4),
        )
        .execute(&mut **transaction)
        .await
        .map_err(capability_relationship_error)?;
    }
    Ok(())
}

fn capability_relationship_error(error: sqlx::Error) -> AppError {
    let Some(database) = error.as_database_error() else {
        return AppError::from(error);
    };
    match database.constraint() {
        Some("agent_skills_agent_scope_check") | Some("agent_skills_skill_scope_check") => {
            AppError::BadRequest("The selected skill belongs to another library.".into())
        }
        _ => AppError::from(error),
    }
}

#[async_trait]
impl BuiltinAgentLibraryPersistence for PostgresPersistence {
    async fn ensure_library_agent(
        &self,
        mut definition: BuiltinAgentDefinition,
    ) -> AppResult<BuiltinAgentInstallOutcome> {
        definition.write.normalize()?;
        let mut transaction = self.pool.begin().await.map_err(AppError::from)?;
        let lock_key = format!("builtin-agent-library:{}", definition.write.slug);
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(lock_key)
            .execute(&mut *transaction)
            .await
            .map_err(AppError::from)?;

        let already_present: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE company_id IS NULL AND slug = $1)",
        )
        .bind(&definition.write.slug)
        .fetch_one(&mut *transaction)
        .await
        .map_err(AppError::from)?;
        if already_present {
            transaction.commit().await.map_err(AppError::from)?;
            return Ok(BuiltinAgentInstallOutcome::AlreadyPresent);
        }

        insert_agent_on(&mut transaction, definition.id, None, &definition.write).await?;
        transaction.commit().await.map_err(AppError::from)?;
        Ok(BuiltinAgentInstallOutcome::Created)
    }
}

/// Save an agent's settings and capabilities in one transaction.
#[cfg(test)]
pub(crate) async fn update_agent(
    persistence: &PostgresPersistence,
    id: Uuid,
    write: AgentWrite,
) -> AppResult<Agent> {
    let mut tx = persistence.pool.begin().await.map_err(AppError::from)?;
    let company_id: Option<Uuid> =
        sqlx::query_scalar("SELECT company_id FROM agents WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(AppError::from)?
            .ok_or_else(crate::use_cases::agent::agent_not_found)?;
    let db = update_agent_on(&mut tx, company_id, id, &write).await?;
    tx.commit()
        .await
        .map_err(super::agent_capability::relationship_error)?;
    db.try_into()
}

pub(super) async fn require_selection_owner_on(
    db: &mut sqlx::PgConnection,
    company: Uuid,
    actor: Uuid,
    write: &AgentWrite,
) -> AppResult<()> {
    if write.selected_user_ids.is_some() {
        let owner: bool = sqlx::query_scalar("SELECT user_id=$2 FROM companies WHERE id=$1")
            .bind(company)
            .bind(actor)
            .fetch_one(db)
            .await?;
        if !owner {
            return Err(AppError::Forbidden(
                "Only the company owner can restrict an agent to selected users.".into(),
            ));
        }
    }
    Ok(())
}

pub(super) async fn write_direct_settings_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Option<Uuid>,
    id: Uuid,
    write: &AgentWrite,
) -> AppResult<()> {
    let Some(company) = company_id else {
        return if write.open_to_public || write.selected_user_ids.is_some() {
            Err(AppError::BadRequest(
                "Library agents have no direct address to open.".into(),
            ))
        } else {
            Ok(())
        };
    };
    let updated: Option<Uuid> = sqlx::query_scalar(
        "UPDATE principals AS principal SET open_to_public = $3, display_label = $4, selected_users_only = $6, \
           settings_revision = principal.settings_revision + CASE WHEN agent.slug::text <> $5 OR $6 THEN 1 ELSE 0 END, \
           updated_at = CURRENT_TIMESTAMP \
         FROM agents AS agent WHERE principal.company_id = $1 AND principal.agent_id = $2 \
           AND principal.kind = 'agent' AND agent.company_id = principal.company_id \
           AND agent.id = principal.agent_id RETURNING principal.id",
    )
    .bind(company).bind(id).bind(write.open_to_public).bind(&write.name).bind(&write.slug).bind(write.selected_user_ids.is_some())
    .fetch_optional(&mut **tx).await?;
    let principal = updated
        .ok_or_else(|| AppError::NotFound("Agent principal not found in this company.".into()))?;
    sqlx::query("DELETE FROM agent_selected_users WHERE company_id=$1 AND principal_id=$2")
        .bind(company)
        .bind(principal)
        .execute(&mut **tx)
        .await?;
    if let Some(users) = &write.selected_user_ids {
        let saved = sqlx::query(
            "INSERT INTO agent_selected_users(company_id, principal_id, user_id)
             SELECT $1, $2, member.root_user_id FROM department_members AS member
             WHERE member.company_id=$1 AND member.root_user_id=ANY($3)",
        )
        .bind(company)
        .bind(principal)
        .bind(users)
        .execute(&mut **tx)
        .await?;
        if saved.rows_affected() != users.len() as u64 {
            return Err(AppError::BadRequest(
                "Select current members of this company.".into(),
            ));
        }
    }
    Ok(())
}

pub(in crate::adapters::persistence) async fn update_agent_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Option<Uuid>,
    id: Uuid,
    write: &AgentWrite,
) -> AppResult<AgentDb> {
    validated_created_by(write)?;
    write_direct_settings_on(tx, company_id, id, write).await?;
    replace_agent_capabilities_on(tx, company_id, id, write).await?;
    let stored = sqlx::query_as::<_, AgentDb>(&format!(
        r#"UPDATE agents AS agent
           SET name = $1, slug = $2, provider = $3, model = $4, system_prompt = $5,
               description = $6, avatar_url = $7, draft_revision = draft_revision + 1,
               native_permissions = $10
           WHERE id = $8 AND company_id IS NOT DISTINCT FROM $9
           RETURNING {AGENT_COLUMNS}"#
    ))
    .bind(&write.name)
    .bind(&write.slug)
    .bind(&write.provider)
    .bind(&write.model)
    .bind(&write.system_prompt)
    .bind(&write.description)
    .bind(write.avatar_url.as_ref().map(AvatarUrl::as_str))
    .bind(id)
    .bind(company_id)
    .bind(write.native_permissions.as_str())
    .fetch_optional(&mut **tx)
    .await
    .map_err(slug_conflict)?
    .ok_or_else(crate::use_cases::agent::agent_not_found)?;
    if let Some(company) = company_id {
        sync_agent_address_on(tx, company, id, &write.slug).await?;
    }
    Ok(stored)
}

async fn sync_agent_address_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company: Uuid,
    agent: Uuid,
    slug: &str,
) -> AppResult<()> {
    // write_direct_settings_on already holds this principal before any binding lock.
    let principal: Option<Uuid> = sqlx::query_scalar(
        "UPDATE addresses AS address SET slug=$3 FROM principals AS principal \
         WHERE principal.company_id=$1 AND principal.agent_id=$2 AND principal.kind='agent' \
           AND address.company_id=principal.company_id AND address.principal_id=principal.id \
         RETURNING principal.id",
    )
    .bind(company)
    .bind(agent)
    .bind(slug)
    .fetch_optional(&mut **tx)
    .await
    .map_err(slug_conflict)?;
    let principal = principal
        .ok_or_else(|| AppError::Internal("Company agent has no direct address".into()))?;
    super::integration::email_binding::sync_principal_email_binding_on(
        tx,
        company,
        crate::entities::transport::PrincipalId::new(principal),
    )
    .await
}

fn slug_conflict(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .and_then(|db| db.code())
        .as_deref()
        == Some("23505")
    {
        return AppError::Conflict("An agent with that slug already exists.".into());
    }
    AppError::from(error)
}

#[async_trait]
impl AgentPersistence for PostgresPersistence {
    #[cfg(test)]
    async fn create(&self, company_id: Uuid, write: AgentWrite) -> AppResult<Agent> {
        let id = Uuid::new_v4();
        let mut transaction = self.pool.begin().await?;
        insert_agent_on(&mut transaction, id, Some(company_id), &write).await?;
        let principal = super::participant::create_agent_principal_on(
            &mut transaction,
            company_id,
            id,
            &write.name,
        )
        .await?;
        // A company agent lives at the root unless placed (plan 11 02A.1), as creation writes it.
        sqlx::query(
            "INSERT INTO department_members (company_id, department_id, principal_id, access_level) \
             SELECT $1, id, $2, 0 FROM departments WHERE company_id = $1 AND is_root",
        )
        .bind(company_id)
        .bind(principal.as_uuid())
        .execute(&mut *transaction)
        .await?;
        write_direct_settings_on(&mut transaction, Some(company_id), id, &write).await?;
        let db = sqlx::query_as::<_, AgentDb>(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents AS agent WHERE id = $1"
        ))
        .bind(id)
        .fetch_one(&mut *transaction)
        .await?;
        transaction
            .commit()
            .await
            .map_err(super::agent_capability::relationship_error)?;
        db.try_into()
    }

    async fn create_library(&self, write: AgentWrite) -> AppResult<Agent> {
        let id = Uuid::new_v4();
        let mut transaction = self.pool.begin().await?;
        insert_agent_on(&mut transaction, id, None, &write).await?;
        let db = sqlx::query_as::<_, AgentDb>(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents AS agent WHERE id = $1"
        ))
        .bind(id)
        .fetch_one(&mut *transaction)
        .await?;
        transaction
            .commit()
            .await
            .map_err(super::agent_capability::relationship_error)?;
        db.try_into()
    }

    async fn get_by_id(&self, id: Uuid) -> AppResult<Option<Agent>> {
        let db = sqlx::query_as::<_, AgentDb>(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents AS agent WHERE agent.id = $1"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(AppError::from)?;

        db.map(TryInto::try_into).transpose()
    }

    async fn list_by_company_id(&self, company_id: Uuid) -> AppResult<Vec<Agent>> {
        let db_list = sqlx::query_as::<_, AgentDb>(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents AS agent WHERE agent.company_id = $1 \
             ORDER BY agent.created_at DESC, agent.id DESC LIMIT 200"
        ))
        .bind(company_id)
        .fetch_all(&self.pool)
        .await
        .map_err(AppError::from)?;

        db_list.into_iter().map(TryInto::try_into).collect()
    }

    async fn list_managed_agents(
        &self,
        actor: crate::application::workflow::WorkflowActor,
        company: crate::domain::workflow::CompanyId,
    ) -> AppResult<Vec<Agent>> {
        let mut tx = super::workflow::management::begin(self, company, actor).await?;
        super::workflow::management::authorize_target_on(
            &mut tx,
            company,
            actor,
            crate::application::ports::administration::ManagementTarget::AnyUnit,
        )
        .await?;
        let rows: Vec<AgentDb> = sqlx::query_as(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents AS agent WHERE agent.company_id=$1 \
             AND agent_management_role($2,$1,agent.id) IS NOT NULL ORDER BY agent.name,agent.id"
        ))
        .bind(company.as_uuid())
        .bind(actor.user_id())
        .fetch_all(&mut *tx)
        .await?;
        let agents = rows
            .into_iter()
            .map(Agent::try_from)
            .collect::<AppResult<Vec<_>>>()?;
        tx.commit().await?;
        Ok(agents)
    }

    async fn list_library(&self) -> AppResult<Vec<Agent>> {
        let rows = sqlx::query_as::<_, AgentDb>(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents AS agent WHERE agent.company_id IS NULL \
             ORDER BY agent.created_at DESC, agent.id DESC LIMIT 200"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(AppError::from)?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    async fn update_library_agent(&self, id: Uuid, write: AgentWrite) -> AppResult<Agent> {
        let mut tx = self.pool.begin().await?;
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM agents WHERE id=$1 AND company_id IS NULL FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(crate::use_cases::agent::agent_not_found)?;
        let db = update_agent_on(&mut tx, None, id, &write).await?;
        tx.commit()
            .await
            .map_err(super::agent_capability::relationship_error)?;
        db.try_into()
    }

    async fn delete_library_agent(&self, id: Uuid) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM agents WHERE id=$1 AND company_id IS NULL FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(crate::use_cases::agent::agent_not_found)?;
        let locks = lock_agent_delete_on(&mut tx, id)
            .await?
            .ok_or_else(crate::use_cases::agent::agent_not_found)?;
        finish_agent_delete_on(&mut tx, locks).await?;
        tx.commit().await.map_err(agent_delete_error)
    }

    #[cfg(test)]
    async fn update(&self, id: Uuid, write: AgentWrite) -> AppResult<Agent> {
        update_agent(self, id, write).await
    }

    /// Retire the agent: its principal becomes an outsider and keeps everything it wrote and took
    /// part in, then the agent row goes. The database refuses a delete that would take history
    /// with it, so this is the only way an agent that has spoken can be deleted.
    #[cfg(test)]
    async fn delete(&self, id: Uuid) -> AppResult<()> {
        let mut transaction = self.pool.begin().await.map_err(AppError::from)?;
        let Some(locks) = lock_agent_delete_on(&mut transaction, id).await? else {
            return Ok(());
        };
        finish_agent_delete_on(&mut transaction, locks).await?;
        // Run history is held by deferred foreign keys, so it is refused here, at commit.
        transaction.commit().await.map_err(agent_delete_error)?;

        Ok(())
    }
}

/// Proof that [`lock_agent_delete_on`] ran: private fields, so the finish cannot run without it.
pub(in crate::adapters::persistence) struct AgentDeleteLocks {
    agent: Uuid,
    /// `None` for a library agent.
    company: Option<Uuid>,
}

/// The locks agent deletion takes before writing: its company `FOR NO KEY UPDATE`, then the agent
/// `FOR UPDATE`. `None` when the agent is gone.
///
/// The company comes first (memory E2 order users → company → … → agent): company deletion
/// takes `FOR UPDATE` and then the memory rows before cascading to agents, so an agent delete
/// holding the agent and then retiring its namespaces would deadlock with it (review p7b r1 M4).
/// The company lock also serializes principal demotion and derived channel-grant cleanup with
/// admission and department writers, before either side locks channels or the agent (02WR-P02-D1/r2).
///
/// Locking the agent next means a concurrent `create_agent_principal_on` -- whose foreign key
/// check needs a share lock on this row -- either committed before us, so its principal is
/// demoted below, or waits and then fails against the deleted agent. It cannot slip a fresh
/// agent principal in between the demotion and the delete.
pub(in crate::adapters::persistence) async fn lock_agent_delete_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> AppResult<Option<AgentDeleteLocks>> {
    let company: Option<Option<Uuid>> =
        sqlx::query_scalar("SELECT company_id FROM agents WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut **transaction)
            .await?;
    let Some(company) = company else {
        return Ok(None);
    };
    if let Some(company) = company {
        sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
            .bind(company)
            .fetch_optional(&mut **transaction)
            .await?;
    }
    // An agent never changes company, so the company read above is the one locked.
    let company_id: Option<Option<Uuid>> =
        sqlx::query_scalar!("SELECT company_id FROM agents WHERE id = $1 FOR UPDATE", id)
            .fetch_optional(&mut **transaction)
            .await
            .map_err(AppError::from)?;
    Ok(company_id.map(|company| AgentDeleteLocks { agent: id, company }))
}

/// Everything after [`lock_agent_delete_on`]: retire the namespaces, demote the principal, delete.
pub(in crate::adapters::persistence) async fn finish_agent_delete_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    locks: AgentDeleteLocks,
) -> AppResult<()> {
    let AgentDeleteLocks {
        agent: id,
        company: company_id,
    } = locks;
    // A library agent has no company and so no principal. Grants stay on the demoted
    // principal, as `remove_member` leaves a removed member's: with no identity left, no
    // inbound address can reach them.
    if let Some(company_id) = company_id {
        retire_agent_principal_on(transaction, company_id, id).await?;
        sqlx::query(
            "DELETE FROM agent_selected_users WHERE company_id=$1 AND principal_id IN
            (SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2)",
        )
        .bind(company_id)
        .bind(id)
        .execute(&mut **transaction)
        .await?;
        sqlx::query!(
            r#"UPDATE principals
                   SET kind = 'external', agent_id = NULL, updated_at = CURRENT_TIMESTAMP
                   WHERE company_id = $1 AND agent_id = $2"#,
            company_id,
            id
        )
        .execute(&mut **transaction)
        .await
        .map_err(AppError::from)?;
    }
    sqlx::query!("DELETE FROM agents WHERE id = $1", id)
        .execute(&mut **transaction)
        .await
        .map_err(agent_delete_error)?;
    if let Some(company) = company_id {
        Box::pin(super::workflow::follow_reviewers::refresh_on(
            transaction,
            crate::domain::workflow::CompanyId::new(company),
        ))
        .await?;
    }
    Ok(())
}

async fn retire_agent_principal_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company: Uuid,
    agent: Uuid,
) -> AppResult<()> {
    let principal: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2 FOR UPDATE",
    )
    .bind(company)
    .bind(agent)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(principal) = principal else {
        return Ok(());
    };
    let retained: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE company_id=$1 AND principal_id=$2) \
         OR EXISTS(SELECT 1 FROM workflow_runs WHERE company_id=$1 AND principal_id=$2)",
    )
    .bind(company)
    .bind(principal)
    .fetch_one(&mut **tx)
    .await?;
    if retained {
        return Err(AppError::Conflict(
            "This agent has direct threads or runs and cannot be deleted.".into(),
        ));
    }
    // Its room member bindings go with it unless a room run still names one (09R-P03-D1 r2 F8).
    let room_runs: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_runs AS run JOIN workflow_bindings AS binding \
           ON binding.company_id=run.company_id AND binding.id=run.binding_id \
         WHERE binding.company_id=$1 AND binding.member_principal_id=$2)",
    )
    .bind(company)
    .bind(principal)
    .fetch_one(&mut **tx)
    .await?;
    if room_runs {
        return Err(AppError::Conflict(
            "This agent has room runs and cannot be deleted.".into(),
        ));
    }
    // Keep the settings revision; clear its selection before removing the actual binding. A room
    // member's settings row stays, cleared, with the demoted principal: the settings guard keeps
    // every revision while its principal exists (09R-P03-B1-R1-F6 disposition of r2 F8).
    sqlx::query(
        "UPDATE channel_reply_settings SET revision=revision+1,binding_id=NULL,binding_revision=NULL, \
         contract=NULL,approval_policy=NULL WHERE company_id=$1 AND (principal_id=$2 OR member_principal_id=$2) \
         AND binding_id IS NOT NULL",
    ).bind(company).bind(principal).execute(&mut **tx).await?;
    sqlx::query(
        "DELETE FROM workflow_bindings WHERE company_id=$1 AND (principal_id=$2 OR member_principal_id=$2)",
    )
        .bind(company)
        .bind(principal)
        .execute(&mut **tx)
        .await?;
    super::memory::retire_namespaces_on(
        tx,
        company,
        crate::application::memory::NamespaceOwner::Principal(
            crate::entities::transport::PrincipalId::new(principal),
        ),
    )
    .await?;
    Ok(())
}

/// Name what still holds an agent instead of reporting every refusal as one cause.
pub(super) fn agent_delete_error(error: sqlx::Error) -> AppError {
    let constraint = error
        .as_database_error()
        .and_then(|database| database.constraint())
        .map(str::to_owned);
    match constraint.as_deref() {
        Some("agent_history_conversations_company_id_agent_id_fkey") => AppError::Conflict(
            "This agent has retained conversation history and cannot be deleted.".into(),
        ),
        Some("agent_revisions_company_id_agent_id_fkey") => AppError::Conflict(
            "This agent has published revisions and cannot be deleted. Deactivate it instead."
                .into(),
        ),
        Some("workflow_binding_revisions_company_id_version_id_fkey" | "agent_manifest_revisions_company_id_agent_id_revision_id_fkey") => AppError::Conflict(
            "This agent is referenced by a retained workflow binding or manifest and cannot be deleted.".into(),
        ),
        Some("agent_binding_grants_company_id_agent_id_binding_id_fkey" | "agent_skill_grants_company_id_agent_id_assignment_id_skill_fkey") => AppError::Conflict(
            "This agent has retained capability grant records and cannot be deleted.".into(),
        ),
        Some(
            "task_harness_runs_company_id_agent_id_fkey"
            | "model_usage_calls_company_id_agent_id_fkey"
            | "model_usage_history_company_id_agent_id_fkey",
        ) => AppError::Conflict("This agent has run history and cannot be deleted.".into()),
        _ => AppError::from(error),
    }
}

#[async_trait]
impl AgentCapabilityReader for PostgresPersistence {
    async fn load_capabilities(
        &self,
        company_id: Uuid,
        agent_id: Uuid,
        viewer: Option<Uuid>,
    ) -> AppResult<Option<StoredAgentCapabilities>> {
        let mut transaction = self.pool.begin().await.map_err(AppError::from)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *transaction)
            .await
            .map_err(AppError::from)?;
        let row = sqlx::query_as::<_, AgentDb>(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents AS agent \
             WHERE agent.id = $1 \
               AND (agent.company_id = $2 OR agent.company_id IS NULL)"
        ))
        .bind(agent_id)
        .bind(company_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(AppError::from)?;
        let Some(row) = row else {
            transaction.commit().await.map_err(AppError::from)?;
            return Ok(None);
        };
        let agent: Agent = row.try_into()?;
        let skill_rows = sqlx::query_as::<_, super::skill::SkillSummaryDb>(
            "WITH viewer AS (
                SELECT CASE WHEN $2::uuid IS NULL THEN 0 ELSE public.skill_reader_level($2, $3) END AS level
             )
             SELECT skill.id, skill.company_id, skill.unit_id, skill.current_revision_id,
                    rev.number AS revision_number, rev.access_level::smallint AS access_level,
                    skill.updated_at,
                    CASE WHEN rev.access_level <= viewer.level THEN rev.slug::text ELSE 'restricted-skill' END AS slug,
                    CASE WHEN rev.access_level <= viewer.level THEN rev.name ELSE 'Restricted skill' END AS name,
                    CASE WHEN rev.access_level <= viewer.level THEN rev.description ELSE 'Requires higher skill clearance.' END AS description,
                    CASE WHEN rev.access_level <= viewer.level THEN jsonb_array_length(rev.files) ELSE 0 END AS file_count,
                    CASE WHEN rev.access_level <= viewer.level THEN cardinality(rev.required_tools) ELSE 0 END AS required_tool_count
               FROM agent_skills AS selection
               JOIN skills AS skill ON skill.id = selection.skill_id
               JOIN skill_revisions AS rev ON rev.skill_id = skill.id AND rev.id = skill.current_revision_id
               CROSS JOIN viewer WHERE selection.agent_id = $1 ORDER BY selection.position",
        )
        .bind(agent_id)
        .bind(viewer)
        .bind(company_id)
        .fetch_all(&mut *transaction)
        .await?;
        let skills = skill_rows
            .into_iter()
            .map(TryInto::try_into)
            .collect::<AppResult<Vec<_>>>()?;
        transaction.commit().await.map_err(AppError::from)?;
        Ok(Some(StoredAgentCapabilities { agent, skills }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::persistence::test_support::test_pool;
    use crate::use_cases::agent::AgentWrite;
    use crate::use_cases::builtin_agent_library::{
        BuiltinAgentDefinition, BuiltinAgentInstallOutcome, BuiltinAgentLibraryPersistence,
    };
    use crate::use_cases::company::{CompanyPersistence, CompanyWrite};
    use crate::use_cases::user::UserPersistence;
    use serde_json::json;

    #[test]
    fn malformed_provenance_is_a_conversion_error_not_a_panic() {
        let db = AgentDb {
            native_permissions: "full".into(),
            draft_revision: 1,
            open_to_public: false,
            selected_user_ids: None,
            id: Uuid::new_v4(),
            company_id: None,
            name: "Broken".into(),
            slug: "broken".into(),
            provider: None,
            model: None,
            system_prompt: None,
            description: None,
            avatar_url: None,
            created_by: json!({}),
            created_at: Utc::now(),
        };

        let error = Agent::try_from(db).expect_err("malformed provenance must be fallible");
        assert!(error.to_string().contains("agents.created_by"));
    }

    #[tokio::test]
    async fn competing_builtin_installers_create_one_library_agent() {
        let Some(pool) = test_pool().await else {
            return;
        };
        let persistence = PostgresPersistence::new(pool);
        let suffix = Uuid::new_v4().simple().to_string();
        let definition = BuiltinAgentDefinition {
            id: Uuid::new_v4(),
            write: AgentWrite {
                name: "Built-in test agent".into(),
                slug: format!("builtin-{suffix}"),
                system_prompt: Some("Test the startup installer.".into()),
                ..Default::default()
            },
        };

        let (first, second) = tokio::join!(
            persistence.ensure_library_agent(definition.clone()),
            persistence.ensure_library_agent(definition.clone())
        );
        let outcomes = [first.unwrap(), second.unwrap()];

        assert!(outcomes.contains(&BuiltinAgentInstallOutcome::Created));
        assert!(outcomes.contains(&BuiltinAgentInstallOutcome::AlreadyPresent));
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agents WHERE company_id IS NULL AND slug = $1",
        )
        .bind(&definition.write.slug)
        .fetch_one(persistence.pool())
        .await
        .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn postgres_agent_persistence_works() {
        let Some(pool) = test_pool().await else {
            return;
        };

        let persistence = PostgresPersistence::new(pool);

        let owner_username = format!("owner_{}", Uuid::new_v4().simple());
        let owner_email = format!("{}@example.com", owner_username);
        let _ = persistence
            .create_user(&owner_username, &owner_email, "hash")
            .await;
        let owner = persistence
            .get_by_email(&owner_email)
            .await
            .unwrap()
            .unwrap();

        let company = CompanyPersistence::create(
            &persistence,
            owner.id,
            CompanyWrite {
                name: "Agent Corp".to_string(),
                slug: "agent-corp".to_string(),
                ..CompanyWrite::default()
            },
        )
        .await
        .unwrap();

        let agent = AgentPersistence::create(
            &persistence,
            company.id,
            AgentWrite {
                name: "Support Agent".to_string(),
                slug: "support-agent".to_string(),
                provider: Some("openai".to_string()),
                model: Some("gpt-4o".to_string()),
                system_prompt: Some("You are a helpful support agent.".to_string()),
                description: Some("Answers customer support questions.".to_string()),
                avatar_url: Some(AvatarUrl::from("https://example.com/support.png")),
                created_by: None,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        crate::adapters::persistence::test_support::register_native_agent_address(
            &persistence,
            &agent,
        )
        .await;
        assert_eq!(agent.name, "Support Agent");
        assert_eq!(agent.slug, "support-agent");
        assert_eq!(agent.provider.as_deref(), Some("openai"));
        assert_eq!(agent.model.as_deref(), Some("gpt-4o"));
        assert_eq!(
            agent.system_prompt.as_deref(),
            Some("You are a helpful support agent.")
        );
        assert_eq!(
            agent.avatar_url,
            Some(AvatarUrl::from("https://example.com/support.png"))
        );

        let fetched = AgentPersistence::get_by_id(&persistence, agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fetched.id, agent.id);

        let list = AgentPersistence::list_by_company_id(&persistence, company.id)
            .await
            .unwrap();
        assert_eq!(list.len(), 1);

        let updated = AgentPersistence::update(
            &persistence,
            agent.id,
            AgentWrite {
                name: "Support Agent V2".to_string(),
                slug: "support-agent-v2".to_string(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.name, "Support Agent V2");
        // Clearing the field clears the picture -- a blank avatar box is how one is removed.
        assert_eq!(updated.avatar_url, None);

        AgentPersistence::delete(&persistence, agent.id)
            .await
            .unwrap();
        let list_after = AgentPersistence::list_by_company_id(&persistence, company.id)
            .await
            .unwrap();
        assert_eq!(list_after.len(), 0);

        let _ = CompanyPersistence::delete(&persistence, company.id).await;
    }
}

#[cfg(test)]
#[path = "agent_retire_tests.rs"]
mod retire_tests;

#[cfg(test)]
#[path = "agent_constraint_tests.rs"]
mod constraint_tests;
