//! The key a provider can deduplicate one logical write by (plan `mcp-idempotency-key` D2).
//!
//! The intent key identifies one intent in one run execution and cannot be shared. This key is
//! shared by every attempt at the same write across a rerun lineage: the same step of the same
//! workflow sending the same arguments to the same tool and target, under the same lineage root.
//! A rerun therefore reaches the provider with the key of the first attempt, while a new
//! schedule fire or message starts a new lineage and a new key. An author key on `mcp.call`
//! (D5) replaces all of that with the author's business key, scoped to company, target and tool.
use super::freeze::{MAX_OPERATION_BYTES, canonical, digest};
use super::service::FrozenAction;
use crate::app_error::{AppError, AppResult};
use crate::application::agent::{ActionEffect, ToolCallOrigin};
use crate::domain::workflow::{RunId, StepId, WorkflowId};
use serde_json::json;

const PREFIX: &str = "openbot-write:v1:";
const MAX_STEP_ID: usize = 128;

/// Where the write happens, read from the run and execution that own the action.
pub(crate) struct ProviderKeyScope {
    pub lineage_root: RunId,
    pub workflow: WorkflowId,
    pub step: String,
    pub child_path: Vec<ProviderChildPosition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProviderChildKind {
    Round,
    WorkflowTool,
    ChannelCall,
}

impl ProviderChildKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Round => "round",
            Self::WorkflowTool => "workflow_tool",
            Self::ChannelCall => "channel_call",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        [Self::Round, Self::WorkflowTool, Self::ChannelCall]
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ProviderChildPosition {
    pub parent_workflow: WorkflowId,
    pub parent_step: StepId,
    pub kind: ProviderChildKind,
    pub position: u32,
}

/// Built only by [`provider_key`]; a caller cannot supply its own value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderIdempotencyKey(String);
impl ProviderIdempotencyKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `None` for reads: only an approved write carries a key.
pub(crate) fn provider_key(
    scope: &ProviderKeyScope,
    action: &FrozenAction,
) -> AppResult<Option<ProviderIdempotencyKey>> {
    let request = action.request();
    if request.contract.policy.effect != ActionEffect::Write {
        return Ok(None);
    }
    if scope.step.is_empty() || scope.step.len() > MAX_STEP_ID {
        return Err(AppError::BadRequest("Invalid workflow step".into()));
    }
    if let Some(author) = &request.idempotency {
        // D5: the author's business key, alone with where the write lands.
        let subject = canonical(
            &json!({
                "company": request.scope.company,
                "target": request.target,
                "operation": request.operation_key,
                "author": author.as_str(),
            }),
            MAX_OPERATION_BYTES,
        )?;
        return Ok(Some(ProviderIdempotencyKey(format!(
            "{PREFIX}{}",
            digest(&subject)?.as_str()
        ))));
    }
    // Stable across reruns: no run, execution, attempt, agent revision or policy revision.
    let origin = match request.context.origin {
        ToolCallOrigin::Workflow => json!({"kind":"workflow"}),
        ToolCallOrigin::Agent(origin) => json!({"kind":"agent","agent":origin.agent}),
        ToolCallOrigin::ChannelFinal(_) => json!({"kind":"channel_final"}),
    };
    let mut subject = json!({
        "company": request.scope.company,
        "lineage_root": scope.lineage_root,
        "workflow": scope.workflow,
        "step": scope.step,
        "origin": origin,
        "target": request.target,
        "operation": request.operation_key,
        "arguments": action.argument_digest(),
    });
    if !scope.child_path.is_empty() {
        subject["child_path"] = json!(scope.child_path);
    }
    let subject = canonical(&subject, MAX_OPERATION_BYTES)?;
    Ok(Some(ProviderIdempotencyKey(format!(
        "{PREFIX}{}",
        digest(&subject)?.as_str()
    ))))
}

#[cfg(test)]
#[path = "provider_key_tests.rs"]
mod tests;
