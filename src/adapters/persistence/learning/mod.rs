//! Postgres persistence for learnings, learning modes, and model-step practice loading.
pub(crate) mod fold;
pub(in crate::adapters::persistence) mod pass;
mod practices;
pub(in crate::adapters::persistence) mod rows;
pub(crate) mod run_practices;
mod writes;

use crate::application::learning::{
    LearningHistoryCursor, LearningHistoryPage, LearningOwnerScope,
};
use async_trait::async_trait;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::{PostgresPersistence, administration, workflow::management},
    app_error::{AppError, AppResult},
    application::{
        learning::{
            AddLearning, ConfigureLearningPass, DepartmentLearningOverview, DeskLearningOverview,
            LearningPersistence, SetDepartmentMode, SetDeskMode, SupersedeLearning,
            WorkflowLearningOverview,
        },
        ports::administration::ManagementTarget,
        workflow::WorkflowActor,
    },
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::{AccessLevel, LevelActor},
        creation::CreationProvenance,
        department::DepartmentId,
        learning::{
            DepartmentLearningSettings, DeskLearningSettings, DeskLearningSummary, Learning,
            LearningId, LearningMode, LearningView,
        },
    },
};

pub(crate) use practices::{PracticeStep, load_practices_on};
pub(crate) use writes::check_reparent_chain_cap_on;

/// A checked learning writer inside the current persistence transaction.
#[derive(Clone)]
pub(super) enum LearningWriter {
    Person {
        actor: WorkflowActor,
        level: Option<LevelActor>,
    },
    StandIn {
        principal: Uuid,
        level: AccessLevel,
        root_role: Option<String>,
    },
}

impl LearningWriter {
    pub(super) fn cleared(&self, required: AccessLevel) -> bool {
        match self {
            Self::Person { level, .. } => level
                .is_some_and(|level| level.membership.is_owner() || level.access_level >= required),
            Self::StandIn { level, .. } => *level >= required,
        }
    }

    pub(super) async fn provenance_on(
        &self,
        db: &mut PgConnection,
    ) -> AppResult<CreationProvenance> {
        match self {
            Self::Person { actor, .. } => rows::actor_provenance_on(db, actor.user_id()).await,
            Self::StandIn { .. } => Ok(CreationProvenance::system()),
        }
    }

    pub(super) async fn manages_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        company: CompanyId,
        target: ManagementTarget,
    ) -> AppResult<bool> {
        match self {
            Self::Person { actor, .. } => {
                Ok(
                    administration::management_role_on(tx, actor.user_id(), company, target)
                        .await?
                        .is_some(),
                )
            }
            Self::StandIn {
                principal,
                root_role,
                ..
            } => {
                let (query, target_id) = match target {
                    ManagementTarget::Unit(unit) => (
                        "SELECT public.unit_management_role_for_principal($1,$2,$3,$4) IS NOT NULL",
                        unit.as_uuid(),
                    ),
                    ManagementTarget::Definition(workflow) => (
                        "SELECT EXISTS (SELECT 1 FROM public.workflow_definition_management_units($1,$2) AS units(unit)
                           WHERE public.unit_management_role_for_principal($1,units.unit,$3,$4) IS NOT NULL)",
                        workflow.as_uuid(),
                    ),
                    _ => return Ok(false),
                };
                Ok(sqlx::query_scalar(query)
                    .bind(company.as_uuid())
                    .bind(target_id)
                    .bind(principal)
                    .bind(root_role)
                    .fetch_one(&mut **tx)
                    .await?)
            }
        }
    }
}

fn actor_of(actor: Uuid) -> AppResult<WorkflowActor> {
    WorkflowActor::authenticated(actor)
        .map_err(|_| AppError::NotFound("Managed unit not found".into()))
}

fn not_found() -> AppError {
    AppError::NotFound("Learning scope not found".into())
}

pub(super) async fn effective_desk_mode_on(
    db: &mut PgConnection,
    company: CompanyId,
    channel_id: Uuid,
) -> AppResult<Option<LearningMode>> {
    let raw: Option<String> = sqlx::query_scalar("SELECT public.learning_mode_effective($1, $2)")
        .bind(company.as_uuid())
        .bind(channel_id)
        .fetch_one(db)
        .await?;
    raw.map(|value| {
        LearningMode::parse(&value)
            .ok_or_else(|| AppError::Internal(format!("Invalid effective learning mode '{value}'")))
    })
    .transpose()
}

async fn project_learnings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    records: Vec<Learning>,
    viewer_level: AccessLevel,
) -> AppResult<Vec<LearningView>> {
    let visible_ids: Vec<_> = records
        .iter()
        .filter(|record| record.access_level <= viewer_level)
        .map(|record| record.id.as_uuid())
        .collect();
    let mut sources = rows::load_learning_sources_on(tx, company, actor, &visible_ids).await?;
    Ok(records
        .into_iter()
        .map(|record| {
            let mut view = record.project(viewer_level);
            view.sources = sources.remove(&view.id.as_uuid()).unwrap_or_default();
            view
        })
        .collect())
}

