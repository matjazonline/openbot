//! The durable model loop a workflow model step drives. The lower-level completion API
//! provides the transaction boundary an agent framework cannot: capture and commit the *whole*
//! assistant turn before the first tool is invoked.
use crate::adapters::response_schema::JsonResponseValidator;
use crate::application::workflow::agent::{SandboxModelScript, SandboxModelTurn};
use crate::entities::value_objects::ModelProvider;
use crate::services::response_contract::{StructuredResponse, invalid_output};
use crate::{
    app_error::{AppError, AppResult},
    services::harness::{AgentExecutionOutput, runs::*, sanitize_text},
};
use rig_agent::agent::ModelHandle;
use rig_core::completion::Usage;
use rig_core::message::{ToolCall, ToolCallId, ToolFunction};
use rig_core::{
    completion::{CompletionRequest, CompletionResponse},
    message::{AssistantContent, ReasoningContent},
};
use sha2::{Digest, Sha256};

pub(super) fn invalid(message: &str) -> AppError {
    AppError::BadRequest(message.into())
}
pub(super) fn applied(outcome: WriteOutcome<RunCheckpoint>) -> AppResult<RunCheckpoint> {
    match outcome {
        WriteOutcome::Applied(run) | WriteOutcome::AlreadyApplied(run) => Ok(run),
        WriteOutcome::OwnershipLost => Err(AppError::Execution(
            crate::app_error::ExecutionFailure::OwnershipLost,
        )),
        WriteOutcome::RevisionConflict => Err(AppError::Conflict(
            "Rig checkpoint writer superseded".into(),
        )),
    }
}

/// The durable owner of one checkpoint: the workflow model step. It supplies the authority,
/// checkpoint writes and tool dispatch; the drive loop below is the shared mechanism.
pub(super) type Binding<'a> = Box<super::workflow::WorkflowBinding<'a>>;

/// A durable admission either enters the provider or parks the execution before I/O.
pub(super) enum Admitted {
    Enter(Box<RunCheckpoint>),
    Suspend(crate::domain::workflow::WaitId),
}

/// The next state after a durable write: keep driving, or stop because the owner parked.
pub(super) enum Progress {
    Continue(RunCheckpoint),
    Suspend(RunCheckpoint, crate::domain::workflow::WaitId),
}

pub(super) enum Driven {
    Completed(AgentExecutionOutput),
    Suspended(crate::domain::workflow::WaitId),
}

/// Canonical provider request identity: provider, model and the complete completion
/// request (frozen preamble, saved history, tool declarations, repair, limits). The
/// model handle carries credentials; they never enter this digest.
pub(super) fn request_fingerprint(
    identity: &RunIdentity,
    request: &CompletionRequest,
) -> AppResult<[u8; 32]> {
    let canonical = serde_json::to_vec(&serde_json::json!({
        "provider": identity.provider,
        "model": identity.model,
        "request": request,
    }))
    .map_err(|_| invalid("Invalid Rig request"))?;
    Ok(Sha256::digest(canonical).into())
}

pub(super) struct Execution<'a> {
    pub(super) inputs: super::diagnostics::InputCounts,
    pub(super) binding: Binding<'a>,
    pub(super) checkpoint: RunCheckpoint,
    pub(super) model: ExecutionModel<'a>,
    pub(super) deadline: tokio::time::Instant,
    pub(super) secret: &'a str,
}
pub(super) enum ExecutionModel<'a> {
    Production(ModelHandle),
    Sandbox(&'a SandboxModelScript),
}

