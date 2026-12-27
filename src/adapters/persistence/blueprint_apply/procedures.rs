//! Carried procedure steps (plan 10 p04 B2, gate `10B-P04-D1` D1.4): a draft saved, compiled and
//! published through the definition owners the editor uses; the version is what a `procedure`
//! binding of the same document binds.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context};
use crate::adapters::persistence::workflow::provisioning::{
    CarriedWrite, ProcedureWrite, publish_procedure_on,
};
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::operation::{ProcedureChanges, ProcedureContent, UnitRef};

pub(super) async fn create(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    unit: &UnitRef,
    id: Uuid,
    content: &ProcedureContent,
) -> AppResult<()> {
    let managing = bound.unit(unit)?;
    let refused_kinds = if context.setup.is_some() {
        crate::application::workflow::lifecycle::RefusedStepKinds::sandbox_setup(
            context.templates.refused_kinds(),
        )
    } else if matches!(
        context.command.origin,
        crate::application::ports::blueprint::ApplyOrigin::Agent(_)
    ) {
        crate::application::workflow::lifecycle::RefusedStepKinds::for_agent(
            context.templates.refused_kinds(),
        )
    } else {
        crate::application::workflow::lifecycle::RefusedStepKinds::deployment(
            context.templates.refused_kinds(),
        )
    };
    let carried = CarriedWrite {
        company: context.company(),
        actor: context.actor(),
        id,
        content,
        write: ProcedureWrite::Create { managing },
        refused_kinds,
        created: &bound.agents,
    };
    let version = match context.setup {
        Some(setup) => {
            crate::adapters::persistence::workflow::provisioning::publish_setup_procedure_on(
                tx,
                carried,
                setup.authority,
            )
            .await?
        }
        None => publish_procedure_on(tx, carried).await?,
    };
    if context.setup.is_some() && has_local_memory(&content.source)? {
        super::sandbox_setup::assets::protect(tx, context.company(), "workflow", id).await?;
    }
    bound.procedures.insert(id, version);
    Ok(())
}

pub(in crate::adapters::persistence::blueprint_apply) fn has_local_memory(
    source: &str,
) -> AppResult<bool> {
    use crate::{
        adapters::workflow_source::WorkflowSourceDecoder,
        application::workflow::compiler::{SourceDecoder, parse_workflow},
        domain::workflow::VersionId,
    };
    let decoded = WorkflowSourceDecoder
        .decode(source)
        .map_err(|error| AppError::BadRequest(error.message.to_string()))?;
    let parsed = parse_workflow(&decoded, VersionId::new(Uuid::nil()))
        .map_err(|error| AppError::BadRequest(error.message.to_string()))?;
    Ok(parsed
        .definition
        .steps
        .values()
        .any(|step| matches!(step.step_type.as_str(), "memory.load" | "memory.save")))
}

/// The next revision of `id`, from the revision the plan read, with the stated content.
pub(super) async fn update(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    id: Uuid,
    revision: u64,
    changes: &ProcedureChanges,
) -> AppResult<()> {
    let live = context
        .inputs
        .procedures
        .iter()
        .find(|procedure| procedure.id == id)
        .and_then(|procedure| procedure.published.as_ref())
        .ok_or_else(|| AppError::Internal("an updated procedure was not read".into()))?;
    let content = ProcedureContent {
        title: changes
            .title
            .as_ref()
            .map_or_else(|| live.title.clone(), |change| change.to.clone()),
        description: changes
            .description
            .as_ref()
            .map_or_else(|| live.description.clone(), |change| change.to.clone()),
        source: changes
            .source
            .as_ref()
            .map_or_else(|| live.source.clone(), |change| change.to.clone()),
        operations: changes.operations.as_ref().map_or_else(
            || live.operations.clone().unwrap_or_default(),
            |change| change.to.clone().unwrap_or_default(),
        ),
    };
    let refused_kinds = if matches!(
        context.command.origin,
        crate::application::ports::blueprint::ApplyOrigin::Agent(_)
    ) {
        crate::application::workflow::lifecycle::RefusedStepKinds::for_agent(
            context.templates.refused_kinds(),
        )
    } else {
        crate::application::workflow::lifecycle::RefusedStepKinds::deployment(
            context.templates.refused_kinds(),
        )
    };
    let version = publish_procedure_on(
        tx,
        CarriedWrite {
            company: context.company(),
            actor: context.actor(),
            id,
            content: &content,
            write: ProcedureWrite::Update { revision },
            refused_kinds,
            created: &bound.agents,
        },
    )
    .await?;
    bound.procedures.insert(id, version);
    Ok(())
}
