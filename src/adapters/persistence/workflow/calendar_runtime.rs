//! Frozen Calendar account and booking predecessor evidence.
use super::*;
use crate::{
    application::{
        agent::{ActionEffect, ActionRecovery},
        integrations::{
            OperationArguments,
            calendar::{Booking, CalendarEvidence, CalendarGuard, Suggestion},
            manifests::{CALENDAR_MCP_ENDPOINT, GoogleMailboxAddress, GoogleMcpTool},
            screening,
        },
        workflow::{
            actions::{ActionRequest, FrozenAction},
            decisions::hex_digest,
        },
    },
    domain::integrations::AppPolicyDigest,
};
use serde_json::Value;

#[derive(sqlx::FromRow)]
struct CalendarSource {
    input: Value,
    google_selection: Option<Value>,
}

fn screen_arguments(arguments: &Value) -> AppResult<()> {
    screening::inspect(arguments).map_err(|_| AppError::Forbidden(screening::REASON.into()))
}

pub(super) async fn prove_on(
    tx: &mut Transaction<'_, Postgres>,
    connection: &crate::entities::mcp::CompanyMcpConnection,
    request: &ActionRequest,
) -> AppResult<Option<Box<CalendarEvidence>>> {
    let Some(auth) = request
        .context
        .integration
        .as_ref()
        .filter(|auth| auth.destination.as_str() == CALENDAR_MCP_ENDPOINT)
    else {
        return Ok(None);
    };
    let tool = GoogleMcpTool::for_app(&auth.app, request.operation_key.as_str())?;
    let source = sqlx::query_as::<_, CalendarSource>(
        "SELECT input, google_selection FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(request.scope.company.as_uuid())
    .bind(request.scope.run.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    super::google_selection::check_saved_pin_on(
        tx,
        request.scope,
        source.google_selection.as_ref().ok_or_else(missing)?,
    )
    .await?;
    let label =
        super::super::integrations::PostgresVault::google_mailbox_label_on(tx, auth).await?;
    let owner = GoogleMailboxAddress::parse(&label)?;
    let subject = super::super::integrations::PostgresVault::calendar_subject_on(tx, auth).await?;
    let argument_key = if tool == GoogleMcpTool::CreateEvent {
        "event"
    } else {
        "arguments"
    };
    if request.arguments != source.input[argument_key] {
        return Err(missing());
    }
    tool.validate_arguments(&request.arguments)?;
    screen_arguments(&request.arguments)?;
    let guard = match tool {
        GoogleMcpTool::SuggestTime => {
            Suggestion::parse(&request.arguments)?.check_owner(&owner)?;
            if GoogleMailboxAddress::parse(
                source.input["calendar_owner"]
                    .as_str()
                    .ok_or_else(missing)?,
            )? != owner
            {
                return Err(missing());
            }
            if let Some(event) = source.input.get("event") {
                screen_arguments(event)?;
                if Booking::parse(event)?.guard(owner.clone())? != request.arguments {
                    return Err(missing());
                }
            }
            None
        }
        GoogleMcpTool::CreateEvent => {
            Some(guard_on(tx, connection, request, &source.input, &owner).await?)
        }
        GoogleMcpTool::ListEvents | GoogleMcpTool::GetEvent => None,
        _ => return Err(missing()),
    };
    let display_window = if tool == GoogleMcpTool::GetEvent {
        let window = &source.input["display_window"];
        crate::application::integrations::calendar::Window::parse(window)?;
        Some(window.clone())
    } else {
        None
    };
    Ok(Some(Box::new(CalendarEvidence {
        owner: owner.as_str().to_owned(),
        subject,
        guard,
        display_window,
    })))
}

#[derive(sqlx::FromRow)]
struct AvailabilityReceipt {
    operation: Value,
    result: Value,
}

async fn guard_on(
    tx: &mut Transaction<'_, Postgres>,
    connection: &crate::entities::mcp::CompanyMcpConnection,
    event: &ActionRequest,
    input: &Value,
    owner: &GoogleMailboxAddress,
) -> AppResult<CalendarGuard> {
    let policy = &event.contract.policy;
    if policy.effect != ActionEffect::Write || policy.recovery != ActionRecovery::Reconcile {
        return Err(missing());
    }
    let expected = Booking::parse(&event.arguments)?.guard(owner.clone())?;
    if input["arguments"] != expected {
        return Err(missing());
    }
    let saved = prior_on(tx, event).await?;
    let frozen = FrozenAction::restore(saved.operation)?;
    let read = frozen.request();
    if read.target != event.target
        || read.context.integration != event.context.integration
        || read.contract.contract.connection != event.contract.contract.connection
        || read.context.calendar.as_ref().is_none_or(|calendar| {
            calendar.guard.is_some() || calendar.owner.as_str() != owner.as_str()
        })
        || read.arguments != expected
        || !Suggestion::parse(&expected)?
            .result(&saved.result)?
            .verified_exact()
    {
        return Err(missing());
    }
    // The create selection is checked first under this connection lock by the
    // normal action owner. Recheck suggest_time next in operation name order.
    super::mcp::check_run_selection_on(tx, connection, read).await?;
    let version: Uuid = sqlx::query_scalar(
        "SELECT version FROM workflow_mcp_operations
         WHERE company_id=$1 AND connection_id=$2 AND name='suggest_time' AND revoked_at IS NULL",
    )
    .bind(event.scope.company.as_uuid())
    .bind(connection.id)
    .fetch_one(&mut **tx)
    .await?;
    let guard = CalendarGuard {
        input_schema: read.contract.contract.input_schema.clone(),
        output_schema: read.contract.contract.output_schema.clone(),
        operation_version: version,
        policy: read.contract.policy.clone(),
        arguments: OperationArguments::new(expected)?,
        predecessor_receipt: AppPolicyDigest::parse(hex_digest(&saved.result)?)?,
    };
    guard.validate(&event.arguments, owner.clone())?;
    Ok(guard)
}

async fn prior_on(
    tx: &mut Transaction<'_, Postgres>,
    event: &ActionRequest,
) -> AppResult<AvailabilityReceipt> {
    let results = sqlx::query_as::<_, AvailabilityReceipt>(
        "SELECT intent.operation, receipt.result
         FROM workflow_executions AS current
         JOIN workflow_executions AS prior ON prior.company_id=current.company_id AND prior.run_id=current.run_id
              AND prior.activation<current.activation AND prior.committed_route='success'
         JOIN workflow_action_intents AS intent ON intent.company_id=prior.company_id AND intent.run_id=prior.run_id
              AND intent.execution_id=prior.id AND intent.operation->>'operation_key'='suggest_time'
         JOIN workflow_action_receipts AS receipt ON receipt.company_id=intent.company_id AND receipt.run_id=intent.run_id
              AND receipt.execution_id=intent.execution_id AND receipt.invocation_id=intent.id AND receipt.argument_digest=intent.argument_digest
         WHERE current.company_id=$1 AND current.run_id=$2 AND current.id=$3 AND prior.committed_output=receipt.result
         LIMIT 2 FOR SHARE OF prior",
    )
    .bind(event.scope.company.as_uuid()).bind(event.scope.run.as_uuid()).bind(event.scope.execution.as_uuid())
    .fetch_all(&mut **tx).await?;
    let [result] = <[AvailabilityReceipt; 1]>::try_from(results).map_err(|_| missing())?;
    Ok(result)
}

pub(super) async fn reply_on(
    tx: &mut Transaction<'_, Postgres>,
    draft: &ActionRequest,
    input: &Value,
) -> AppResult<(crate::application::workflow::gmail::ReplySource, Value)> {
    use crate::application::workflow::gmail;
    let saved = prior_on(tx, draft).await?;
    let frozen = FrozenAction::restore(saved.operation)?;
    let read = frozen.request();
    let authorization = read
        .context
        .integration
        .as_ref()
        .filter(|auth| {
            auth.destination.as_str() == CALENDAR_MCP_ENDPOINT
                && auth.app.as_str() == "calendar_mcp-read_only"
        })
        .ok_or_else(missing)?;
    if read.arguments != input["arguments"] {
        return Err(missing());
    }
    let connection = super::mcp::connection_on(
        tx,
        read.scope.company,
        super::mcp::mcp_target(&read.target)?,
    )
    .await?
    .ok_or_else(missing)?;
    super::mcp::check_run_selection_on(tx, &connection, read).await?;
    super::super::integrations::PostgresVault::lock_google_selection_on(tx, authorization).await?;
    let proof = Box::pin(prove_on(tx, &connection, read)).await?;
    if proof != read.context.calendar {
        return Err(missing());
    }
    let text = Suggestion::parse(&read.arguments)?
        .result(&saved.result)?
        .reply()
        .ok_or_else(missing)?;
    Ok((
        gmail::ReplySource::Calendar {
            authorization: Box::new(authorization.clone()),
            operation_digest: frozen.operation_digest().as_str().to_owned(),
            result_digest: hex_digest(&saved.result)?,
        },
        serde_json::json!(text),
    ))
}

pub(super) async fn step_result(
    pool: &sqlx::PgPool,
    company: CompanyId,
    run: RunId,
    execution: Uuid,
) -> AppResult<Option<crate::application::workflow::calendar::StepResult>> {
    use crate::application::{integrations::calendar, workflow::calendar::StepResult};
    let saved: Option<(Value, Value, Value)> = sqlx::query_as(
        "SELECT intent.operation, receipt.result, run.input
         FROM workflow_runs AS run
         JOIN workflow_executions AS execution ON execution.company_id=run.company_id AND execution.run_id=run.id
         JOIN workflow_action_intents AS intent ON intent.company_id=execution.company_id AND intent.run_id=run.id
              AND intent.execution_id=execution.id
         JOIN workflow_action_receipts AS receipt ON receipt.company_id=intent.company_id AND receipt.run_id=intent.run_id
              AND receipt.execution_id=intent.execution_id AND receipt.invocation_id=intent.id AND receipt.argument_digest=intent.argument_digest
         WHERE run.company_id=$1 AND run.id=$2 AND execution.id=$3 AND run.google_selection IS NOT NULL
           AND execution.committed_route='success' AND execution.committed_output=receipt.result
           AND intent.operation#>>'{context,integration,destination}'=$4",
    ).bind(company.as_uuid()).bind(run.as_uuid()).bind(execution).bind(CALENDAR_MCP_ENDPOINT)
        .fetch_optional(pool).await?;
    let Some((encoded, output, input)) = saved else {
        return Ok(None);
    };
    let frozen = FrozenAction::restore(encoded)?;
    let request = frozen.request();
    let evidence = request.context.calendar.as_ref().ok_or_else(missing)?;
    let result = match request.operation_key.as_str() {
        "list_events" => {
            let projection = calendar::list_result(&output, &request.arguments)?;
            let next = super::google_selection::calendar_continuation(
                &projection,
                &request.arguments,
                &input,
            )?;
            StepResult::List {
                projection,
                next,
                display_window: request.arguments.clone(),
                authorization: Box::new(request.context.integration.clone().ok_or_else(missing)?),
            }
        }
        "get_event" => StepResult::Event(calendar::selected_event(
            &output,
            &request.arguments["eventId"],
            evidence.display_window.as_ref().ok_or_else(missing)?,
        )?),
        "suggest_time" => StepResult::Availability(
            Suggestion::parse(&request.arguments)?
                .result(&output)?
                .projection(),
        ),
        "create_event" => {
            if evidence.guard.is_none()
                || output["_meta"]["openbot/calendarGuard"]["outcome"] != "verified"
            {
                return Err(missing());
            }
            StepResult::Created(
                Booking::parse(&request.arguments)?
                    .receipt(&output, &GoogleMailboxAddress::parse(&evidence.owner)?)?,
            )
        }
        _ => return Err(missing()),
    };
    Ok(Some(result))
}

impl PostgresPersistence {
    /// Record a safe observation for this entered invocation without changing its effect state.
    pub(crate) async fn record_calendar_failure(
        &self,
        request: &crate::application::workflow::actions::ActionDispatchRequest,
        failure: crate::application::integrations::dispatch::CalendarFailure,
    ) -> AppResult<()> {
        use crate::application::integrations::dispatch::{CalendarFailure, CalendarGuardFailure};
        let (operation, kind) = match failure {
            CalendarFailure::AvailabilityLookup => {
                ("suggest_time", "calendar_availability_lookup_failed")
            }
            CalendarFailure::Guard(CalendarGuardFailure::Unavailable) => {
                ("create_event", "calendar_guard_lookup_failed")
            }
            CalendarFailure::Guard(CalendarGuardFailure::NoMatchingTime) => {
                ("create_event", "calendar_guard_time_unavailable")
            }
            CalendarFailure::Guard(CalendarGuardFailure::UnknownGuests) => {
                ("create_event", "calendar_guard_guests_unknown")
            }
        };
        let scope = request.fence.scope;
        let mut tx = super::http::begin_http(self).await?;
        let entered: Option<Uuid> = sqlx::query_scalar(
            "SELECT run.id
             FROM workflow_runs AS run
             JOIN workflow_action_dispatches AS dispatch ON dispatch.company_id=run.company_id AND dispatch.run_id=run.id
             JOIN workflow_action_intents AS intent ON intent.company_id=dispatch.company_id AND intent.run_id=dispatch.run_id
                AND intent.execution_id=dispatch.execution_id AND intent.id=dispatch.invocation_id
             WHERE run.company_id=$1 AND run.id=$2 AND dispatch.execution_id=$3 AND dispatch.invocation_id=$4
                 AND dispatch.argument_digest=$5 AND dispatch.execution_generation=$6 AND dispatch.worker_id=$7
                 AND dispatch.effect_kind='remote' AND intent.operation->>'operation_key'=$8
                 AND intent.operation#>>'{context,integration,destination}'=$9
                 AND ($8='suggest_time' OR intent.operation#>'{context,calendar,guard}' IS NOT NULL)
             FOR UPDATE OF run",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(request.subject.invocation.as_uuid()).bind(request.subject.argument_digest.as_str())
            .bind(request.fence.generation.0).bind(request.fence.worker.0)
            .bind(operation).bind(CALENDAR_MCP_ENDPOINT)
            .fetch_optional(&mut *tx).await?;
        if entered.is_none() {
            return Err(missing());
        }
        super::waits::audit(&mut tx, scope, kind).await?;
        tx.commit().await?;
        Ok(())
    }
}

pub(super) async fn failure_result(
    pool: &sqlx::PgPool,
    company: CompanyId,
    run: RunId,
    execution: Uuid,
) -> AppResult<Option<crate::application::workflow::calendar::StepResult>> {
    use crate::application::integrations::dispatch::CalendarGuardFailure;
    use crate::application::workflow::calendar::StepResult;
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT event_kind FROM workflow_run_events WHERE company_id=$1 AND run_id=$2 AND execution_id=$3
          AND event_kind IN ('calendar_availability_lookup_failed','calendar_guard_lookup_failed','calendar_guard_time_unavailable','calendar_guard_guests_unknown')
          ORDER BY sequence DESC LIMIT 1",
    ).bind(company.as_uuid()).bind(run.as_uuid()).bind(execution).fetch_optional(pool).await?;
    Ok(kind.as_deref().map(|kind| match kind {
        "calendar_availability_lookup_failed" => StepResult::AvailabilityLookupFailed,
        "calendar_guard_time_unavailable" => {
            StepResult::GuardRefused(CalendarGuardFailure::NoMatchingTime)
        }
        "calendar_guard_guests_unknown" => {
            StepResult::GuardRefused(CalendarGuardFailure::UnknownGuests)
        }
        _ => StepResult::GuardRefused(CalendarGuardFailure::Unavailable),
    }))
}
