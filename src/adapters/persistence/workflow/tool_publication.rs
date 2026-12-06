//! Production publication capture: trusted step built-ins plus the
//! HTTP operations and MCP tools the publisher selected, merged into one dependency set. Agent
//! and child captures nest around it (`ChildPublicationDirectory` outermost, WF-C001 r2).
use super::http::{HttpPublicationDirectory, HttpPublicationSelection};
use super::mcp::{McpPublicationDirectory, McpPublicationSelection};
use super::*;
use crate::application::workflow::lifecycle::{PublicationDependencies, PublicationDirectory};
use crate::application::workflow::templates::CompanyWorkflowDraft;

pub struct ToolPublicationDirectory {
    pub persistence: PostgresPersistence,
    pub http: Vec<HttpPublicationSelection>,
    pub mcp: Vec<McpPublicationSelection>,
}

#[async_trait]
impl PublicationDirectory for ToolPublicationDirectory {
    async fn capture(
        &self,
        actor: WorkflowActor,
        draft: &CompanyWorkflowDraft,
    ) -> AppResult<PublicationDependencies> {
        let builtins = step_builtins::StepBuiltinPublicationDirectory {
            persistence: self.persistence.clone(),
        }
        .capture(actor, draft)
        .await?;
        let http = HttpPublicationDirectory {
            persistence: self.persistence.clone(),
            selections: self.http.clone(),
        }
        .capture(actor, draft)
        .await?;
        let mcp = McpPublicationDirectory {
            persistence: self.persistence.clone(),
            selections: self.mcp.clone(),
        }
        .capture(actor, draft)
        .await?;
        let mut snapshots = builtins.snapshots;
        let mut selections =
            crate::application::workflow::lifecycle::PublicationSelections::default();
        for captured in [http, mcp] {
            snapshots.tools.extend(captured.snapshots.tools);
            selections.extend(captured.selections);
        }
        Ok(PublicationDependencies {
            snapshots,
            children: Vec::new(),
            selections,
        })
    }
}
