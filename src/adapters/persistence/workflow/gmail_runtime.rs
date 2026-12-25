//! Prove the write from the selected read and committed model output in the saved run.
use super::*;
use crate::application::workflow::actions::{ActionRequest, ActionScope, FrozenAction};
use crate::{
    application::{
        integrations::{
            manifests::{GMAIL_MCP_ENDPOINT, GoogleMcpTool},
            screening,
        },
        workflow::{decisions::hex_digest, gmail},
    },
    domain::integrations::authority::AuthorizationSnapshot,
};
use serde_json::Value;

pub(super) async fn needs_screened_agent_on(
    db: &mut PgConnection,
    scope: ActionScope,
    bundle: &PublishedBundle,
) -> AppResult<bool> {
    // The pinned program determines the policy. Missing reviewed evidence must not
    // cause a Google run to enter ordinary agent history or lose screening.
    super::google_selection::validate_graph_on(db, bundle)
        .await
        .map_err(screening_evidence_error)?;
    let screened = bundle.snapshots().google_tools.iter().any(|tool| {
        tool.app.as_str() == "gmail_mcp-reply_draft" && tool.name.as_str() == "create_draft"
    });
    let pin: Option<Value> = sqlx::query_scalar(
        "SELECT google_selection FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    match (screened, pin) {
        (true, Some(pin)) => super::google_selection::check_saved_pin_on(db, scope, &pin)
            .await
            .map_err(screening_evidence_error)?,
        (false, None) => {}
        _ => return Err(crate::services::response_contract::invalid_output()),
    }
    Ok(screened)
}

fn screening_evidence_error(error: AppError) -> AppError {
    match error {
        AppError::BadRequest(_)
        | AppError::Conflict(_)
        | AppError::NotFound(_)
        | AppError::Forbidden(_) => crate::services::response_contract::invalid_output(),
        error => error,
    }
}

#[derive(sqlx::FromRow)]
struct RunInput {
    input: Value,
    google_selection: Option<Value>,
}

async fn input_on(db: &mut PgConnection, scope: ActionScope) -> AppResult<RunInput> {
    let source = sqlx::query_as::<_, RunInput>(
        "SELECT input,google_selection FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    if !screening::current_acceptance(
        source
            .google_selection
            .as_ref()
            .and_then(|pin| pin.pointer("/selection/accepted_policy_digest"))
            .and_then(Value::as_str),
    ) {
        return Err(missing());
    }
    let pin = source.google_selection.as_ref().ok_or_else(missing)?;
    super::google_selection::check_saved_pin_on(db, scope, pin).await?;
    Ok(source)
}

#[derive(sqlx::FromRow)]
struct MessageReceipt {
    execution_id: Uuid,
    operation: Value,
    result: Value,
}

