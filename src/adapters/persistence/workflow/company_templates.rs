//! Storage for a company's own workflow templates (plan company-workflow-templates).
//!
//! Every write opens the management transaction (the actor's account, then the company row
//! through its authority recheck) and only then reads and decides, so template writes and
//! company-template copies in one company run one after another: the 64-template count, the
//! revision comparisons and the create replay all see the previous writer's commit.
use super::authority::authorize_company_admin;
use super::*;
use crate::application::ports::administration::ManagementTarget;
use chrono::{DateTime, Utc};

const SUMMARY_COLUMNS: &str = "template.id, template.revision, template.title, \
    template.description, template.source_version_id, version.workflow_id AS source_workflow_id, \
    version.title AS source_title, version.draft_revision AS source_draft_revision, \
    template.created_at, template.updated_at";
/// The source version may be gone (an agent-owned workflow is deleted with its agent); the
/// template is still listed (D2).
const SUMMARY_FROM: &str = "FROM workflow_templates AS template \
    LEFT JOIN workflow_versions AS version ON version.company_id = template.company_id \
      AND version.id = template.source_version_id";

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Uuid,
    revision: i64,
    title: String,
    description: String,
    source_version_id: Uuid,
    source_workflow_id: Option<Uuid>,
    source_title: Option<String>,
    source_draft_revision: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}
impl SummaryRow {
    fn restore(self) -> AppResult<CompanyTemplateSummary> {
        Ok(CompanyTemplateSummary {
            id: CompanyTemplateId::new(self.id),
            revision: TemplateRevision::new(u64::try_from(self.revision).map_err(|_| invalid())?)
                .ok_or_else(invalid)?,
            title: self.title,
            description: self.description,
            source_version: VersionId::new(self.source_version_id),
            saved_from: match (
                self.source_workflow_id,
                self.source_title,
                self.source_draft_revision,
            ) {
                (Some(workflow), Some(title), Some(draft_revision)) => Some(SavedFrom {
                    workflow: WorkflowId::new(workflow),
                    title,
                    draft_revision: u64::try_from(draft_revision).map_err(|_| invalid())?,
                }),
                (None, None, None) => None,
                _ => return Err(invalid()),
            },
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct TemplateRow {
    #[sqlx(flatten)]
    summary: SummaryRow,
    source: String,
}

#[derive(sqlx::FromRow)]
struct PublishedVersionContentRow {
    workflow_id: Uuid,
    title: String,
    description: String,
    source: String,
}

async fn read_on(
    db: &mut PgConnection,
    company: CompanyId,
    template: CompanyTemplateId,
) -> AppResult<Option<CompanyTemplate>> {
    sqlx::query_as::<_, TemplateRow>(&format!(
        "SELECT {SUMMARY_COLUMNS}, template.source {SUMMARY_FROM} \
         WHERE template.company_id = $1 AND template.id = $2"
    ))
    .bind(company.as_uuid())
    .bind(template.as_uuid())
    .fetch_optional(db)
    .await?
    .map(|row| {
        Ok(CompanyTemplate {
            summary: row.summary.restore()?,
            source: row.source,
        })
    })
    .transpose()
}

/// What a write at an expected revision that matched no row means: the template is at another
/// revision (conflict), or it is gone (not found).
async fn unmatched_on(
    db: &mut PgConnection,
    company: CompanyId,
    template: CompanyTemplateId,
) -> AppResult<AppError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_templates WHERE company_id = $1 AND id = $2)",
    )
    .bind(company.as_uuid())
    .bind(template.as_uuid())
    .fetch_one(db)
    .await?;
    Ok(if exists {
        stale_company_template()
    } else {
        missing_company_template()
    })
}

#[async_trait]
impl CompanyTemplates for PostgresPersistence {
    async fn list_company_templates(
        &self,
        company: CompanyId,
    ) -> AppResult<Vec<CompanyTemplateSummary>> {
        sqlx::query_as::<_, SummaryRow>(&format!(
            "SELECT {SUMMARY_COLUMNS} {SUMMARY_FROM} WHERE template.company_id = $1 \
             ORDER BY template.title, template.id LIMIT $2"
        ))
        .bind(company.as_uuid())
        .bind(MAX_COMPANY_TEMPLATES as i64)
        .fetch_all(self.pool())
        .await?
        .into_iter()
        .map(SummaryRow::restore)
        .collect()
    }