impl ExecutionModel<'_> {
    async fn complete(
        &self,
        request: CompletionRequest,
        ordinal: usize,
        provider: &str,
    ) -> AppResult<CompletionResponse> {
        match self {
            Self::Production(model) => super::providers::complete(model, request).await,
            Self::Sandbox(script) => {
                let turn = script
                    .turn(ordinal)
                    .ok_or(crate::app_error::SandboxFailure::NoFixture)?;
                let choice = match turn {
                    SandboxModelTurn::Text { text } => vec![AssistantContent::text(text)],
                    SandboxModelTurn::ToolCalls { calls } => calls
                        .iter()
                        .enumerate()
                        .map(|(index, call)| {
                            AssistantContent::ToolCall(ToolCall::new(
                                ToolCallId::new_or_mint(format!("sandbox-{ordinal}-{index}")),
                                ToolFunction::new(
                                    call.tool.as_str().to_owned(),
                                    call.arguments.clone(),
                                ),
                            ))
                        })
                        .collect(),
                };
                let bytes = serde_json::to_vec(&choice)
                    .map_err(|_| invalid("Invalid scripted model turn"))?
                    .len() as u64;
                let usage = Usage {
                    input_tokens: 1,
                    output_tokens: bytes.max(1),
                    total_tokens: bytes.max(1) + 1,
                    ..Usage::new()
                };
                Ok(CompletionResponse::new(choice, usage, provider))
            }
        }
    }
}