async fn message_on(db: &mut PgConnection, scope: ActionScope) -> AppResult<MessageReceipt> {
    let results = sqlx::query_as::<_, MessageReceipt>(
        "SELECT prior.id AS execution_id, intent.operation, receipt.result
         FROM workflow_executions AS current
         JOIN workflow_executions AS prior ON prior.company_id=current.company_id AND prior.run_id=current.run_id
              AND prior.activation<current.activation AND prior.committed_route='success'
         JOIN workflow_action_intents AS intent ON intent.company_id=prior.company_id AND intent.run_id=prior.run_id
              AND intent.execution_id=prior.id AND intent.operation->>'operation_key'='get_message'
         JOIN workflow_action_receipts AS receipt ON receipt.company_id=intent.company_id AND receipt.run_id=intent.run_id
              AND receipt.execution_id=intent.execution_id AND receipt.invocation_id=intent.id AND receipt.argument_digest=intent.argument_digest
         WHERE current.company_id=$1 AND current.run_id=$2 AND current.id=$3
           AND prior.committed_output=receipt.result
         LIMIT 2 FOR SHARE OF prior",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .fetch_all(db).await?;
    let [message] = <[MessageReceipt; 1]>::try_from(results).map_err(|_| missing())?;
    Ok(message)
}

async fn model_on(
    db: &mut PgConnection,
    scope: ActionScope,
    bundle: &PublishedBundle,
) -> AppResult<(Uuid, Value)> {
    let definition = bundle.compiled().graph().definition();
    let mut model = definition
        .steps
        .iter()
        .filter(|(_, step)| step.step_type.as_str() == "agent.run");
    let (step, _) = model.next().ok_or_else(missing)?;
    if model.next().is_some() {
        return Err(missing());
    }
    let results = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT prior.id,prior.committed_output
         FROM workflow_executions AS current
         JOIN workflow_executions AS prior ON prior.company_id=current.company_id
              AND prior.run_id=current.run_id AND prior.activation<current.activation
         WHERE current.company_id=$1 AND current.run_id=$2 AND current.id=$3
           AND prior.step_id=$4 AND prior.committed_route='success'
         LIMIT 2 FOR SHARE OF prior",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(step.as_str())
    .fetch_all(db)
    .await?;
    let [result] = <[(Uuid, Value); 1]>::try_from(results).map_err(|_| missing())?;
    Ok(result)
}

fn read_authorization(action: &FrozenAction) -> AppResult<&AuthorizationSnapshot> {
    let auth = action
        .request()
        .context
        .integration
        .as_ref()
        .ok_or_else(missing)?;
    if auth.destination.as_str() != GMAIL_MCP_ENDPOINT
        || action.operation_key().as_str() != "get_message"
    {
        return Err(missing());
    }
    Ok(auth)
}

pub(super) async fn verify_agent_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActionScope,
    bundle: &PublishedBundle,
    inputs: &Value,
) -> AppResult<bool> {
    let version = bundle.compiled().graph().definition().version_id;
    if !needs_screened_agent_on(tx, scope, bundle).await? {
        return Ok(false);
    }
    let row = input_on(tx, scope).await?;
    let receipt = message_on(tx, scope).await?;
    let action = FrozenAction::restore(receipt.operation)?;
    let authorization = read_authorization(&action)?;
    // The enabled binding still refers to the same installed authorization.
    let connection = mcp::connection_on(
        tx,
        scope.company,
        mcp::mcp_target(&action.request().target)?,
    )
    .await?
    .ok_or_else(missing)?;
    super::integration_authority::check_snapshot(
        action.request(),
        super::integration_authority::mcp_snapshot(tx, &connection).await?,
    )?;
    mcp::check_selection_on(tx, &connection, version, &action.request().contract).await?;
    let selected = gmail::message(
        &receipt.result,
        &row.input["message_id"],
        gmail::optional_thread(&row.input["thread_id"])?,
    )?;
    let label = crate::adapters::persistence::integrations::PostgresVault::google_mailbox_label_on(
        tx,
        authorization,
    )
    .await?;
    selected.confirm(&row.input, Some(&label))?;
    if inputs["context"] != selected.model_input()? {
        return Err(missing());
    }
    Ok(true)
}

pub(super) async fn prove_on(
    tx: &mut Transaction<'_, Postgres>,
    bundle: &PublishedBundle,
    request: &ActionRequest,
) -> AppResult<Option<gmail::ActionEvidence>> {
    let Some(authorization) = request
        .context
        .integration
        .as_ref()
        .filter(|auth| auth.destination.as_str() == GMAIL_MCP_ENDPOINT)
    else {
        return Ok(None);
    };
    super::google_selection::validate_graph_on(tx, bundle).await?;
    let tool = GoogleMcpTool::for_app(&authorization.app, request.operation_key.as_str())?;
    let row = input_on(tx, request.scope).await?;
    tool.validate_arguments(&request.arguments)?;
    if !tool.read_only() {
        screening::inspect(&request.arguments)?;
    }
    match tool {
        GoogleMcpTool::SearchThreads => {
            if request.arguments["query"] != row.input["query"]
                || request.arguments["pageToken"] != row.input["page_token"]
            {
                return Err(missing());
            }
        }
        GoogleMcpTool::GetThread => {
            if request.arguments["threadId"] != row.input["thread_id"] {
                return Err(missing());
            }
        }
        GoogleMcpTool::GetMessage => {
            if request.arguments["messageId"] != row.input["message_id"] {
                return Err(missing());
            }
            return Ok(Some(gmail::ActionEvidence::MessageRead {
                thread_id: gmail::optional_thread(&row.input["thread_id"])?.map(str::to_owned),
            }));
        }
        GoogleMcpTool::CreateDraft => {
            let receipt = message_on(tx, request.scope).await?;
            let read = FrozenAction::restore(receipt.operation)?;
            if authorization != read_authorization(&read)?
                || read.request().arguments["messageId"] != row.input["message_id"]
            {
                return Err(missing());
            }
            let selected = gmail::message(
                &receipt.result,
                &row.input["message_id"],
                gmail::optional_thread(&row.input["thread_id"])?,
            )?;
            let label =
                crate::adapters::persistence::integrations::PostgresVault::google_mailbox_label_on(
                    tx,
                    authorization,
                )
                .await?;
            selected.confirm(&row.input, Some(&label))?;
            let (source, text) = if crate::application::workflow::calendar::schedules_reply(bundle)
            {
                super::calendar_runtime::reply_on(tx, request, &row.input).await?
            } else {
                let (execution, text) = model_on(tx, request.scope, bundle).await?;
                (
                    gmail::ReplySource::Model {
                        execution,
                        result_digest: hex_digest(&text)?,
                    },
                    text,
                )
            };
            if selected.reply(&text)? != request.arguments {
                return Err(missing());
            }
            return Ok(Some(gmail::ActionEvidence::Reply(gmail::ReplyEvidence {
                thread_id: selected.thread.to_owned(),
                account_label: label,
                read_execution: receipt.execution_id,
                read_operation_digest: read.operation_digest().as_str().to_owned(),
                read_result_digest: hex_digest(&receipt.result)?,
                source,
            })));
        }
        _ => return Err(missing()),
    }
    Ok(None)
}