    async fn company_template(
        &self,
        company: CompanyId,
        template: CompanyTemplateId,
    ) -> AppResult<Option<CompanyTemplate>> {
        read_on(&mut *self.pool().acquire().await?, company, template).await
    }

    async fn published_version_content(
        &self,
        company: CompanyId,
        version: VersionId,
    ) -> AppResult<Option<PublishedVersionContent>> {
        // A native MCP broker's workflow is private to the broker, every version of it (D3).
        Ok(sqlx::query_as::<_, PublishedVersionContentRow>(
            "SELECT version.workflow_id, version.title, version.description, version.source \
             FROM workflow_versions AS version \
             WHERE version.company_id = $1 AND version.id = $2 \
               AND NOT EXISTS (SELECT 1 FROM native_mcp_brokers AS broker \
                   WHERE broker.company_id = version.company_id \
                     AND (broker.workflow_id = version.workflow_id OR broker.version_id = version.id))",
        )
        .bind(company.as_uuid())
        .bind(version.as_uuid())
        .fetch_optional(self.pool())
        .await?
        .map(|row| PublishedVersionContent {
            workflow: WorkflowId::new(row.workflow_id),
            title: row.title,
            description: row.description,
            source: row.source,
        }))
    }

    async fn keyed_copy_draft(
        &self,
        company: CompanyId,
        workflow: WorkflowId,
    ) -> AppResult<Option<CompanyWorkflowDraft>> {
        Ok(
            super::definitions::read_draft(&mut *self.pool().acquire().await?, company, workflow)
                .await?
                .map(|state| state.draft),
        )
    }

