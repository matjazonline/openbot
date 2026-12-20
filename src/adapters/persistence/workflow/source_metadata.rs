//! Preparsed workflow sources with the identities needed to validate a fenced write.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    adapters::persistence::skill::revisions::model_only_step_keys_in_source,
    app_error::AppResult,
    application::workflow::authoring::{
        ModelStepDescriptor, model_step_descriptors, validate_step_learning,
    },
    domain::workflow::CompanyId,
};

#[derive(Default)]
pub(in crate::adapters::persistence) struct WorkflowSources(BTreeMap<Uuid, SourceMetadata>);

#[derive(sqlx::FromRow, PartialEq, Eq)]
struct Identity {
    workflow_id: Uuid,
    revision: i64,
    versions: Vec<Uuid>,
}

struct SourceMetadata {
    identity: Identity,
    steps: Value,
    model_steps: BTreeMap<String, ModelStepDescriptor>,
    model_only: BTreeSet<String>,
}

#[derive(sqlx::FromRow)]
struct SourceRow {
    #[sqlx(flatten)]
    identity: Identity,
    draft: String,
    sources: Vec<String>,
}

impl WorkflowSources {
    pub(in crate::adapters::persistence) async fn load_on(
        db: &mut PgConnection,
        company: CompanyId,
        workflows: &[Uuid],
    ) -> AppResult<Self> {
        if workflows.is_empty() {
            return Ok(Self::default());
        }
        let rows: Vec<SourceRow> = sqlx::query_as(
            "SELECT definition.id AS workflow_id, definition.revision, definition.source AS draft,
                   COALESCE(history.versions, ARRAY[]::uuid[]) AS versions,
                   COALESCE(history.sources, ARRAY[]::text[]) AS sources
              FROM workflow_definitions AS definition
              LEFT JOIN LATERAL (
                  SELECT array_agg(version.id ORDER BY version.draft_revision DESC, version.created_at DESC, version.id DESC) AS versions,
                         array_agg(version.source ORDER BY version.draft_revision DESC, version.created_at DESC, version.id DESC) AS sources
                    FROM workflow_versions AS version WHERE version.company_id = $1 AND version.workflow_id = definition.id
              ) AS history ON true WHERE definition.company_id = $1 AND definition.id = ANY($2)",
        ).bind(company.as_uuid()).bind(workflows).fetch_all(db).await?;
        Ok(Self(
            rows.into_iter()
                .map(|row| {
                    let recent = row.sources.first().unwrap_or(&row.draft);
                    let steps = serde_yaml::from_str::<Value>(recent)
                        .ok()
                        .and_then(|mut source| source.get_mut("steps").map(std::mem::take))
                        .unwrap_or_default();
                    let model_only = row
                        .sources
                        .iter()
                        .chain([&row.draft])
                        .flat_map(|source| model_only_step_keys_in_source(source))
                        .collect();
                    (
                        row.identity.workflow_id,
                        SourceMetadata {
                            identity: row.identity,
                            model_steps: model_step_descriptors(&steps),
                            steps,
                            model_only,
                        },
                    )
                })
                .collect(),
        ))
    }