pub(super) async fn step_result(
    pool: &sqlx::PgPool,
    company: CompanyId,
    run: RunId,
    execution: Uuid,
) -> AppResult<Option<gmail::StepResult>> {
    let saved: Option<(Value, Value)> = sqlx::query_as(
        "SELECT intent.operation,receipt.result FROM workflow_runs AS run
         JOIN workflow_executions AS execution ON execution.company_id=run.company_id AND execution.run_id=run.id
         JOIN workflow_action_intents AS intent ON intent.company_id=execution.company_id AND intent.run_id=run.id
              AND intent.execution_id=execution.id
         JOIN workflow_action_receipts AS receipt ON receipt.company_id=intent.company_id AND receipt.run_id=run.id
              AND receipt.execution_id=execution.id AND receipt.invocation_id=intent.id AND receipt.argument_digest=intent.argument_digest
         WHERE run.company_id=$1 AND run.id=$2 AND execution.id=$3 AND run.google_selection IS NOT NULL
           AND execution.committed_route='success' AND execution.committed_output=receipt.result
           AND intent.operation#>>'{context,integration,destination}'=$4",
    ).bind(company.as_uuid()).bind(run.as_uuid()).bind(execution).bind(GMAIL_MCP_ENDPOINT)
        .fetch_optional(pool).await?;
    let Some((encoded, output)) = saved else {
        return Ok(None);
    };
    let frozen = FrozenAction::restore(encoded)?;
    let request = frozen.request();
    let authorization = request
        .context
        .integration
        .as_ref()
        .filter(|authorization| authorization.destination.as_str() == GMAIL_MCP_ENDPOINT)
        .ok_or_else(missing)?;
    let tool = GoogleMcpTool::for_app(&authorization.app, request.operation_key.as_str())?;
    Ok(match tool {
        GoogleMcpTool::SearchThreads => Some(gmail::StepResult::Search {
            projection: gmail::search(&output)?,
            query: request.arguments["query"]
                .as_str()
                .ok_or_else(missing)?
                .to_owned(),
            authorization: Box::new(authorization.clone()),
        }),
        GoogleMcpTool::GetThread => Some(gmail::StepResult::Thread {
            projection: gmail::thread(&output, &request.arguments["threadId"])?,
            authorization: Box::new(authorization.clone()),
        }),
        GoogleMcpTool::GetMessage => {
            let expected = request
                .context
                .gmail
                .as_ref()
                .ok_or_else(missing)?
                .message_thread()?;
            let selected = gmail::message(&output, &request.arguments["messageId"], expected)?;
            Some(gmail::StepResult::Message(serde_json::json!({
                "id":selected.id,"thread_id":selected.thread,"sender":selected.sender,
                "subject":selected.subject
            })))
        }
        GoogleMcpTool::CreateDraft => {
            let proof = request
                .context
                .gmail
                .as_ref()
                .and_then(gmail::ActionEvidence::reply)
                .ok_or_else(missing)?;
            Some(gmail::StepResult::Draft(gmail::draft(
                &output,
                &proof.thread_id,
            )?))
        }
        _ => None,
    })
}
