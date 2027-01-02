//! One classification for every action-owned workflow step (`http.request`, `tool.call`,
//! `mcp.call`, `message.send`, `message.reply`; see `marker_owned_effect_kind` for the full set,
//! including `memory.save`). The handler always reports `SafeToRetry`: the shared database predicate
//! `workflow_action_retry_safe` is the only source of `EffectOutcomeUnknown`. It keeps this
//! label when the execution has no possible-dispatch marker (nothing can have been sent),
//! and replaces it with the marker/receipt/evidence truth whenever a marker exists.
use crate::app_error::AppError;
use crate::application::workflow::lease::WorkflowFailure;
use crate::domain::workflow::{FailureClass, FailureCode, RetrySafety, StepFailure};

/// Step kinds whose only effect path starts with a committed record of the effect: ActionService's
/// marker-first protocol, or the equivalent named below.
///
/// Invariant (04.10-D3, F011): every `WorkflowHandler` that supports one of these kinds
/// must perform effects solely through `ActionService` remote/local dispatch (or the kind's
/// documented equivalent below), so that no effect-bearing I/O happens before a committed
/// possible-dispatch marker. Then "no marker
/// for this execution" proves "no effect", and an interrupted attempt without a marker may
/// retry. A new handler or tool bridge for these kinds (phases 06/08) must keep the
/// invariant or remove its kind from this list first.
///
/// Messaging joins (04.11-D2 §5.2): its only effect-bearing write is the publication
/// transaction, whose first write is the `message` marker, and provider I/O happens only in
/// the delivery engine after that commit.
///
/// `agent.run` joins (06-D4): its only effects are saved model tool calls dispatched through
/// the same ActionService entries, and its provider calls are charged checkpoint
/// reservations, not effects; an unresolved reservation stays charged across a retry.
///
/// `memory.save` joins (phase 05 E4): the step itself sends nothing. Its delivery intent
/// (`memory_deliveries`) commits in the transaction that parks the step, and only the delivery
/// worker sends it after that commit. The committed intent plus park is its marker. An attempt
/// interrupted before that commit has no intent, so it sent nothing and may retry.
pub fn marker_owned_effect_kind(kind: &str) -> bool {
    matches!(
        kind,
        "http.request"
            | "tool.call"
            | "mcp.call"
            | "message.send"
            | "message.reply"
            | "message.ask"
            | "agent.run"
            // Phase 05 E4: its only effect path is the delivery intent, committed in the same
            // transaction that parks the step, so an attempt without one sent nothing.
            | "memory.save"
            | "local_agent.run"
            // FXC-P02 D1: card message, wait binding, and outbox deliveries commit atomically
            // inside the park transaction before any provider I/O occurs.
            | "integration.request_connect"
            | "integration.request_secret"
            // FXC-P03 D1: sole effect is a digest-fenced, idempotent status update on
            // `watch_seen_items` inside a lease-fenced transaction (no external I/O).
            | "watch.skip_item"
            // FBL-P03: sole effect + durable receipt in `learning_step_receipts` commit atomically
            // inside one lease-fenced database transaction (no external I/O).
            | "learning.gather"
            | "learning.apply"
    )
}

/// Step kinds with no external effect (06-D6 E): pure, wait and decision kinds, bounded
/// reads, and the tool-free model steps, whose provider calls are ledger-charged
/// reservations (an unresolved one stays charged across a retry), not effects.
pub fn effect_free_kind(kind: &str) -> bool {
    super::super::batch::is_pure_kind(kind)
        || matches!(
            kind,
            "decision.human"
                | "decision.agent"
                | "context.history"
                | "context.meeting"
                | "memory.load"
                | "ai.classify"
                | "jev.evaluate"
                | "wait.event"
                | "wait.timer"
        )
}

/// The one predicate for Rust lease retirement and pending recovery: without a
/// possible-dispatch marker, these kinds cannot have produced an unknown effect.
pub fn retry_safe_without_marker(kind: &str) -> bool {
    effect_free_kind(kind) || marker_owned_effect_kind(kind)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionFamily {
    Http,
    Mcp,
    Message,
}
impl ActionFamily {
    fn prefix(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Mcp => "mcp",
            Self::Message => "message",
        }
    }
}

