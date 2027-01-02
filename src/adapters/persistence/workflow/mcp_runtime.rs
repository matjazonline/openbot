use super::*;
use crate::adapters::persistence::workflow::http::runtime::{
    RunFacts, context, facts, frozen_inputs,
};
use crate::application::workflow::{lease::ClaimedWorkflow, polling::WorkflowStepKind};
use crate::domain::workflow::ResourceName;

fn pinned_review(
    facts: &RunFacts,
) -> AppResult<Option<[crate::application::workflow::meta_review::ConnectionPin; 2]>> {
    use crate::application::workflow::meta_review;
    if !meta_review::applies(&facts.bundle) {
        return Ok(None);
    }
    meta_review::connection_pins(&facts.resources, &facts.params).map(Some)
}

/// One request shape for steps and direct tools: the bundle's frozen snapshot for exactly
/// (tool, slot), the slot resolved only through the run's saved binding.
pub(super) fn request(
    scope: ActionScope,
    facts: &RunFacts,
    slot: &ResourceName,
    tool: &str,
    arguments: Value,
) -> AppResult<ActionRequest> {
    let contract = facts
        .bundle
        .snapshots()
        .tools
        .iter()
        .find(|snapshot| {
            snapshot.contract.name.as_str() == tool
                && snapshot.contract.connection.as_ref() == Some(slot)
        })
        .cloned()
        .ok_or_else(missing)?;
    let id = facts.resources.get(slot).ok_or_else(missing)?.as_uuid();
    if !arguments.is_object() {
        return Err(crate::application::workflow::mcp::invalid());
    }
    Ok(ActionRequest {
        scope,
        operation_key: contract.contract.name.clone(),
        target: ActionTarget::Connection {
            resource: id,
            resource_kind: TypeName::parse("mcp").map_err(|_| invalid())?,
        },
        contract,
        arguments,
        idempotency: None,
        context: context(facts),
    })
}

pub(in crate::adapters::persistence::workflow) fn step_request(
    scope: ActionScope,
    facts: &RunFacts,
    inputs: &Value,
) -> AppResult<ActionRequest> {
    let field = |name: &str| {
        inputs
            .get(name)
            .ok_or_else(crate::application::workflow::mcp::invalid)
    };
    let slot = ResourceName::parse(field("connection")?.as_str().unwrap_or_default())
        .map_err(|_| crate::application::workflow::mcp::invalid())?;
    let tool = field("tool")?
        .as_str()
        .ok_or_else(crate::application::workflow::mcp::invalid)?;
    let mut result = request(scope, facts, &slot, tool, field("arguments")?.clone())?;
    result.context.meta_review = pinned_review(facts)?;
    result.idempotency = inputs
        .get("idempotency_key")
        .map(|key| {
            key.as_str()
                .ok_or_else(crate::application::workflow::mcp::invalid)
                .and_then(AuthorIdempotencyKey::parse)
        })
        .transpose()?;
    Ok(result)
}

#[async_trait]
impl McpActionPreparation for PostgresPersistence {
    async fn mcp_step_request(
        &self,
        claim: &ClaimedWorkflow,
        kind: &WorkflowStepKind,
    ) -> AppResult<ActionRequest> {
        if kind.0 != "mcp.call" {
            return Err(missing());
        }
        let scope = ActionScope {
            company: claim.fence.scope.company,
            run: claim.fence.scope.run,
            execution: claim.fence.scope.execution,
        };
        let mut tx = begin_http(self).await?;
        let facts = facts(&mut tx, scope).await?;
        let inputs = frozen_inputs(&mut tx, &facts, claim, kind).await?;
        let mut result = step_request(scope, &facts, &inputs)?;
        if result.context.meta_review.is_some() && result.operation_key.as_str() == "propose_batch"
        {
            lease::lock_lease_company_on(&mut tx, scope.company).await?;
            Box::pin(super::meta_review_rerun::filing_on(&mut tx, &result)).await?;
        }
        super::native_mcp::live_on(&mut tx, &result).await?;
        let connection = connection_on(&mut tx, scope.company, mcp_target(&result.target)?)
            .await?
            .ok_or_else(missing)?;
        let current =
            super::super::integration_authority::mcp_snapshot(&mut tx, &connection).await?;
        result.context.integration = super::super::integration_authority::frozen_snapshot_on(
            &mut tx,
            &result,
            current.clone(),
            None,
        )
        .await?;
        super::super::integration_authority::check_snapshot(&result, current)?;
        current_on(&mut tx, &result).await?;
        result.context.calendar =
            super::super::calendar_runtime::prove_on(&mut tx, &connection, &result).await?;
        result.context.sheets =
            super::super::sheets_runtime::prove_on(&mut tx, &facts.bundle, &connection, &result)
                .await?;
        result.context.gmail =
            super::super::gmail_runtime::prove_on(&mut tx, &facts.bundle, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn mcp_tool_request(
        &self,
        scope: ActionScope,
        call: &McpToolCall,
    ) -> AppResult<ActionRequest> {
        let mut tx = begin_http(self).await?;
        let facts = facts(&mut tx, scope).await?;
        if crate::application::workflow::meta_review::applies(&facts.bundle) {
            return Err(AppError::Forbidden(
                "The scheduled Meta review analyst has no MCP tools".into(),
            ));
        }
        let result = match &call.target {
            crate::application::workflow::mcp::McpToolTarget::Workflow { slot } => {
                super::super::agent_origin::require_workflow_origin(&mut tx, scope, &facts.bundle)
                    .await?;
                request(
                    scope,
                    &facts,
                    slot,
                    call.tool.as_str(),
                    call.arguments.clone(),
                )?
            }
            crate::application::workflow::mcp::McpToolTarget::Agent { connection, origin } => {
                let result = super::super::agent_origin::request_on(
                    &mut tx,
                    scope,
                    &facts,
                    *origin,
                    &call.call,
                    call.arguments.clone(),
                )
                .await?;
                if result.operation_key != call.tool || mcp_target(&result.target)? != *connection {
                    return Err(missing());
                }
                result
            }
        };
        let conn = connection_on(&mut tx, scope.company, mcp_target(&result.target)?)
            .await?
            .ok_or_else(missing)?;
        if matches!(conn.auth, crate::entities::mcp::McpAuth::Integration(_))
            || crate::application::integrations::manifests::reserved_google_mcp(
                conn.endpoint.as_str(),
            )
        {
            return Err(missing());
        }
        current_on(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
}
