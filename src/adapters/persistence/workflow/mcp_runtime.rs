use super::*;
use crate::adapters::persistence::workflow::http::runtime::{
    RunFacts, context, facts, frozen_inputs,
};
use crate::application::workflow::{lease::ClaimedWorkflow, polling::WorkflowStepKind};
use crate::domain::workflow::ResourceName;

/// One request shape for steps and direct tools: the bundle's frozen snapshot for exactly
/// (tool, slot), the slot resolved only through the run's saved binding.
fn request(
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
        let mut result = request(scope, &facts, &slot, tool, field("arguments")?.clone())?;
        result.idempotency = inputs
            .get("idempotency_key")
            .map(|key| {
                key.as_str()
                    .ok_or_else(crate::application::workflow::mcp::invalid)
                    .and_then(AuthorIdempotencyKey::parse)
            })
            .transpose()?;
        if facts.actor.user().is_none() {
            result.context.sandbox_integration = sandbox_metadata_on(&mut tx, &result).await?;
            tx.commit().await?;
            return Ok(result);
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
        let mut result = match &call.target {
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
        if facts.actor.user().is_none() {
            result.context.sandbox_integration = sandbox_metadata_on(&mut tx, &result).await?;
            tx.commit().await?;
            return Ok(result);
        }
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

async fn sandbox_metadata_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionRequest,
) -> AppResult<bool> {
    let company = request.scope.company;
    let id = mcp_target(&request.target)?;
    let connection = connection_on(tx, company, id).await?.ok_or_else(missing)?;
    if !connection.enabled {
        return Err(missing());
    }
    policy_on(tx, &connection, &request.contract).await?;
    sqlx::query_scalar("SELECT sandbox_integration_stub FROM company_mcp_connections WHERE company_id=$1 AND id=$2")
        .bind(company.as_uuid())
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(Into::into)
}