    pub(in crate::adapters::persistence) async fn is_current_on(
        &self,
        db: &mut PgConnection,
        company: CompanyId,
        workflows: &[Uuid],
    ) -> AppResult<bool> {
        if workflows.is_empty() {
            return Ok(true);
        }
        let current: Vec<Identity> = sqlx::query_as(
            "SELECT definition.id AS workflow_id, definition.revision, ARRAY(
                 SELECT version.id FROM workflow_versions AS version
                  WHERE version.company_id = $1 AND version.workflow_id = definition.id
                  ORDER BY version.draft_revision DESC, version.created_at DESC, version.id DESC
             ) AS versions
               FROM workflow_definitions AS definition WHERE definition.company_id = $1 AND definition.id = ANY($2)",
        ).bind(company.as_uuid()).bind(workflows).fetch_all(db).await?;
        Ok(current.iter().all(|id| {
            self.0
                .get(&id.workflow_id)
                .is_some_and(|snapshot| &snapshot.identity == id)
        }) && current.len()
            == workflows
                .iter()
                .filter(|id| self.0.contains_key(id))
                .count())
    }

    pub(in crate::adapters::persistence) fn latest_model_steps(
        &self,
        workflow: Uuid,
    ) -> Option<&BTreeMap<String, ModelStepDescriptor>> {
        Some(&self.0.get(&workflow)?.model_steps)
    }

    pub(in crate::adapters::persistence) fn latest_published_model_steps(
        &self,
        workflow: Uuid,
    ) -> Option<&BTreeMap<String, ModelStepDescriptor>> {
        let metadata = self.0.get(&workflow)?;
        (!metadata.identity.versions.is_empty()).then_some(&metadata.model_steps)
    }

    pub(in crate::adapters::persistence) fn validate_learning(
        &self,
        workflow: Uuid,
        step: &str,
        label: Option<&str>,
    ) -> AppResult<()> {
        let labels = self
            .latest_model_steps(workflow)
            .and_then(|steps| steps.get(step))
            .map(|descriptor| &descriptor.labels);
        validate_step_learning(step, labels, label)
    }

    pub(super) fn steps(&self, workflow: Uuid) -> Option<&Value> {
        Some(&self.0.get(&workflow)?.steps)
    }

    pub(in crate::adapters::persistence) fn is_model_only(
        &self,
        workflow: Uuid,
        step: &str,
    ) -> bool {
        self.0
            .get(&workflow)
            .is_some_and(|metadata| metadata.model_only.contains(step))
    }
}

#[derive(sqlx::FromRow, PartialEq, Eq)]
struct ActiveBinding {
    id: Uuid,
    configuration_revision: i64,
    version_id: Uuid,
}

async fn active_bindings_on(
    db: &mut PgConnection,
    company: CompanyId,
    workflow: Uuid,
) -> AppResult<Vec<ActiveBinding>> {
    Ok(sqlx::query_as(
        "SELECT binding.id, binding.configuration_revision, config.version_id
           FROM workflow_bindings AS binding
           JOIN workflow_binding_revisions AS config ON config.company_id = binding.company_id
              AND config.binding_id = binding.id AND config.revision = binding.configuration_revision
           JOIN workflow_versions AS version ON version.company_id = config.company_id AND version.id = config.version_id
          WHERE binding.company_id = $1 AND binding.active AND version.workflow_id = $2
          ORDER BY binding.id",
    ).bind(company.as_uuid()).bind(workflow).fetch_all(db).await?)
}

/// Model-only steps still used by active bindings, even after a later publication
/// changes the kind of the same step key.
#[derive(Default)]
pub(in crate::adapters::persistence) struct BoundModelSteps {
    bindings: Vec<ActiveBinding>,
    model_only: BTreeSet<String>,
}

impl BoundModelSteps {
    pub(in crate::adapters::persistence) async fn load_on(
        db: &mut PgConnection,
        company: CompanyId,
        workflow: Uuid,
    ) -> AppResult<Self> {
        let bindings = active_bindings_on(db, company, workflow).await?;
        let versions: BTreeSet<_> = bindings.iter().map(|binding| binding.version_id).collect();
        if versions.is_empty() {
            return Ok(Self::default());
        }
        let sources: Vec<String> = sqlx::query_scalar(
            "SELECT source FROM workflow_versions WHERE company_id = $1 AND id = ANY($2)",
        )
        .bind(company.as_uuid())
        .bind(versions.into_iter().collect::<Vec<_>>())
        .fetch_all(db)
        .await?;
        let model_only = sources
            .iter()
            .flat_map(|source| model_only_step_keys_in_source(source))
            .collect();
        Ok(Self {
            bindings,
            model_only,
        })
    }

    pub(in crate::adapters::persistence) async fn ensure_current_on(
        &self,
        db: &mut PgConnection,
        company: CompanyId,
        workflow: Uuid,
    ) -> AppResult<()> {
        if self.bindings != active_bindings_on(db, company, workflow).await? {
            return Err(crate::app_error::AppError::Conflict(
                "Workflow bindings changed while preparing the practice move.".into(),
            ));
        }
        Ok(())
    }

    pub(in crate::adapters::persistence) fn is_model_only(&self, step: &str) -> bool {
        self.model_only.contains(step)
    }
}
