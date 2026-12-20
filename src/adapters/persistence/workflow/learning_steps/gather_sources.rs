//! Discover the workflow sources needed for the managed gather projection.
use std::collections::BTreeSet;

use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{extract_step_metadata, gather::select_steps_on};
use crate::{
    adapters::persistence::workflow::source_metadata::WorkflowSources,
    application::workflow::learning_steps::LearningStepError,
    domain::{
        entities::department::DepartmentId,
        workflow::{CompanyId, RunId},
    },
};

pub(super) async fn prefetch_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
    department: DepartmentId,
) -> Result<WorkflowSources, LearningStepError> {
    let signalled: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT workflow_id FROM learning_signals
          WHERE company_id = $1 AND department_id = $2
            AND state IN ('pending', 'claimed') AND step_key IS NOT NULL AND workflow_id IS NOT NULL",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    let mut optional = BTreeSet::new();
    select_steps_on(tx, company, run, department, &mut optional).await?;
    // The selected signal steps take priority. They can displace an optional
    // step but never promote one outside the same prefetch order.
    let workflows: BTreeSet<_> = signalled
        .into_iter()
        .chain(optional.into_iter().map(|(workflow, _)| workflow))
        .collect();
    Ok(WorkflowSources::load_on(tx, company, &workflows.into_iter().collect::<Vec<_>>()).await?)
}

pub(super) fn project(sources: &WorkflowSources, steps: &BTreeSet<(Uuid, String)>) -> Vec<Value> {
    steps
        .iter()
        .filter_map(|(workflow, step)| {
            let (step_type, labels) = extract_step_metadata(sources.steps(*workflow)?.get(step)?)?;
            Some(json!({
                "workflow_id": workflow,
                "step_key": step,
                "step_type": step_type,
                "labels": labels,
            }))
        })
        .collect()
}