/// Every non-success result of one action-owned step attempt.
#[derive(Debug)]
pub enum ActionStepOutcome<'a> {
    /// Failed before `dispatch_remote`: request, intent or (MCP) pre-reservation checks.
    /// Messaging also reports a publication refused while no marker exists this way.
    Preparation(&'a AppError),
    /// `dispatch_remote` failed: reservation refusal, ambiguity, provider or post-entry error.
    Dispatch(&'a AppError),
    ApprovalRequired,
    PossibleDispatchExists,
    /// A separately governed native publication cannot be acquired. This invocation sent nothing.
    PublicationUnavailable,
    Interrupted,
    /// MCP pre-reservation transport failure: nothing was reserved or sent.
    Unavailable,
    /// MCP pre-reservation discovery no longer matches the frozen tool contract.
    ContractChanged,
    /// A committed MCP receipt whose result reports `isError: true`.
    ToolError,
    /// Google Sheets reported `MissingRequiredClientCapability` / elicitation required (-32021).
    InteractionRequired,
    /// Google Sheets reported quota/rate-limit exhaustion (HTTP 429 / -32029).
    QuotaExceeded,
    /// Read-only Sheets MCP call failed after bounded retry without entering write reconciliation.
    ReadUnavailable,
    /// A read returned an unusable result. No write can require reconciliation.
    InvalidResult,
    /// Message admission refused at `MAX_MESSAGE_ACTIONS_PER_EXECUTION`; nothing was written.
    ActionLimit,
}

pub fn integration_pre_dispatch_failure(
    family: ActionFamily,
    failure: crate::application::integrations::PreDispatchFailure,
) -> WorkflowFailure {
    use crate::application::integrations::PreDispatchFailure as P;
    let (class, suffix) = match failure {
        P::Denied => (FailureClass::Terminal, "integration_denied"),
        P::Invalid => (FailureClass::Terminal, "integration_invalid"),
        P::ReconnectRequired => (FailureClass::Terminal, "integration_reconnect"),
        P::Configuration => (FailureClass::Terminal, "integration_configuration"),
        P::CatalogChanged => (FailureClass::Terminal, "integration_catalog_changed"),
        P::QuotaExceeded => (FailureClass::Terminal, "quota_exceeded"),
        P::AuthenticationRejected => (FailureClass::Terminal, "authentication_rejected"),
        P::Retry => (FailureClass::Retryable, "integration_retry"),
        P::Cancelled => (FailureClass::Retryable, "interrupted"),
    };
    WorkflowFailure {
        failure: StepFailure::new(
            class,
            FailureCode::parse(format!("{}.{suffix}", family.prefix()))
                .expect("bounded static failure code"),
            None,
        )
        .expect("bounded static failure"),
        safety: RetrySafety::SafeToRetry,
    }
}

pub fn action_step_failure(
    family: ActionFamily,
    outcome: ActionStepOutcome<'_>,
) -> WorkflowFailure {
    use ActionStepOutcome::*;
    use FailureClass::{Retryable, Terminal};
    if let Preparation(AppError::McpPreparationDeferred(at))
    | Dispatch(AppError::McpPreparationDeferred(at)) = outcome
    {
        return deferred(family.prefix(), *at);
    }
    if let Preparation(AppError::WorkflowGuard(violation))
    | Dispatch(AppError::WorkflowGuard(violation)) = outcome
    {
        return guard_step_failure(family.prefix(), violation);
    }
    if let Preparation(AppError::KnowledgeRelease {
        content,
        destination,
    })
    | Dispatch(AppError::KnowledgeRelease {
        content,
        destination,
    }) = outcome
    {
        return WorkflowFailure {
            failure: StepFailure::from_knowledge_refusal(
                crate::domain::workflow::KnowledgeRefusal {
                    content: *content,
                    destination: *destination,
                },
            ),
            safety: RetrySafety::SafeToRetry,
        };
    }
    if let Preparation(AppError::RequestAboveLevel { content, limit })
    | Dispatch(AppError::RequestAboveLevel { content, limit }) = outcome
    {
        return WorkflowFailure {
            failure: StepFailure::from_request_above_level(
                crate::domain::workflow::KnowledgeRefusal {
                    content: *content,
                    destination: *limit,
                },
            ),
            safety: RetrySafety::SafeToRetry,
        };
    }
    if let Preparation(AppError::InteractiveUnsupported) = outcome {
        return WorkflowFailure {
            failure: StepFailure::new(
                Terminal,
                FailureCode::parse(
                    crate::application::workflow::channel_call::INTERACTIVE_UNSUPPORTED,
                )
                .expect("static failure code"),
                None,
            )
            .expect("bounded static failure"),
            safety: RetrySafety::SafeToRetry,
        };
    }
    let (class, suffix) = match outcome {
        Preparation(AppError::Forbidden(reason))
            if matches!(family, ActionFamily::Mcp)
                && reason == crate::application::integrations::screening::REASON =>
        {
            (Terminal, "screening_blocked")
        }
        Preparation(AppError::McpAuthentication) if matches!(family, ActionFamily::Mcp) => {
            (Terminal, "authentication_rejected")
        }
        Preparation(
            AppError::NotFound(_) | AppError::BadRequest(_) | AppError::InvalidCredentials,
        ) => (Terminal, "rejected"),
        Preparation(_) | Dispatch(_) | PossibleDispatchExists => (Retryable, "unresolved"),
        ApprovalRequired => (Terminal, "approval_required"),
        PublicationUnavailable => (Terminal, "publication_unavailable"),
        Interrupted => (Retryable, "interrupted"),
        Unavailable => (Retryable, "unavailable"),
        ContractChanged => (Terminal, "contract_changed"),
        ToolError => (Terminal, "tool_error"),
        InteractionRequired => (Terminal, "interaction_required"),
        QuotaExceeded => (Terminal, "quota_exceeded"),
        ReadUnavailable => (Terminal, "unavailable"),
        InvalidResult => (Terminal, "invalid_result"),
        ActionLimit => (Terminal, "action_limit"),
    };
    let code = FailureCode::parse(format!("{}.{suffix}", family.prefix()))
        .expect("static action failure code");
    WorkflowFailure {
        failure: StepFailure::new(class, code, None).expect("bounded action failure"),
        safety: RetrySafety::SafeToRetry,
    }
}

pub(crate) fn deferred(prefix: &str, at: chrono::DateTime<chrono::Utc>) -> WorkflowFailure {
    let code =
        FailureCode::parse(format!("{prefix}.unavailable")).expect("static action failure code");
    WorkflowFailure {
        failure: StepFailure::new(FailureClass::Retryable, code, None)
            .expect("bounded action failure"),
        safety: RetrySafety::SafeToRetryAfter(at),
    }
}

/// A workflow guard refused the handler's own transaction. Most such refusals inside a handler
/// are fence-loss races (`... lost its fence`, `... requires a live fence`), so the step stays
/// retryable within its attempt budget, but typed and naming the guard rather than a generic
/// `*.unresolved` (fix-app 03, G1 r2). The transaction rolled back, so nothing was sent.
pub fn guard_step_failure(
    prefix: &str,
    violation: &crate::app_error::WorkflowGuardViolation,
) -> WorkflowFailure {
    let code =
        FailureCode::parse(format!("{prefix}.guard_violation")).expect("static guard failure code");
    WorkflowFailure {
        failure: StepFailure::new(
            FailureClass::Retryable,
            code,
            Some(format!("guard {}", violation.guard())),
        )
        .expect("bounded guard failure"),
        safety: RetrySafety::SafeToRetry,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_guard_error_action_handler_mapping_is_typed_bounded_and_retryable() {
        let error = AppError::WorkflowGuard(
            crate::application::app_error::WorkflowGuardViolation::from_constraint(
                "workflow_guard:check_workflow_fenced_completion",
                "forced",
            )
            .unwrap(),
        );
        for family in [ActionFamily::Http, ActionFamily::Mcp, ActionFamily::Message] {
            for outcome in [
                ActionStepOutcome::Preparation(&error),
                ActionStepOutcome::Dispatch(&error),
            ] {
                let failure = action_step_failure(family, outcome);
                assert_eq!(failure.failure.class(), FailureClass::Retryable);
                assert_eq!(
                    failure.failure.code().as_str(),
                    format!("{}.guard_violation", family.prefix())
                );
                assert_eq!(
                    failure.failure.diagnostic(),
                    Some("guard check_workflow_fenced_completion")
                );
                assert_eq!(failure.safety, RetrySafety::SafeToRetry);
            }
        }
    }

    fn code(family: ActionFamily, outcome: ActionStepOutcome<'_>) -> (String, FailureClass) {
        let failure = action_step_failure(family, outcome);
        assert_eq!(failure.safety, RetrySafety::SafeToRetry);
        (
            failure.failure.code().as_str().into(),
            failure.failure.class(),
        )
    }

    #[test]
    fn native_publication_contention_is_terminal_without_claiming_an_unknown_effect() {
        assert_eq!(
            code(ActionFamily::Mcp, ActionStepOutcome::PublicationUnavailable),
            ("mcp.publication_unavailable".into(), FailureClass::Terminal),
        );
    }

    #[test]
    fn workflow_action_failure_mapping_is_shared_and_never_claims_unknown() {
        use ActionStepOutcome::*;
        use FailureClass::{Retryable, Terminal};
        let not_found = AppError::NotFound("x".into());
        let bad = AppError::BadRequest("x".into());
        let conflict = AppError::Conflict("x".into());
        let database = AppError::Database("x".into());
        for family in [ActionFamily::Http, ActionFamily::Mcp] {
            let p = family.prefix();
            assert_eq!(
                code(family, Preparation(&not_found)),
                (format!("{p}.rejected"), Terminal)
            );
            assert_eq!(
                code(family, Preparation(&bad)),
                (format!("{p}.rejected"), Terminal)
            );
            assert_eq!(
                code(family, Preparation(&AppError::InvalidCredentials)),
                (format!("{p}.rejected"), Terminal)
            );
            assert_eq!(
                code(family, Preparation(&conflict)),
                (format!("{p}.unresolved"), Retryable)
            );
            assert_eq!(
                code(family, Preparation(&database)),
                (format!("{p}.unresolved"), Retryable)
            );
            // Only preparation errors may be rejected: dispatch errors can follow a marker.
            for error in [&not_found, &bad, &conflict] {
                assert_eq!(
                    code(family, Dispatch(error)),
                    (format!("{p}.unresolved"), Retryable)
                );
            }
            assert_eq!(
                code(family, ApprovalRequired),
                (format!("{p}.approval_required"), Terminal)
            );
            assert_eq!(
                code(family, PossibleDispatchExists),
                (format!("{p}.unresolved"), Retryable)
            );
            assert_eq!(
                code(family, Interrupted),
                (format!("{p}.interrupted"), Retryable)
            );
        }
        assert_eq!(
            code(ActionFamily::Mcp, Unavailable),
            ("mcp.unavailable".into(), Retryable)
        );
        assert_eq!(
            code(ActionFamily::Mcp, ContractChanged),
            ("mcp.contract_changed".into(), Terminal)
        );
        assert_eq!(
            code(ActionFamily::Mcp, ToolError),
            ("mcp.tool_error".into(), Terminal)
        );
        assert_eq!(
            code(ActionFamily::Message, ActionLimit),
            ("message.action_limit".into(), Terminal)
        );
        assert_eq!(
            code(ActionFamily::Message, Preparation(&bad)),
            ("message.rejected".into(), Terminal)
        );
        assert_eq!(
            code(ActionFamily::Message, ApprovalRequired),
            ("message.approval_required".into(), Terminal)
        );
    }

    #[test]
    fn workflow_action_marker_owned_kinds_are_exactly_the_action_service_owners() {
        // 04.11-D2 §5.2: messaging deliberately joins; its marker is the first publication write.
        for kind in [
            "http.request",
            "tool.call",
            "mcp.call",
            "message.send",
            "message.reply",
            "message.ask",
            "agent.run",
            "memory.save",
            "local_agent.run",
            "integration.request_connect",
            "integration.request_secret",
            "watch.skip_item",
            "learning.gather",
            "learning.apply",
        ] {
            assert!(marker_owned_effect_kind(kind));
        }
        for kind in ["memory.load", "context.history", "data.map"] {
            assert!(!marker_owned_effect_kind(kind), "{kind}");
        }
    }

    #[test]
    fn workflow_effect_free_kinds_are_exactly_the_reads_pure_waits_and_model_steps() {
        let unknown = ["workflow.call", "flow.repeat"];
        for kind in crate::application::workflow::registry::TYPES {
            let effect_free = effect_free_kind(kind);
            assert!(
                !(effect_free && marker_owned_effect_kind(kind)),
                "{kind} is in both sets"
            );
            assert_eq!(
                retry_safe_without_marker(kind),
                !unknown.contains(&kind),
                "{kind}"
            );
        }
        for kind in ["context.history", "ai.classify", "decision.agent"] {
            assert!(effect_free_kind(kind), "{kind}");
        }
    }
}