impl Execution<'_> {
    pub(super) async fn drive(&mut self) -> AppResult<Driven> {
        loop {
            self.binding
                .prepared
                .validate_mcp_results(&self.checkpoint.invocations)?;
            if tokio::time::Instant::now() >= self.deadline {
                return Err(AppError::Timeout("Rig deadline exceeded".into()));
            }
            if let Some(output) = &self.checkpoint.final_output {
                return Ok(Driven::Completed(output.clone()));
            }
            if self.checkpoint.state == RunState::BudgetExceeded {
                return Err(AppError::Execution(
                    crate::app_error::ExecutionFailure::Budget,
                ));
            }
            if self.checkpoint.state == RunState::InvalidOutput {
                return Err(crate::services::response_contract::invalid_output());
            }
            if self.checkpoint.state != RunState::Active {
                return Err(invalid("Rig continuation is not executable"));
            }
            if let Some(call) = self.checkpoint.pending_call().cloned() {
                if self.checkpoint.invocations.iter().any(|inv| {
                    inv.call.invocation_id == call.invocation_id
                        && inv.state == InvocationState::Indeterminate
                }) {
                    return Err(AppError::Execution(
                        crate::app_error::ExecutionFailure::IndeterminateEffect,
                    ));
                }
                if self.checkpoint.repeats_settled_calls() {
                    return Err(AppError::Execution(
                        crate::app_error::ExecutionFailure::RepeatedToolCall,
                    ));
                }
                match self.binding.tool(&self.checkpoint, call).await? {
                    Progress::Continue(checkpoint) => self.checkpoint = checkpoint,
                    Progress::Suspend(checkpoint, wait) => {
                        self.checkpoint = checkpoint;
                        return Ok(Driven::Suspended(wait));
                    }
                }
                continue;
            }
            if let Some(turn) = self.checkpoint.turns.last()
                && turn.calls.is_empty()
            {
                if turn.invalid_response.is_some() {
                    if self.checkpoint.repair_count()
                        >= crate::services::response_contract::MAX_REPAIR_CALLS
                    {
                        self.checkpoint = self.binding.invalid_output(&self.checkpoint).await?;
                        return Err(crate::services::response_contract::invalid_output());
                    }
                    if let Some(stop) = self.model_turn().await? {
                        return Ok(stop);
                    }
                    continue;
                }
                let output = self.final_candidate(&turn.text)?;
                self.checkpoint = self
                    .binding
                    .final_output(&self.checkpoint, output.clone())
                    .await?;
                return Ok(Driven::Completed(output));
            }
            if let Some(stop) = self.model_turn().await? {
                return Ok(stop);
            }
        }
    }

    fn final_candidate(&self, text: &str) -> AppResult<AgentExecutionOutput> {
        let mut output = self.output(sanitize_text(text, Some(self.secret)));
        if let Some(contract) = &self.checkpoint.identity.response_contract {
            let structured = StructuredResponse::validate(
                contract,
                text,
                Some(self.secret),
                &JsonResponseValidator,
            )?
            .map_err(|_| crate::services::response_contract::invalid_output())?;
            output = self.output(structured.body().into());
            output.structured = Some(structured);
        }
        Ok(output)
    }

    /// Some when the owner parked instead of entering the provider, or instead of
    /// progressing past a settled response.
    async fn model_turn(&mut self) -> AppResult<Option<Driven>> {
        let repair = super::final_response::repair_reservation(&self.checkpoint)?;
        if repair.is_some() && self.binding.prepared.requires_google_screening() {
            return Err(invalid_output());
        }
        let request = CompletionRequest {
            model: None,
            preamble: Some(super::final_response::response_preamble(
                &self.checkpoint,
                self.binding.preamble(),
            )),
            chat_history: super::protocol::history(&self.checkpoint)?,
            documents: vec![],
            tools: if repair.is_some() {
                vec![]
            } else {
                self.binding.definitions()
            },
            temperature: None,
            max_tokens: Some(self.checkpoint.policy.request_output_tokens),
            tool_choice: None,
            additional_params: None,
            output_schema: None,
            record_telemetry_content: false,
        };
        self.binding.prepared.screen_google(&request)?;
        request
            .validate_message_content()
            .map_err(|_| invalid("Invalid Rig model history"))?;
        // One UTF-8 byte per token is a conservative fallback, covering schemas and metadata too.
        let input_tokens = serde_json::to_vec(&request)
            .map_err(|_| invalid("Invalid Rig request"))?
            .len() as u64;
        let fingerprint = request_fingerprint(&self.checkpoint.identity, &request)?;
        let reservation = self.binding.reservation(ModelReservation {
            repair,
            request_id: ModelRequestId(uuid::Uuid::new_v4()),
            input_tokens,
            output_tokens: self.checkpoint.policy.request_output_tokens,
        })?;
        match self
            .binding
            .admit(&self.checkpoint, reservation.clone(), fingerprint)
            .await?
        {
            Admitted::Enter(checkpoint) => self.checkpoint = *checkpoint,
            Admitted::Suspend(wait) => return Ok(Some(Driven::Suspended(wait))),
        }
        let mut response = self
            .model
            .complete(
                request,
                self.checkpoint.turns.len(),
                &self.checkpoint.identity.provider,
            )
            .await?;
        self.binding.prepared.screen_google(&response)?;
        if self.binding.prepared.requires_google_screening() {
            normalize_gmail_reply(&self.checkpoint.identity.provider, &mut response)?;
        }
        let mut turn =
            super::protocol::capture(&self.checkpoint.identity.provider, &reservation, response)?;
        super::final_response::assess_candidate(
            &self.checkpoint,
            self.secret,
            &mut turn,
            reservation.repair.as_ref(),
            super::diagnostics::OutputContext {
                inputs: self.inputs,
                supported_tools: self.binding.supported_ids(),
            },
        )?;
        match self.binding.settle(&self.checkpoint, turn).await? {
            Progress::Continue(checkpoint) => {
                self.checkpoint = checkpoint;
                Ok(None)
            }
            Progress::Suspend(checkpoint, wait) => {
                self.checkpoint = checkpoint;
                Ok(Some(Driven::Suspended(wait)))
            }
        }
    }

    pub(super) fn output(&self, content: String) -> AgentExecutionOutput {
        super::diagnostics::output(
            &self.checkpoint,
            self.inputs,
            self.binding.supported_ids(),
            content,
        )
    }
}

