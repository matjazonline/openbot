use super::*;
use crate::adapters::persistence::unit_resources::DefinitionReachTarget;
use crate::application::workflow::lifecycle::{
    PublicationDependencies, PublicationDirectory, PublicationSelections, PublishedMcpSelection,
};
use crate::application::workflow::templates::CompanyWorkflowDraft;
use crate::domain::workflow::ResourceName;

/// Explicit authoring selections of approved MCP tools. Only a live approval on a ready
/// connection supplies the snapshot; names and slots here are requests, never policy.
pub struct McpPublicationDirectory {
    pub persistence: PostgresPersistence,
    pub selections: Vec<McpPublicationSelection>,
}
#[derive(Clone)]
pub struct McpPublicationSelection {
    pub connection: Uuid,
    pub slot: ResourceName,
    pub tool: TypeName,
}
#[async_trait]
impl PublicationDirectory for McpPublicationDirectory {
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
        let (tools, mcp_selections) = capture_on(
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
                http: vec![],
                mcp: mcp_selections,
            },
        })
    }
}

pub(in crate::adapters::persistence::workflow) async fn capture_on(
    db: &mut PgConnection,
    company: CompanyId,
    target: DefinitionReachTarget,
    source: &str,
    selections: &[McpPublicationSelection],
    locks: CaptureLockMode,
) -> AppResult<(Vec<publication::ToolSnapshot>, Vec<PublishedMcpSelection>)> {
    if selections.len() > MAX_MCP_OPERATIONS {
        return Err(crate::application::workflow::mcp::invalid());
    }
    // Reject multiple distinct connections selected for the same resource slot.
    let mut slot_connections: std::collections::BTreeMap<&str, Uuid> =
        std::collections::BTreeMap::new();
    for selection in selections {
        if let Some(&prev) = slot_connections.get(selection.slot.as_str()) {
            if prev != selection.connection {
                return Err(crate::application::workflow::mcp::invalid());
            }
        } else {
            slot_connections.insert(selection.slot.as_str(), selection.connection);
        }
    }
    let mut parsed_draft: Option<crate::application::workflow::compiler::ParsedWorkflow> = None;
    let mut tools = Vec::with_capacity(selections.len());
    let mut published = Vec::with_capacity(selections.len());
    for selection in selections {
        let connection = connection_for_capture_on(db, company, selection.connection, locks)
            .await?
            .ok_or_else(missing)?;
        let is_sheets_conn = connection.endpoint.as_str()
            == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT;
        if parsed_draft.is_none()
            && (is_sheets_conn
                || source.contains(super::super::sheets_runtime::GOOGLE_SHEETS_CONTRACT))
        {
            use crate::application::workflow::compiler::{SourceDecoder, parse_workflow};
            let decoded = crate::adapters::workflow_source::WorkflowSourceDecoder
                .decode(source)
                .map_err(|_| crate::application::workflow::mcp::invalid())?;
            parsed_draft = Some(
                parse_workflow(&decoded, VersionId::new(Uuid::nil()))
                    .map_err(|_| crate::application::workflow::mcp::invalid())?,
            );
        }
        let sheets_resource = parsed_draft.as_ref().and_then(|parsed| {
            parsed.definition.resources.iter().find(|res| {
                res.slot == selection.slot
                    && res.kind.as_str() == "mcp"
                    && res.contract.as_ref().map(|c| c.as_str())
                        == Some(super::super::sheets_runtime::GOOGLE_SHEETS_CONTRACT)
            })
        });
        if is_sheets_conn != sheets_resource.is_some() {
            return Err(missing());
        }
        if let Some(resource) = sheets_resource {
            let parsed = parsed_draft.as_ref().expect("parsed above");
            let declared_ids: std::collections::BTreeSet<_> =
                resource.spreadsheets.values().cloned().collect();
            let required_pairs: std::collections::BTreeSet<_> = parsed
                .sheet_targets
                .iter()
                .filter(|t| t.slot == selection.slot && t.tool == selection.tool)
                .map(|t| {
                    Ok(crate::application::integrations::sheets::GoogleSheetGrant {
                        spreadsheet_id: t.spreadsheet_id.clone(),
                        tool: crate::entities::mcp::McpToolName::try_from(
                            t.tool.as_str().to_owned(),
                        )
                        .map_err(|_| missing())?,
                    })
                })
                .collect::<AppResult<_>>()?;
            super::super::sheets_runtime::check_slot_grants_on(
                db,
                company,
                &connection,
                &declared_ids,
                &required_pairs,
                locks,
            )
            .await?;
        }
        if status_on(db, &connection).await?.readiness != ResourceReadiness::Ready {
            return Err(missing());
        }
        crate::adapters::persistence::unit_resources::check_definition_reach_on(
            db,
            company,
            target,
            crate::application::ports::unit_resources::UnitResourceKind::McpConnection,
            connection.id,
            connection.unit_id,
            format!(
                "{} for tool {} (slot {}){}",
                connection.slug,
                selection.tool,
                selection.slot,
                super::super::resources::steps_using(
                    source,
                    Some(selection.slot.as_str()),
                    selection.tool.as_str(),
                )
            ),
        )
        .await?;
        let snapshot: Value = sqlx::query_scalar("SELECT snapshot FROM workflow_mcp_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3")
                .bind(company.as_uuid()).bind(connection.id).bind(selection.tool.as_str()).fetch_optional(&mut *db).await?.ok_or_else(missing)?;
        let mut tool: publication::ToolSnapshot =
            serde_json::from_value(snapshot).map_err(|_| invalid())?;
        let current = policy_for_capture_on(db, &connection, &tool, locks).await?;
        tool = current.tool;
        tool.contract.connection = Some(selection.slot.clone());
        let google_evidence =
            super::google_review::evidence_on(db, &connection, &tool, locks).await?;
        tools.push(tool);
        published.push(PublishedMcpSelection {
            slot: selection.slot.clone(),
            connection_id: connection.id,
            tool_name: selection.tool.clone(),
            google_evidence,
        });
    }
    Ok((tools, published))
}
