use super::contracts::AdmissionSnapshots;
use super::{
    AdmissionBinding, AdmissionMode, AdmissionResult, AdmitWorkflowRequest, CancelCommand,
    CancelResult, CancelWorkflowRequest, PreparedAdmission, RetryCommand, RetryResult,
    RetryWorkflowRequest, WorkflowAdmission, WorkflowAuthorization, WorkflowBindings,
    WorkflowInspection, WorkflowOperation, WorkflowRunTransitions, binding::ConfiguredBinding,
};
use crate::application::app_error::{AppError, AppResult};
use crate::domain::workflow::{
    Binding, Context, ContextLimits, ContextReference, ExecutionId, RunId, RunMetadata,
    TriggerSource, resolve,
};
use std::collections::BTreeMap;
use uuid::Uuid;

pub struct WorkflowService<D, A, T, I, H> {
    bindings: D,
    admission: A,
    transitions: T,
    inspection: I,
    authorization: H,
}

impl<D, A, T, I, H> WorkflowService<D, A, T, I, H>
where
    D: WorkflowBindings,
    A: WorkflowAdmission,
    T: WorkflowRunTransitions,
    I: WorkflowInspection,
    H: WorkflowAuthorization,
{
    pub fn new(bindings: D, admission: A, transitions: T, inspection: I, authorization: H) -> Self {
        Self {
            bindings,
            admission,
            transitions,
            inspection,
            authorization,
        }
    }

    /// Authorizes every admission/replay, then captures one checked immutable binding.
    /// Resource readiness is checked on activation; effects recheck current access,
    /// revocation and secrets at use time. A frozen snapshot is never an access grant.
    pub async fn admit(&self, request: AdmitWorkflowRequest) -> AppResult<AdmissionResult> {
        self.admit_with_mode(request, AdmissionMode::StartOrReplay)
            .await?
            .ok_or_else(|| AppError::NotFound("workflow binding".into()))
    }

    pub(crate) async fn recover_rerun(
        &self,
        command: super::manual::StartRun,
    ) -> AppResult<Option<RunId>> {
        use super::manual::{command_conflict, manual_key, manual_request};
        if command.rerun_of.is_none() {
            return Err(AppError::BadRequest(
                "A replay-only start must name a rerun original".into(),
            ));
        }
        let key = manual_key(&command.idempotency_key)?;
        match self
            .admit_with_mode(manual_request(&command, &key)?, AdmissionMode::ReplayOnly)
            .await?
        {
            None | Some(AdmissionResult::Stale) => Ok(None),
            Some(AdmissionResult::Replayed(run)) => Ok(Some(run)),
            Some(AdmissionResult::Conflict) => Err(command_conflict()),
            Some(AdmissionResult::Created(_)) => Err(AppError::Internal(
                "Replay-only admission created a workflow run".into(),
            )),
        }
    }

    async fn admit_with_mode(
        &self,
        request: AdmitWorkflowRequest,
        mode: AdmissionMode,
    ) -> AppResult<Option<AdmissionResult>> {
        admissible_trigger(&request)?;
        self.authorization
            .authorize(
                request.company_id,
                request.actor,
                request.association,
                if matches!(
                    request.admission_claim,
                    Some(super::AdmissionClaim::Message(_))
                ) {
                    WorkflowOperation::AdmitMessage
                } else {
                    WorkflowOperation::Admit
                },
            )
            .await?;
        let Some(AdmissionBinding { binding, saved }) = self
            .bindings
            .admission_binding(
                request.company_id,
                request.binding_id,
                &request.idempotency_key,
                &request.trigger,
                mode,
            )
            .await?
        else {
            return Ok(None);
        };
        if !saved && mode == AdmissionMode::ReplayOnly {
            return Ok(None);
        }
        // Before validating input against it: the caller evaluated another configuration, and a
        // refusal by this one would be the wrong answer to a question it never asked.
        if !saved
            && request
                .expected_binding_revision
                .is_some_and(|expected| expected != binding.revision())
        {
            return Ok(Some(AdmissionResult::Stale));
        }
        verify_binding(&binding, &request)?;
        let proposed_run = RunId::new(Uuid::new_v4());
        let snapshots = bounded_snapshots(&request, &binding, proposed_run)?;
        let command = PreparedAdmission::new(
            request,
            binding,
            proposed_run,
            ExecutionId::new(Uuid::new_v4()),
            snapshots,
            mode,
        )?;
        self.admission.admit(&command).await.map(Some)
    }

    pub async fn cancel(&self, request: CancelWorkflowRequest) -> AppResult<CancelResult> {
        self.authorization
            .authorize(
                request.company_id,
                request.actor,
                super::RelatedAssociation::Company,
                WorkflowOperation::ListManaged,
            )
            .await?;
        let Some(head) = self
            .inspection
            .head(request.company_id, request.run_id)
            .await?
        else {
            return Ok(CancelResult::NotFound);
        };
        if head.company_id() != request.company_id || head.run_id() != request.run_id {
            return Err(AppError::Internal(
                "workflow inspection returned mismatched run scope".into(),
            ));
        }
        self.authorization
            .authorize(
                request.company_id,
                request.actor,
                head.association,
                WorkflowOperation::Cancel,
            )
            .await?;
        self.transitions
            .cancel(CancelCommand {
                company_id: request.company_id,
                run_id: request.run_id,
                expected_revision: request.expected_revision,
                actor: request.actor,
                command_key: request.command_key,
            })
            .await
    }

    pub async fn retry(&self, request: RetryWorkflowRequest) -> AppResult<RetryResult> {
        self.authorization
            .authorize(
                request.company_id,
                request.actor,
                super::RelatedAssociation::Company,
                WorkflowOperation::ListManaged,
            )
            .await?;
        let Some(head) = self
            .inspection
            .head(request.company_id, request.run_id)
            .await?
        else {
            return Ok(RetryResult::NotFound);
        };
        if head.company_id() != request.company_id || head.run_id() != request.run_id {
            return Err(AppError::Internal(
                "workflow inspection returned mismatched run scope".into(),
            ));
        }
        self.authorization
            .authorize(
                request.company_id,
                request.actor,
                head.association,
                WorkflowOperation::Retry,
            )
            .await?;
        self.transitions
            .retry(RetryCommand {
                company_id: request.company_id,
                actor: request.actor,
                run_id: request.run_id,
                expected_revision: request.expected_revision,
                command_key: request.command_key,
            })
            .await
    }
}

