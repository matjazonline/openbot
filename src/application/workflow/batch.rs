//! Pure handlers and bounded advancement. This port never grants I/O ownership.
use super::{
    activation::ActivatedExecution, activation::ActivationRequest, publication::PublishedBundle,
};
use crate::application::app_error::{AppError, AppResult};
use crate::domain::workflow::{
    CompletedStep, CompletionRoute, EngineDisposition, ResponseDisposition, RouteSelection,
    RunState, TransitionTarget, select_route, validate_context_value,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct BatchBudget {
    steps: u8,
    work: Duration,
}
impl BatchBudget {
    pub fn new(steps: u8, work: Duration) -> AppResult<Self> {
        if steps == 0
            || steps > 64
            || work < Duration::from_millis(1)
            || work > Duration::from_secs(5)
        {
            return Err(AppError::BadRequest("Invalid workflow batch budget".into()));
        }
        Ok(Self { steps, work })
    }
    pub fn steps(self) -> u8 {
        self.steps
    }
    pub fn work(self) -> Duration {
        self.work
    }
    /// One second reserved for finishing a step and committing. The entire
    /// transaction, including lock waits, is cancelled at this hard ceiling.
    pub fn transaction_timeout(self) -> Duration {
        self.work + Duration::from_secs(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchDisposition {
    /// Pending work was rescheduled without an attempt or immediate continuation.
    Deferred,
    /// A deterministic failure was durably settled; poll any error successor.
    Failed,
    Completed,
    Yielded,
    Boundary,
    Replay,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchResult {
    pub disposition: BatchDisposition,
    /// Present only when this result observes a successful terminal execution.
    pub response_disposition: Option<ResponseDisposition>,
    pub completed: u8,
    pub last: ActivationRequest,
    pub continuation: Option<ActivationRequest>,
}

pub struct PureCompletion {
    pub response_disposition: ResponseDisposition,
    pub output: Value,
    pub route: RouteSelection,
    pub target: TransitionTarget,
    pub state: RunState,
}

pub(crate) fn is_pure_kind(kind: &str) -> bool {
    matches!(
        kind,
        "data.map"
            | "data.url"
            | "gmail.reply"
            | "decision.rule"
            | "channel.no_reply"
            | "channel.deny"
            | "channel.hand_off"
    )
}

pub fn is_pure(
    bundle: &PublishedBundle,
    step: &crate::domain::workflow::StepId,
) -> AppResult<bool> {
    let definition = bundle
        .compiled()
        .graph()
        .definition()
        .steps
        .get(step)
        .ok_or_else(|| AppError::Database("Unknown workflow step".into()))?;
    Ok(is_pure_kind(definition.step_type.as_str()))
}

pub fn execute_pure(
    bundle: &PublishedBundle,
    activation: &ActivatedExecution,
) -> AppResult<Option<PureCompletion>> {
    let compiled = bundle.compiled();
    let definition = compiled
        .graph()
        .definition()
        .steps
        .get(&activation.step)
        .ok_or_else(invalid)?;
    let (output, route) = match definition.step_type.as_str() {
        "gmail.reply" => (
            super::gmail::project_reply(&activation.inputs)?,
            RouteSelection::Success,
        ),
        "data.url" => (
            super::data_url::build(&activation.inputs)?,
            RouteSelection::Success,
        ),
        "data.map" | "channel.no_reply" => (
            activation.inputs.get("value").ok_or_else(invalid)?.clone(),
            RouteSelection::Success,
        ),
        // The step's typed output, exactly as its contract validates it (AWC-P04-D1 D2).
        "channel.deny" | "channel.hand_off" => (
            Value::Object(
                activation
                    .inputs
                    .as_object()
                    .ok_or_else(invalid)?
                    .iter()
                    .filter(|(field, _)| ["reason", "fields", "run_id"].contains(&field.as_str()))
                    .map(|(field, value)| (field.clone(), value.clone()))
                    .collect(),
            ),
            RouteSelection::Success,
        ),
        "decision.rule" => {
            let choice = activation.choice.clone().ok_or_else(invalid)?;
            let data = activation.inputs.get("data").ok_or_else(invalid)?;
            (
                json!({"choice":choice.as_str(), "data":data}),
                RouteSelection::Choice(choice),
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(validate_completion(
        bundle, activation, output, route,
    )?))
}

pub(super) fn validate_completion(
    bundle: &PublishedBundle,
    activation: &ActivatedExecution,
    output: Value,
    route: RouteSelection,
) -> AppResult<PureCompletion> {
    let compiled = bundle.compiled();
    validate_context_value(&output, compiled.graph().context_limits()).map_err(|_| invalid())?;
    compiled
        .validate_step_output(&activation.step, &output)
        .map_err(|e| AppError::BadRequest(e.message.into()))?;
    let target = select_route(compiled.graph(), &activation.step, &route)
        .map_err(|_| invalid())?
        .clone();
    // A deny or hand-off ends the run with its own typed output, not a business output: the
    // workflow's output schema describes `done` answers only (AWC-P04-D1 r2 D2, D2a).
    let response_step = matches!(
        compiled.graph().definition().steps[&activation.step]
            .step_type
            .as_str(),
        "channel.deny" | "channel.hand_off"
    );
    if target == TransitionTarget::End && !response_step {
        compiled
            .validate_output(&output)
            .map_err(|e| AppError::BadRequest(e.message.into()))?;
    }
    let completed = CompletedStep::new(
        output.clone(),
        match &route {
            RouteSelection::Success => CompletionRoute::Success,
            RouteSelection::Choice(choice) => CompletionRoute::Choice(choice.clone()),
            RouteSelection::FinalError => return Err(invalid()),
        },
        compiled.graph().context_limits(),
    )
    .map_err(|_| invalid())?;
    let state = RunState::Running
        .apply(
            &EngineDisposition::Advance {
                completed: &completed,
                target: &target,
            },
            chrono::Utc::now(),
        )
        .map_err(|_| invalid())?;
    Ok(PureCompletion {
        response_disposition: if target == TransitionTarget::End
            && compiled.graph().definition().steps[&activation.step]
                .step_type
                .as_str()
                == "channel.no_reply"
        {
            ResponseDisposition::Suppressed
        } else {
            ResponseDisposition::Automatic
        },
        output,
        route,
        target,
        state,
    })
}
fn invalid() -> AppError {
    AppError::Database("Invalid pure workflow activation".into())
}

#[async_trait]
pub trait WorkflowBatch: Send + Sync {
    /// Run-first atomic advancement of pending, due, unleased workflow jobs.
    /// Completed jobs replay their saved progression; they never advance again.
    async fn advance_pure(
        &self,
        request: ActivationRequest,
        budget: BatchBudget,
    ) -> AppResult<BatchResult>;
}
