use super::*;
use crate::application::workflow::{
    binding::BindingRunAs, lease::ClaimedWorkflow, polling::WorkflowStepKind,
};
use std::collections::BTreeMap;

/// The locked run's actor, frozen bundle and saved binding resources (shared with MCP).
pub(in crate::adapters::persistence::workflow) struct RunFacts {
    pub(in crate::adapters::persistence::workflow) actor: BindingRunAs,
    pub(in crate::adapters::persistence::workflow) bundle: std::sync::Arc<PublishedBundle>,
    pub(in crate::adapters::persistence::workflow) resources:
        BTreeMap<crate::domain::workflow::ResourceName, RuntimeResourceId>,
}
pub(in crate::adapters::persistence::workflow) async fn facts(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActionScope,
) -> AppResult<RunFacts> {
    let (actor, prefix) = if sandbox_run::is_sandbox_on(tx, scope.company).await? {
        lease::lock_lease_company_on(tx, scope.company).await?;
        let current = sandbox_run::current_seat_on(tx, scope.company, scope.run).await?;
        (current.0, None)
    } else {
        let prefix = action_authority::prelock_live_on(tx, scope, None).await?;
        (prefix.actor.ok_or_else(missing)?.into(), Some(prefix))
    };
    let locks = prefix.map_or(super::super::row_locks::RowLocks::Wait, |prefix| {
        prefix.locks
    });
    let (user, standin, bundle, resources): (Option<Uuid>, Option<Uuid>, Vec<u8>, Value) = sqlx::query_as(&locks.sql("SELECT actor_id,actor_standin_principal_id,stored.bundle AS bundle,resources FROM workflow_runs AS run LEFT JOIN workflow_bundles AS stored ON stored.company_id=run.company_id AND stored.digest=run.bundle_digest WHERE run.company_id=$1 AND id=$2 AND state IN ('queued','running') AND deadline>clock_timestamp() FOR UPDATE OF run"))
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_optional(&mut **tx).await
        .map_err(|error| match prefix { Some(prefix) => prefix.error(error.into()), None => error.into() })?.ok_or_else(missing)?;
    if (user, standin) != actor.columns() {
        return Err(conflict());
    }
    Ok(RunFacts {
        actor,
        bundle: publication::restore_bundle(
            &bundle,
            &crate::adapters::workflow_source::WorkflowSourceDecoder,
        )?,
        resources: serde_json::from_value(resources).map_err(|_| invalid())?,
    })
}
async fn validate_http_arguments_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    connection_id: Uuid,
    operation_name: &str,
    arguments: &Value,
) -> AppResult<()> {
    if let Some(spec_op) =
        load_spec_operation_on(tx, company, connection_id, operation_name).await?
    {
        let compiled = crate::application::integrations::spec_import::compile_operation_request(
            &spec_op, arguments,
        )?;
        let value = serde_json::to_value(&compiled).map_err(|_| invalid())?;
        HttpRequest::parse(&value)?;
        Ok(())
    } else {
        HttpRequest::parse(arguments)?;
        Ok(())
    }
}