async fn retired_history_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    scope: LearningOwnerScope,
    level: AccessLevel,
    before: Option<LearningHistoryCursor>,
) -> AppResult<LearningHistoryPage> {
    let (rows, remaining, next) =
        rows::retired_learnings_on(tx, company, scope, level, before).await?;
    let items = project_learnings_on(tx, company, actor, rows, level).await?;
    Ok(LearningHistoryPage {
        items,
        remaining,
        next,
    })
}

async fn load_department_desks_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
) -> AppResult<Vec<DeskLearningSummary>> {
    #[derive(sqlx::FromRow)]
    struct DeskRow {
        id: Uuid,
        name: String,
        access_mode: String,
        override_mode: Option<String>,
        effective_mode: String,
        active_count: i64,
    }
    let desk_rows: Vec<DeskRow> = sqlx::query_as(
        "SELECT channel.id, channel.name, channel.access_mode, \
                channel.learning_mode AS override_mode, \
                public.learning_mode_effective(channel.company_id, channel.id) AS effective_mode, \
                COALESCE(counts.active_count, 0) AS active_count \
           FROM channels AS channel \
           LEFT JOIN ( \
               SELECT learning.channel_id, COUNT(*)::bigint AS active_count \
                 FROM learnings AS learning \
                WHERE learning.company_id = $1 \
                  AND learning.scope = 'desk' \
                  AND learning.state = 'active' \
                GROUP BY learning.channel_id \
           ) AS counts ON counts.channel_id = channel.id \
          WHERE channel.company_id = $1 \
            AND channel.department_id = $2 \
            AND channel.kind = 'desk' \
          ORDER BY lower(channel.name) ASC, channel.id ASC",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    desk_rows
        .into_iter()
        .map(|row| {
            let override_mode = row
                .override_mode
                .as_deref()
                .map(|v| {
                    LearningMode::parse(v)
                        .ok_or_else(|| AppError::Internal(format!("Invalid desk mode '{v}'")))
                })
                .transpose()?;
            let effective_mode = LearningMode::parse(&row.effective_mode).ok_or_else(|| {
                AppError::Internal(format!("Invalid effective mode '{}'", row.effective_mode))
            })?;
            Ok(DeskLearningSummary {
                channel_id: row.id,
                name: row.name,
                is_public: row.access_mode == "public",
                override_mode,
                effective_mode,
                active_count: usize::try_from(row.active_count).unwrap_or(0),
            })
        })
        .collect()
}

#[async_trait]
impl LearningPersistence for PostgresPersistence {
    async fn department_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
    ) -> AppResult<DepartmentLearningOverview> {
        let wf_actor = actor_of(actor)?;
        let mut tx = self.pool().begin().await?;
        let level = management::authorize_target_read_on(
            &mut tx,
            company,
            wf_actor,
            ManagementTarget::Unit(department),
        )
        .await?;
        let settings = rows::department_settings_on(&mut tx, company, department)
            .await?
            .ok_or_else(not_found)?;
        let scope = LearningOwnerScope::Department(department);
        let records = rows::active_learnings_on(&mut tx, company, scope).await?;
        let desks = load_department_desks_on(&mut tx, company, department).await?;
        let analyst_options = pass::list_analyst_options_on(&mut tx, company, department).await?;
        let active =
            project_learnings_on(&mut tx, company, wf_actor, records, level.access_level).await?;
        let retired =
            retired_history_on(&mut tx, company, wf_actor, scope, level.access_level, None).await?;
        tx.rollback().await?;
        Ok(DepartmentLearningOverview {
            settings,
            active,
            retired,
            desks,
            analyst_options,
        })
    }

    async fn desk_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        channel_id: Uuid,
    ) -> AppResult<DeskLearningOverview> {
        let wf_actor = actor_of(actor)?;
        let mut tx = self.pool().begin().await?;
        let settings = rows::desk_settings_on(&mut tx, company, channel_id)
            .await?
            .ok_or_else(not_found)?;
        let level = management::authorize_target_read_on(
            &mut tx,
            company,
            wf_actor,
            ManagementTarget::Unit(settings.department_id),
        )
        .await?;
        let scope = LearningOwnerScope::Desk(channel_id);
        let records = rows::active_learnings_on(&mut tx, company, scope).await?;
        let active =
            project_learnings_on(&mut tx, company, wf_actor, records, level.access_level).await?;
        let retired =
            retired_history_on(&mut tx, company, wf_actor, scope, level.access_level, None).await?;
        tx.rollback().await?;
        Ok(DeskLearningOverview {
            settings,
            active,
            retired,
        })
    }

    async fn workflow_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
    ) -> AppResult<WorkflowLearningOverview> {
        let wf_actor = actor_of(actor)?;
        let mut tx = self.pool().begin().await?;
        let level = management::authorize_target_read_on(
            &mut tx,
            company,
            wf_actor,
            ManagementTarget::Definition(workflow),
        )
        .await?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM workflow_definitions WHERE company_id = $1 AND id = $2)",
        )
        .bind(company.as_uuid())
        .bind(workflow.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        if !exists {
            return Err(not_found());
        }
        let scope = LearningOwnerScope::Workflow(workflow);
        let records = rows::active_learnings_on(&mut tx, company, scope).await?;
        let active =
            project_learnings_on(&mut tx, company, wf_actor, records, level.access_level).await?;
        let retired =
            retired_history_on(&mut tx, company, wf_actor, scope, level.access_level, None).await?;
        tx.rollback().await?;
        Ok(WorkflowLearningOverview {
            workflow_id: workflow,
            active,
            retired,
        })
    }

    async fn retired_history(
        &self,
        actor: Uuid,
        company: CompanyId,
        scope: LearningOwnerScope,
        before: Option<LearningHistoryCursor>,
    ) -> AppResult<LearningHistoryPage> {
        let actor = actor_of(actor)?;
        let mut tx = self.pool().begin().await?;
        let target = match scope {
            LearningOwnerScope::Department(id) => ManagementTarget::Unit(id),
            LearningOwnerScope::Desk(id) => {
                let settings = rows::desk_settings_on(&mut tx, company, id)
                    .await?
                    .ok_or_else(not_found)?;
                ManagementTarget::Unit(settings.department_id)
            }
            LearningOwnerScope::Workflow(id) => ManagementTarget::Definition(id),
        };
        let level = management::authorize_target_read_on(&mut tx, company, actor, target).await?;
        let result =
            retired_history_on(&mut tx, company, actor, scope, level.access_level, before).await?;
        tx.rollback().await?;
        Ok(result)
    }

    async fn effective_desk_mode(
        &self,
        company: CompanyId,
        channel_id: Uuid,
    ) -> AppResult<Option<LearningMode>> {
        let mut conn = self.pool().acquire().await?;
        effective_desk_mode_on(&mut conn, company, channel_id).await
    }

    async fn add_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        input: AddLearning,
        command_key: crate::application::workflow::IdempotencyKey,
    ) -> AppResult<LearningView> {
        writes::add_manual(self, actor_of(actor)?, company, input, command_key).await
    }

    async fn supersede_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        expected_owner: Option<crate::application::learning::LearningOwnerScope>,
        input: SupersedeLearning,
    ) -> AppResult<LearningView> {
        writes::supersede_manual(
            self,
            actor_of(actor)?,
            company,
            learning_id,
            expected_owner,
            input,
        )
        .await
    }

    async fn retire_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        expected_owner: Option<crate::application::learning::LearningOwnerScope>,
    ) -> AppResult<LearningView> {
        writes::retire_manual(self, actor_of(actor)?, company, learning_id, expected_owner).await
    }

    async fn set_department_mode(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
        input: SetDepartmentMode,
    ) -> AppResult<DepartmentLearningSettings> {
        writes::set_department_mode(self, actor_of(actor)?, company, department, input).await
    }

    async fn set_desk_mode(
        &self,
        actor: Uuid,
        company: CompanyId,
        channel_id: Uuid,
        input: SetDeskMode,
    ) -> AppResult<DeskLearningSettings> {
        writes::set_desk_mode(self, actor_of(actor)?, company, channel_id, input).await
    }

    async fn configure_pass(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
        input: ConfigureLearningPass,
    ) -> AppResult<DepartmentLearningSettings> {
        pass::configure_pass(self, actor_of(actor)?, company, department, input).await
    }

    async fn fold_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        input: crate::entities::learning::FoldLearningsInput,
    ) -> AppResult<crate::entities::learning::FoldResult> {
        fold::fold_manual(self, actor_of(actor)?, company, input).await
    }

    async fn learning_recent_use(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        limit: i64,
    ) -> AppResult<crate::entities::learning::PracticeRecentUse> {
        run_practices::learning_recent_use(self, actor, company, learning_id, limit).await
    }

    async fn skill_revision_recent_use(
        &self,
        actor: Uuid,
        company: CompanyId,
        skill_id: Uuid,
        revision_ids: &[Uuid],
    ) -> AppResult<std::collections::BTreeMap<Uuid, crate::entities::learning::PracticeRecentUse>>
    {
        run_practices::skill_revision_recent_use(self, actor, company, skill_id, revision_ids).await
    }

    async fn move_orphan_step_practices(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
        from_step: &str,
        to_step: &str,
    ) -> AppResult<usize> {
        fold::move_orphan_step_practices(
            self,
            actor_of(actor)?,
            company,
            workflow,
            from_step,
            to_step,
        )
        .await
    }

    async fn retire_orphan_step_practices(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
        from_step: &str,
    ) -> AppResult<usize> {
        fold::retire_orphan_step_practices(self, actor_of(actor)?, company, workflow, from_step)
            .await
    }
}

#[cfg(test)]
mod tests;
