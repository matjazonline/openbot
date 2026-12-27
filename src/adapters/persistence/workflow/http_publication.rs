use super::*;
use crate::adapters::persistence::unit_resources::DefinitionReachTarget;
use crate::application::workflow::lifecycle::{
    PublicationDependencies, PublicationDirectory, PublicationSelections, PublishedHttpSelection,
};
use crate::application::workflow::templates::CompanyWorkflowDraft;
use crate::domain::workflow::ResourceName;

/// Explicit authoring selections; only live persisted registrations can supply facts.
/// Names and slot aliases here are requests, never policies or credentials.
pub struct HttpPublicationDirectory {
    pub persistence: PostgresPersistence,
    pub selections: Vec<HttpPublicationSelection>,
}
#[derive(Clone)]
pub struct HttpPublicationSelection {
    pub connection: Uuid,
    pub slot: Option<ResourceName>,
    pub operation: TypeName,
}
#[async_trait]
impl PublicationDirectory for HttpPublicationDirectory {
    async fn capture(
        &self,
        actor: WorkflowActor,
        draft: &CompanyWorkflowDraft,
    ) -> AppResult<PublicationDependencies> {
        let mut tx = management::begin(&self.persistence, draft.company(), actor).await?;
        management::authorize_publication_on(&mut tx, draft.company(), actor, draft.workflow())
            .await?;
        let reach = crate::application::workflow::reads::PublicationReach {
            workflow: draft.workflow(),
            author: actor.user_id(),
        };
        let (tools, http_selections) = capture_on(
            &mut tx,
            draft.company(),
            DefinitionReachTarget::Workflow(reach),
            draft.source(),
            &self.selections,
            CaptureLockMode::ForShare,
        )
        .await?;
        tx.commit().await?;
        Ok(PublicationDependencies {
            snapshots: publication::DependencySnapshots {
                tools,
                ..Default::default()
            },
            children: vec![],
            selections: PublicationSelections {
                http: http_selections,
                mcp: vec![],
            },
        })
    }
}

pub(in crate::adapters::persistence::workflow) async fn capture_on(
    db: &mut PgConnection,
    company: CompanyId,
    target: DefinitionReachTarget,
    source: &str,
    selections: &[HttpPublicationSelection],
    locks: CaptureLockMode,
) -> AppResult<(Vec<publication::ToolSnapshot>, Vec<PublishedHttpSelection>)> {
    if selections.len() > 256 {
        return Err(invalid());
    }
    let mut tools = Vec::with_capacity(selections.len());
    let mut published = Vec::with_capacity(selections.len());
    for selection in selections {
        let connection = connection_for_capture_on(db, company, selection.connection, locks)
            .await?
            .ok_or_else(missing)?;
        if !connection.enabled
            || (connection.uses_owned_bearer()
                && !connection.secret_set
                && !super::super::sandbox_run::is_sandbox_on(db, company).await?)
        {
            return Err(missing());
        }
        crate::adapters::persistence::unit_resources::check_definition_reach_on(
            db,
            company,
            target,
            crate::application::ports::unit_resources::UnitResourceKind::HttpConnection,
            connection.id,
            Some(connection.unit_id),
            format!(
                "{} for operation {}{}",
                connection.origin.as_str(),
                selection.operation,
                super::super::resources::steps_using(
                    source,
                    selection.slot.as_ref().map(|slot| slot.as_str()),
                    selection.operation.as_str(),
                )
            ),
        )
        .await?;
        let snapshot: Value = sqlx::query_scalar("SELECT snapshot FROM workflow_http_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3")
                .bind(company.as_uuid()).bind(connection.id).bind(selection.operation.as_str()).fetch_optional(&mut *db).await?.ok_or_else(missing)?;
        let mut tool: publication::ToolSnapshot =
            serde_json::from_value(snapshot).map_err(|_| invalid())?;
        HttpOperation {
            tool: tool.clone(),
            approval_required: false,
        }
        .validate(company)?;
        tool.contract.connection = selection.slot.clone();
        tools.push(tool);
        published.push(PublishedHttpSelection {
            slot: selection.slot.clone(),
            connection_id: connection.id,
            operation_name: selection.operation.clone(),
        });
    }
    Ok((tools, published))
}