fn normalize_gmail_reply(
    provider: &ModelProvider,
    response: &mut CompletionResponse,
) -> AppResult<()> {
    let text = match response.choice.as_slice() {
        [AssistantContent::Text(text)] => text,
        [
            AssistantContent::Text(text),
            AssistantContent::Reasoning(reasoning),
        ] if provider.as_str() == "google"
            && reasoning.id.is_none()
            && matches!(
                reasoning.content.as_slice(),
                [ReasoningContent::Text { text, signature: Some(signature) }]
                    if text.is_empty() && !signature.trim().is_empty()
            ) =>
        {
            text
        }
        _ => return Err(invalid_output()),
    };
    let output: serde_json::Value =
        serde_json::from_str(&text.text).map_err(|_| invalid_output())?;
    crate::application::workflow::gmail::reply_text(&output).map_err(|_| invalid_output())?;
    // Rig's trailing Gemini signature is continuation metadata. A Gmail reply
    // ends after this one text item and has no provider continuation to replay.
    response.choice.truncate(1);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig_core::{
        completion::{FinishReason, Usage},
        message::Reasoning,
    };

    fn text() -> AssistantContent {
        AssistantContent::text(r#""Thursday works for me.""#)
    }

    fn signed_reasoning(text: &str, signature: &str) -> AssistantContent {
        AssistantContent::Reasoning(Reasoning::new_with_signature(text, Some(signature.into())))
    }

    #[test]
    fn gmail_mcp_reply_gemini_normalizer_preserves_response_and_text() {
        let mut response = CompletionResponse::new(
            vec![text(), signed_reasoning("", "fixture-signature")],
            Usage {
                input_tokens: 2,
                output_tokens: 3,
                ..Usage::default()
            },
            "gemini",
        )
        .with_optional_message_id(Some("synthetic-message"))
        .with_optional_response_id(Some("synthetic-response"))
        .with_finish_reason(FinishReason::Stop);
        let mut expected = response.clone();
        expected.choice = vec![response.choice[0].clone()];
        normalize_gmail_reply(&"google".into(), &mut response).unwrap();
        assert_eq!(
            serde_json::to_value(response).unwrap(),
            serde_json::to_value(&expected).unwrap(),
        );
        normalize_gmail_reply(&"openai".into(), &mut expected).unwrap();
    }

    #[test]
    fn gmail_mcp_reply_gemini_normalizer_rejects_other_reasoning_shapes() {
        let signed = || signed_reasoning("", "fixture-signature");
        let AssistantContent::Reasoning(mut identified) = signed() else {
            unreachable!()
        };
        identified.id = Some("fixture-id".into());
        let mut multiple = identified.clone();
        multiple.id = None;
        multiple.content.extend(multiple.content.clone());
        let cases = [
            ("google", vec![signed(), text()]),
            ("google", vec![text(), signed(), signed()]),
            ("google", vec![text(), signed_reasoning("", "")]),
            ("google", vec![text(), signed_reasoning("", " \t")]),
            (
                "google",
                vec![text(), signed_reasoning("thought", "fixture-signature")],
            ),
            (
                "google",
                vec![text(), AssistantContent::Reasoning(Reasoning::new(""))],
            ),
            (
                "google",
                vec![text(), AssistantContent::Reasoning(identified)],
            ),
            (
                "google",
                vec![text(), AssistantContent::Reasoning(multiple)],
            ),
            (
                "google",
                vec![
                    text(),
                    AssistantContent::Reasoning(Reasoning::encrypted("fixture")),
                ],
            ),
            (
                "google",
                vec![
                    text(),
                    AssistantContent::Reasoning(Reasoning::redacted("fixture")),
                ],
            ),
            (
                "google",
                vec![
                    text(),
                    AssistantContent::Reasoning(Reasoning::summaries(vec!["fixture".into()])),
                ],
            ),
            ("openai", vec![text(), signed()]),
        ];
        for (index, (provider, choice)) in cases.into_iter().enumerate() {
            let mut response = CompletionResponse::new(choice, Usage::default(), provider);
            assert!(
                normalize_gmail_reply(&provider.into(), &mut response).is_err(),
                "case {index}",
            );
        }
    }
}