    async fn insert_company_template(
        &self,
        save: PreparedTemplateSave,
    ) -> AppResult<SavedCompanyTemplate> {
        let mut tx = management::begin(self, save.company, save.actor).await?;
        authorize_company_admin(&mut tx, save.company, save.actor).await?;
        management::authorize_target_on(
            &mut tx,
            save.company,
            save.actor,
            ManagementTarget::Definition(save.source_workflow),
        )
        .await?;
        let saved_from: Option<Uuid> = sqlx::query_scalar(
            "SELECT created_from_version_id FROM workflow_templates \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(save.company.as_uuid())
        .bind(save.template.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        let created = match saved_from {
            // A retry of the key (D6), before the count so a retry at the limit still answers.
            Some(version) if version == save.version.as_uuid() => false,
            Some(_) => {
                return Err(AppError::Conflict(
                    "This key already saved a template from another version; use a new key".into(),
                ));
            }
            None => {
                let count: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM workflow_templates WHERE company_id = $1",
                )
                .bind(save.company.as_uuid())
                .fetch_one(&mut *tx)
                .await?;
                if count >= MAX_COMPANY_TEMPLATES as i64 {
                    return Err(company_template_limit());
                }
                sqlx::query(
                    "INSERT INTO workflow_templates (company_id, id, revision, title, \
                     description, source, created_from_version_id, source_version_id, \
                     created_by, updated_by) VALUES ($1, $2, 1, $3, $4, $5, $6, $6, $7, $7)",
                )
                .bind(save.company.as_uuid())
                .bind(save.template.as_uuid())
                .bind(&save.title)
                .bind(&save.description)
                .bind(&save.source)
                .bind(save.version.as_uuid())
                .bind(save.actor.user_id())
                .execute(&mut *tx)
                .await
                .map_err(write_error)?;
                true
            }
        };
        let template = read_on(&mut tx, save.company, save.template)
            .await?
            .ok_or_else(invalid)?;
        tx.commit().await?;
        Ok(SavedCompanyTemplate { template, created })
    }

    async fn update_company_template(
        &self,
        update: PreparedTemplateUpdate,
    ) -> AppResult<CompanyTemplate> {
        let mut tx = management::begin(self, update.company, update.actor).await?;
        authorize_company_admin(&mut tx, update.company, update.actor).await?;
        if let Some(source) = &update.source {
            management::authorize_target_on(
                &mut tx,
                update.company,
                update.actor,
                ManagementTarget::Definition(source.workflow),
            )
            .await?;
        }
        let updated = sqlx::query(
            "UPDATE workflow_templates SET revision = revision + 1, title = $4, \
             description = $5, source = COALESCE($6, source), \
             source_version_id = COALESCE($7, source_version_id), updated_by = $8, \
             updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 AND revision = $3",
        )
        .bind(update.company.as_uuid())
        .bind(update.template.as_uuid())
        .bind(revision(update.expected.get())?)
        .bind(&update.title)
        .bind(&update.description)
        .bind(update.source.as_ref().map(|source| source.source.as_str()))
        .bind(
            update
                .source
                .as_ref()
                .map(|source| source.version.as_uuid()),
        )
        .bind(update.actor.user_id())
        .execute(&mut *tx)
        .await
        .map_err(write_error)?
        .rows_affected();
        if updated != 1 {
            return Err(unmatched_on(&mut tx, update.company, update.template).await?);
        }
        let template = read_on(&mut tx, update.company, update.template)
            .await?
            .ok_or_else(invalid)?;
        tx.commit().await?;
        Ok(template)
    }

    async fn delete_company_template(&self, delete: PreparedTemplateDelete) -> AppResult<()> {
        let mut tx = management::begin(self, delete.company, delete.actor).await?;
        authorize_company_admin(&mut tx, delete.company, delete.actor).await?;
        let deleted = sqlx::query(
            "DELETE FROM workflow_templates WHERE company_id = $1 AND id = $2 AND revision = $3",
        )
        .bind(delete.company.as_uuid())
        .bind(delete.template.as_uuid())
        .bind(revision(delete.expected.get())?)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if deleted != 1 {
            return Err(unmatched_on(&mut tx, delete.company, delete.template).await?);
        }
        tx.commit().await?;
        Ok(())
    }

    async fn insert_company_template_copy(
        &self,
        copy: PreparedCompanyTemplateCopy,
    ) -> AppResult<()> {
        let draft = &copy.draft;
        let company = draft.company();
        let mut tx = management::begin(self, company, copy.actor).await?;
        management::authorize_target_on(
            &mut tx,
            company,
            copy.actor,
            ManagementTarget::DefinitionCreation(draft.workflow()),
        )
        .await?;
        // A draft already at the key is a retry's, settled by the service's replay check: tell it
        // so before the template read, which a delete since the first copy would turn into a
        // not-found (CWT-B1-F8).
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_definitions WHERE company_id = $1 AND id = $2)",
        )
        .bind(company.as_uuid())
        .bind(draft.workflow().as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        if taken {
            return Err(AppError::Conflict(
                "A workflow draft already has this identity".into(),
            ));
        }
        let current: Option<(i64, DateTime<Utc>)> = sqlx::query_as(
            "SELECT revision, created_at FROM workflow_templates WHERE company_id = $1 AND id = $2",
        )
        .bind(company.as_uuid())
        .bind(copy.origin.template().as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((stored, created_at)) = current else {
            return Err(missing_company_template());
        };
        // The exact row the service read: its revision, and its incarnation under this key.
        if stored != revision(copy.origin.revision().get())?
            || created_at != copy.template_created_at
        {
            return Err(stale_company_template());
        }
        let department = crate::adapters::persistence::administration::creating_department_on(
            &mut tx,
            copy.actor.user_id(),
            company,
        )
        .await?;
        super::definitions::insert_copy_on(&mut tx, draft, copy.actor, department).await?;
        tx.commit().await?;
        Ok(())
    }
}