fn verify_binding(binding: &ConfiguredBinding, request: &AdmitWorkflowRequest) -> AppResult<()> {
    if binding.company_id() != request.company_id
        || request.trigger.company_id() != request.company_id
        || binding.id() != request.binding_id
    {
        return Err(AppError::Internal(
            "workflow binding returned mismatched scope or identity".into(),
        ));
    }
    Ok(())
}

/// Children are created only by their parent's runtime step (07-D1 §D1.2a), and only a manual
/// start can link a rerun original. Both are request-shape rules, checked before any lookup.
fn admissible_trigger(request: &AdmitWorkflowRequest) -> AppResult<()> {
    if request.history_session.is_some()
        && !matches!(request.trigger.source(), TriggerSource::Manual)
    {
        return Err(AppError::BadRequest(
            "Only a manual start can reuse an agent session".into(),
        ));
    }
    match (request.trigger.source(), request.rerun_of) {
        (TriggerSource::Child { .. }, _) => Err(AppError::BadRequest(
            "Child workflow runs are created only by their parent's workflow step".into(),
        )),
        (TriggerSource::Manual, _) | (_, None) => Ok(()),
        (_, Some(_)) => Err(AppError::BadRequest(
            "Only a manual start can rerun a workflow run".into(),
        )),
    }
}

/// The definition's context-byte ceiling is aggregate across both snapshots.
/// Each snapshot also consumes its own domain work/depth budget before cloning.
fn bounded_snapshots(
    request: &AdmitWorkflowRequest,
    binding: &ConfiguredBinding,
    run_id: RunId,
) -> AppResult<AdmissionSnapshots> {
    let outputs = BTreeMap::new();
    let context = Context {
        input: &request.input,
        params: binding.params(),
        step_outputs: &outputs,
        run: RunMetadata {
            run_id,
            parent_run_id: None,
            deadline: None,
        },
    };
    let limits = binding.bundle().compiled().graph().context_limits();
    let input = resolve(
        &Binding::Reference(ContextReference::parse("/input").expect("static reference")),
        &context,
        limits,
    )
    .map_err(|error| AppError::BadRequest(format!("workflow input: {error}")))?;
    let input_bytes = serde_json::to_vec(&input)
        .map_err(|error| AppError::Internal(format!("bounded input encoding: {error}")))?
        .len();
    let remaining = limits.output_bytes - input_bytes;
    resolve(
        &Binding::Reference(ContextReference::parse("/params").expect("static reference")),
        &context,
        ContextLimits {
            output_bytes: remaining,
            work_nodes: limits.work_nodes,
        },
    )
    .map_err(|error| AppError::BadRequest(format!("workflow params: {error}")))?;
    binding
        .bundle()
        .compiled()
        .validate_input(&input)
        .map_err(|error| {
            AppError::BadRequest(format!(
                "workflow input ({}): {}",
                error.code, error.message
            ))
        })?;
    Ok(AdmissionSnapshots { input })
}