fn request(
    scope: ActionScope,
    facts: &RunFacts,
    id: Uuid,
    tool: publication::ToolSnapshot,
    arguments: Value,
) -> AppResult<ActionRequest> {
    let target = if tool.contract.connection.is_some() {
        ActionTarget::Connection {
            resource: id,
            resource_kind: TypeName::parse("http").map_err(|_| invalid())?,
        }
    } else {
        ActionTarget::Local {
            resource: id,
            resource_kind: TypeName::parse("http").map_err(|_| invalid())?,
        }
    };
    Ok(ActionRequest {
        scope,
        operation_key: tool.contract.name.clone(),
        target,
        contract: tool,
        arguments,
        idempotency: None,
        context: context(facts),
    })
}
/// The run's actor and the frozen bundle's capability ceiling.
pub(in crate::adapters::persistence::workflow) fn context(facts: &RunFacts) -> ActionPolicyContext {
    ActionPolicyContext {
        calendar: None,
        sheets: None,
        gmail: None,
        integration: None,
        sandbox_integration: false,
        origin: crate::application::agent::ToolCallOrigin::Workflow,
        actor: facts.actor.into(),
        capability_ceiling: facts
            .bundle
            .snapshots()
            .tools
            .iter()
            .map(|tool| tool.policy.capability.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect(),
        approval_required: false,
    }
}
/// The claimed execution's frozen inputs, proving the claim's step and its kind.
pub(in crate::adapters::persistence::workflow) async fn frozen_inputs(
    tx: &mut Transaction<'_, Postgres>,
    facts: &RunFacts,
    claim: &ClaimedWorkflow,
    kind: &WorkflowStepKind,
) -> AppResult<Value> {
    let scope = claim.fence.scope;
    let (step, inputs): (String, Value) = sqlx::query_as("SELECT step_id,frozen_inputs FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
    if step != claim.activation.step.as_str() || inputs != claim.activation.inputs {
        return Err(missing());
    }
    if facts
        .bundle
        .compiled()
        .graph()
        .definition()
        .steps
        .get(&claim.activation.step)
        .is_none_or(|step| step.step_type.as_str() != kind.0)
    {
        return Err(missing());
    }
    Ok(inputs)
}
/// Preparation enforces the same current resource readiness as reservation (enabled
/// connection, bearer secret present, operation supported), so a revoked or unready
/// connection is a classified refusal here rather than a retried reservation refusal.
async fn ready_on(tx: &mut Transaction<'_, Postgres>, request: &ActionRequest) -> AppResult<()> {
    let id = http_target(&request.target)?;
    let connection = connection_on(tx, request.scope.company, id)
        .await?
        .ok_or_else(missing)?;
    validate_resource(request, &status_on(tx, &connection).await?)
}

#[async_trait]
impl HttpActionPreparation for PostgresPersistence {
    async fn http_step_request(
        &self,
        claim: &ClaimedWorkflow,
        kind: &WorkflowStepKind,
    ) -> AppResult<ActionRequest> {
        let scope = ActionScope {
            company: claim.fence.scope.company,
            run: claim.fence.scope.run,
            execution: claim.fence.scope.execution,
        };
        let mut tx = begin_http(self).await?;
        let facts = facts(&mut tx, scope).await?;
        let inputs = frozen_inputs(&mut tx, &facts, claim, kind).await?;
        let (name, slot, arguments) = match kind.0.as_str() {
            "http.request" => {
                let slot = inputs
                    .get("connection")
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?;
                if let Some(op_name) = inputs.get("operation").and_then(Value::as_str) {
                    let args = inputs.get("arguments").cloned().ok_or_else(invalid)?;
                    (op_name, Some(slot), args)
                } else {
                    let mut arguments = inputs.clone();
                    let arguments_object = arguments.as_object_mut().ok_or_else(invalid)?;
                    arguments_object.remove("connection");
                    arguments_object.remove("approval");
                    ("http.request", Some(slot), arguments)
                }
            }
            "tool.call" => (
                inputs
                    .get("tool")
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?,
                None,
                inputs.get("arguments").cloned().ok_or_else(invalid)?,
            ),
            _ => return Err(missing()),
        };
        let tool = facts
            .bundle
            .snapshots()
            .tools
            .iter()
            .find(|tool| {
                tool.contract.name.as_str() == name
                    && tool.contract.connection.as_ref().map(|s| s.as_str()) == slot
            })
            .cloned()
            .ok_or_else(missing)?;
        let id = match &tool.contract.connection {
            Some(slot) => facts.resources.get(slot).ok_or_else(missing)?.as_uuid(),
            None => {
                let reach =
                    super::super::resources::run_reach_on(&mut tx, scope.company, scope.run)
                        .await?;
                registered_on(&mut tx, scope.company, &tool, ConnectionReach::From(reach)).await?
            }
        };
        policy_on(&mut tx, scope.company, id, &tool).await?;
        validate_http_arguments_on(
            &mut tx,
            scope.company,
            id,
            tool.contract.name.as_str(),
            &arguments,
        )
        .await?;
        let mut result = request(scope, &facts, id, tool, arguments)?;
        if facts.actor.user().is_none() {
            result.context.sandbox_integration = sandbox_metadata_on(&mut tx, &result).await?;
            tx.commit().await?;
            return Ok(result);
        }
        let connection = connection_on(&mut tx, scope.company, id)
            .await?
            .ok_or_else(missing)?;
        let current =
            super::super::integration_authority::http_snapshot(&mut tx, &connection).await?;
        result.context.integration = super::super::integration_authority::frozen_snapshot_on(
            &mut tx,
            &result,
            current.clone(),
            None,
        )
        .await?;
        super::super::integration_authority::check_snapshot(&result, current)?;
        ready_on(&mut tx, &result).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn http_tool_request(
        &self,
        scope: ActionScope,
        call: &HttpToolCall,
    ) -> AppResult<ActionRequest> {
        if matches!(
            call.origin,
            crate::application::agent::ToolCallOrigin::ChannelFinal(_)
        ) {
            return Err(missing());
        }
        let mut tx = begin_http(self).await?;
        let facts = facts(&mut tx, scope).await?;
        if let crate::application::agent::ToolCallOrigin::Agent(origin) = call.origin {
            let mut result = super::super::agent_origin::request_on(
                &mut tx,
                scope,
                &facts,
                origin,
                &call.call,
                call.arguments.clone(),
            )
            .await?;
            if result.operation_key != call.operation
                || http_target(&result.target)? != call.connection
            {
                return Err(missing());
            }
            validate_http_arguments_on(
                &mut tx,
                scope.company,
                call.connection,
                call.operation.as_str(),
                &result.arguments,
            )
            .await?;
            if facts.actor.user().is_none() {
                result.context.sandbox_integration = sandbox_metadata_on(&mut tx, &result).await?;
                tx.commit().await?;
                return Ok(result);
            }
            let connection = connection_on(&mut tx, scope.company, call.connection)
                .await?
                .ok_or_else(missing)?;
            let current =
                super::super::integration_authority::http_snapshot(&mut tx, &connection).await?;
            result.context.integration = super::super::integration_authority::frozen_snapshot_on(
                &mut tx,
                &result,
                current.clone(),
                Some(&call.call),
            )
            .await?;
            super::super::integration_authority::check_snapshot(&result, current)?;
            ready_on(&mut tx, &result).await?;
            tx.commit().await?;
            return Ok(result);
        }
        super::super::agent_origin::require_workflow_origin(&mut tx, scope, &facts.bundle).await?;
        let tool = facts
            .bundle
            .snapshots()
            .tools
            .iter()
            .find(|tool| tool.contract.name == call.operation && tool.contract.connection.is_none())
            .cloned()
            .ok_or_else(missing)?;
        let reach =
            super::super::resources::run_reach_on(&mut tx, scope.company, scope.run).await?;
        if registered_on(&mut tx, scope.company, &tool, ConnectionReach::From(reach)).await?
            != call.connection
        {
            return Err(missing());
        }
        if facts.actor.user().is_some()
            && matches!(
                connection_on(&mut tx, scope.company, call.connection)
                    .await?
                    .ok_or_else(missing)?
                    .credential_source,
                crate::domain::integrations::authority::CredentialSource::Integration(_)
            )
        {
            return Err(missing());
        }
        validate_http_arguments_on(
            &mut tx,
            scope.company,
            call.connection,
            tool.contract.name.as_str(),
            &call.arguments,
        )
        .await?;
        let mut result = request(scope, &facts, call.connection, tool, call.arguments.clone())?;
        if facts.actor.user().is_none() {
            result.context.sandbox_integration = sandbox_metadata_on(&mut tx, &result).await?;
        } else {
            ready_on(&mut tx, &result).await?;
        }
        tx.commit().await?;
        Ok(result)
    }
}

async fn sandbox_metadata_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionRequest,
) -> AppResult<bool> {
    let company = request.scope.company;
    let id = http_target(&request.target)?;
    let integration: bool = sqlx::query_scalar(
        "SELECT sandbox_integration_stub FROM workflow_http_connections WHERE company_id=$1 AND id=$2 AND enabled FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    policy_on(tx, company, id, &request.contract).await?;
    Ok(integration)
}
