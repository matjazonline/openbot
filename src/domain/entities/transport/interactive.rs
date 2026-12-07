//! Transport-neutral interactive cards and callback payloads.
//!
//! Nothing here imports Slack Block Kit, Microsoft Teams Adaptive Cards, or Meta WhatsApp DTOs.
//! Every provider adapter renders an [`InteractivePrompt`] into its own wire format and decodes
//! user button clicks back into an [`InteractiveCallback`].

use std::{collections::HashSet, fmt, str::FromStr};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    ChannelBindingId, ExternalMessageKey, ExternalThreadKey, InstallationId, InvalidTransportValue,
    QualifiedIdentity, TransportKind, stored_enum, uuid_id,
};

pub const MAX_INTERACTIVE_TITLE_BYTES: usize = 150;
pub const MAX_INTERACTIVE_SUMMARY_BYTES: usize = 3_000;
pub const MAX_INTERACTIVE_METADATA_PAIRS: usize = 12;
pub const MAX_INTERACTIVE_METADATA_KEY_BYTES: usize = 64;
pub const MAX_INTERACTIVE_METADATA_VALUE_BYTES: usize = 256;
pub const MAX_INTERACTIVE_ACTIONS: usize = 10;
pub const MAX_INTERACTIVE_ACTION_ID_BYTES: usize = 128;
pub const MAX_INTERACTIVE_ACTION_LABEL_BYTES: usize = 75;
pub const MAX_INTERACTIVE_CALLBACK_NOTE_BYTES: usize = 4_096;
pub const MAX_INTERACTIVE_CORRELATION_ID_BYTES: usize = 128;
pub const MAX_INTERACTIVE_SETTLED_SUMMARY_BYTES: usize = 512;

/// Payload version frozen onto binding-attributed interactive card refresh deliveries.
pub const CHAT_CARD_REFRESH_PAYLOAD_VERSION: u16 = 1;

uuid_id!(InteractivePromptId);

stored_enum! {
    /// What product flow originated an interactive card.
    InteractivePromptKind as "interactive prompt kind" {
        HumanDecision => "human_decision",
        ActionApproval => "action_approval",
        ConnectAppCard => "connect_app_card",
    }
}

impl InteractivePromptKind {
    pub const fn requires_decision_binding(self) -> bool {
        matches!(self, Self::HumanDecision | Self::ActionApproval)
    }
}

stored_enum! {
    /// Visual emphasis for an interactive action button.
    InteractiveActionStyle as "interactive action style" {
        Primary => "primary",
        Danger => "danger",
        Secondary => "secondary",
    }
}

stored_enum! {
    /// Lifecycle state of a posted interactive prompt on one bound channel.
    InteractivePromptDeliveryStatus as "interactive prompt delivery status" {
        Active => "active",
        Updated => "updated",
        Closed => "closed",
    }
}

stored_enum! {
    /// Append-only audit outcome for an inbound interactive callback attempt.
    InteractiveCallbackAuditOutcome as "interactive callback audit outcome" {
        Settled => "settled",
        AlreadySettled => "already_settled",
        Replayed => "replayed",
        UnlinkedActor => "unlinked_actor",
        UnauthorizedActor => "unauthorized_actor",
        InactiveBinding => "inactive_binding",
        PromptNotFound => "prompt_not_found",
        InvalidAction => "invalid_action",
        StalePrompt => "stale_prompt",
        ConnectAppAcknowledged => "connect_app_acknowledged",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InteractiveValidationError {
    #[error("interactive {field} cannot be blank")]
    Blank { field: &'static str },
    #[error("interactive {field} is {actual} bytes, exceeding the {max}-byte limit")]
    TooLarge {
        field: &'static str,
        actual: usize,
        max: usize,
    },
    #[error("interactive {field} has {actual} entries, exceeding the {max}-entry limit")]
    TooMany {
        field: &'static str,
        actual: usize,
        max: usize,
    },
    #[error("interactive {field} contains invalid characters")]
    InvalidCharacters { field: &'static str },
    #[error("interactive prompt must declare at least one action")]
    EmptyActions,
    #[error("interactive prompt declares duplicate action_id '{0}'")]
    DuplicateActionId(String),
    #[error("interactive prompt of kind '{0}' requires a decision binding")]
    MissingDecisionBinding(InteractivePromptKind),
    #[error("interactive prompt of kind '{0}' cannot carry a decision binding")]
    UnexpectedDecisionBinding(InteractivePromptKind),
    #[error("interactive decision expected_revision must be positive")]
    InvalidDecisionRevision,
    #[error("interactive decision expected_artifact must be 64 lowercase hex characters")]
    InvalidDecisionArtifact,
}

fn validate_bounded_text(
    field: &'static str,
    value: &str,
    max_bytes: usize,
) -> Result<(), InteractiveValidationError> {
    if value.trim().is_empty() {
        return Err(InteractiveValidationError::Blank { field });
    }
    if value.len() > max_bytes {
        return Err(InteractiveValidationError::TooLarge {
            field,
            actual: value.len(),
            max: max_bytes,
        });
    }
    Ok(())
}

fn validate_ascii_token(
    field: &'static str,
    value: &str,
    max_bytes: usize,
) -> Result<(), InteractiveValidationError> {
    if value.is_empty() {
        return Err(InteractiveValidationError::Blank { field });
    }
    if value.len() > max_bytes {
        return Err(InteractiveValidationError::TooLarge {
            field,
            actual: value.len(),
            max: max_bytes,
        });
    }
    if !value.bytes().all(|b| (33..=126).contains(&b)) {
        return Err(InteractiveValidationError::InvalidCharacters { field });
    }
    Ok(())
}

/// One key/value display field rendered alongside a prompt summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractiveMetadataPair {
    pub key: String,
    pub value: String,
}

impl InteractiveMetadataPair {
    pub fn parse(
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<Self, InteractiveValidationError> {
        let pair = Self {
            key: key.into(),
            value: value.into(),
        };
        pair.validate()?;
        Ok(pair)
    }

    pub fn validate(&self) -> Result<(), InteractiveValidationError> {
        validate_bounded_text(
            "metadata.key",
            &self.key,
            MAX_INTERACTIVE_METADATA_KEY_BYTES,
        )?;
        validate_bounded_text(
            "metadata.value",
            &self.value,
            MAX_INTERACTIVE_METADATA_VALUE_BYTES,
        )?;
        Ok(())
    }
}

/// One typed button on an [`InteractivePrompt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractiveAction {
    pub action_id: String,
    pub label: String,
    pub style: InteractiveActionStyle,
    pub confirm_required: bool,
}

impl InteractiveAction {
    pub fn parse(
        action_id: impl Into<String>,
        label: impl Into<String>,
        style: InteractiveActionStyle,
        confirm_required: bool,
    ) -> Result<Self, InteractiveValidationError> {
        let action = Self {
            action_id: action_id.into(),
            label: label.into(),
            style,
            confirm_required,
        };
        action.validate()?;
        Ok(action)
    }

    pub fn validate(&self) -> Result<(), InteractiveValidationError> {
        validate_ascii_token(
            "action.action_id",
            &self.action_id,
            MAX_INTERACTIVE_ACTION_ID_BYTES,
        )?;
        validate_bounded_text(
            "action.label",
            &self.label,
            MAX_INTERACTIVE_ACTION_LABEL_BYTES,
        )?;
        Ok(())
    }
}

/// Immutable workflow decision identity frozen onto an approval card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractiveDecisionBinding {
    pub decision_id: Uuid,
    pub expected_revision: i64,
    pub expected_artifact: String,
}

impl InteractiveDecisionBinding {
    pub fn parse(
        decision_id: Uuid,
        expected_revision: i64,
        expected_artifact: impl Into<String>,
    ) -> Result<Self, InteractiveValidationError> {
        let binding = Self {
            decision_id,
            expected_revision,
            expected_artifact: expected_artifact.into(),
        };
        binding.validate()?;
        Ok(binding)
    }

    pub fn validate(&self) -> Result<(), InteractiveValidationError> {
        if self.expected_revision <= 0 {
            return Err(InteractiveValidationError::InvalidDecisionRevision);
        }
        if self.expected_artifact.len() != 64
            || !self
                .expected_artifact
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(InteractiveValidationError::InvalidDecisionArtifact);
        }
        Ok(())
    }
}

/// A transport-neutral interactive card posted to one or more bound channels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractivePrompt {
    pub prompt_id: InteractivePromptId,
    pub kind: InteractivePromptKind,
    pub title: String,
    pub summary_markdown: String,
    pub metadata: Vec<InteractiveMetadataPair>,
    pub actions: Vec<InteractiveAction>,
    pub decision_binding: Option<InteractiveDecisionBinding>,
}

impl InteractivePrompt {
    pub fn parse(
        prompt_id: InteractivePromptId,
        kind: InteractivePromptKind,
        title: impl Into<String>,
        summary_markdown: impl Into<String>,
        metadata: Vec<InteractiveMetadataPair>,
        actions: Vec<InteractiveAction>,
        decision_binding: Option<InteractiveDecisionBinding>,
    ) -> Result<Self, InteractiveValidationError> {
        let prompt = Self {
            prompt_id,
            kind,
            title: title.into(),
            summary_markdown: summary_markdown.into(),
            metadata,
            actions,
            decision_binding,
        };
        prompt.validate()?;
        Ok(prompt)
    }

    pub fn validate(&self) -> Result<(), InteractiveValidationError> {
        validate_bounded_text("title", &self.title, MAX_INTERACTIVE_TITLE_BYTES)?;
        validate_bounded_text(
            "summary_markdown",
            &self.summary_markdown,
            MAX_INTERACTIVE_SUMMARY_BYTES,
        )?;
        if self.metadata.len() > MAX_INTERACTIVE_METADATA_PAIRS {
            return Err(InteractiveValidationError::TooMany {
                field: "metadata",
                actual: self.metadata.len(),
                max: MAX_INTERACTIVE_METADATA_PAIRS,
            });
        }
        for pair in &self.metadata {
            pair.validate()?;
        }
        if self.actions.is_empty() {
            return Err(InteractiveValidationError::EmptyActions);
        }
        if self.actions.len() > MAX_INTERACTIVE_ACTIONS {
            return Err(InteractiveValidationError::TooMany {
                field: "actions",
                actual: self.actions.len(),
                max: MAX_INTERACTIVE_ACTIONS,
            });
        }
        let mut seen = HashSet::with_capacity(self.actions.len());
        for action in &self.actions {
            action.validate()?;
            if !seen.insert(action.action_id.as_str()) {
                return Err(InteractiveValidationError::DuplicateActionId(
                    action.action_id.clone(),
                ));
            }
        }
        match (
            self.kind.requires_decision_binding(),
            &self.decision_binding,
        ) {
            (true, Some(binding)) => binding.validate()?,
            (true, None) => {
                return Err(InteractiveValidationError::MissingDecisionBinding(
                    self.kind,
                ));
            }
            (false, None) => {}
            (false, Some(_)) => {
                return Err(InteractiveValidationError::UnexpectedDecisionBinding(
                    self.kind,
                ));
            }
        }
        Ok(())
    }
}

/// A verified interactive button click normalized by a provider decoder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractiveCallback {
    pub company_id: Uuid,
    pub installation_id: Option<InstallationId>,
    pub actor_identity: QualifiedIdentity,
    pub binding_id: ChannelBindingId,
    pub external_message_key: ExternalMessageKey,
    pub prompt_id: InteractivePromptId,
    pub action_id: String,
    pub note: Option<String>,
    pub callback_correlation_id: String,
}

impl InteractiveCallback {
    pub fn validate(&self) -> Result<(), InteractiveValidationError> {
        validate_ascii_token(
            "callback.action_id",
            &self.action_id,
            MAX_INTERACTIVE_ACTION_ID_BYTES,
        )?;
        validate_ascii_token(
            "callback.callback_correlation_id",
            &self.callback_correlation_id,
            MAX_INTERACTIVE_CORRELATION_ID_BYTES,
        )?;
        if let Some(note) = &self.note
            && note.len() > MAX_INTERACTIVE_CALLBACK_NOTE_BYTES
        {
            return Err(InteractiveValidationError::TooLarge {
                field: "callback.note",
                actual: note.len(),
                max: MAX_INTERACTIVE_CALLBACK_NOTE_BYTES,
            });
        }
        Ok(())
    }
}

/// Persisted mapping between an interactive prompt and one bound channel's posted message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractivePromptDelivery {
    pub company_id: Uuid,
    pub prompt_id: InteractivePromptId,
    pub binding_id: ChannelBindingId,
    pub transport: TransportKind,
    pub prompt_kind: InteractivePromptKind,
    pub decision_binding: Option<InteractiveDecisionBinding>,
    pub external_thread_key: Option<ExternalThreadKey>,
    pub external_message_key: ExternalMessageKey,
    pub status: InteractivePromptDeliveryStatus,
    pub settled_summary: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Frozen part payload for binding-attributed interactive card refresh deliveries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractiveCardRefreshPayload {
    pub prompt_id: InteractivePromptId,
    pub binding_id: ChannelBindingId,
    pub installation_id: Option<InstallationId>,
    pub external_thread_key: Option<ExternalThreadKey>,
    pub external_message_key: ExternalMessageKey,
    pub status: InteractivePromptDeliveryStatus,
    pub settled_summary: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::transport::{IdentityNamespace, IdentitySubject};

    fn valid_artifact() -> String {
        "a".repeat(64)
    }

    fn approve_action() -> InteractiveAction {
        InteractiveAction::parse("approve", "Approve", InteractiveActionStyle::Primary, false)
            .unwrap()
    }

    #[test]
    fn chat_transport_domain_interactive_enums_round_trip() {
        for kind in InteractivePromptKind::ALL {
            assert_eq!(InteractivePromptKind::from_str(kind.as_str()), Ok(*kind));
            assert_eq!(
                serde_json::to_string(kind).unwrap(),
                format!("\"{}\"", kind.as_str())
            );
        }
        for style in InteractiveActionStyle::ALL {
            assert_eq!(InteractiveActionStyle::from_str(style.as_str()), Ok(*style));
        }
        for status in InteractivePromptDeliveryStatus::ALL {
            assert_eq!(
                InteractivePromptDeliveryStatus::from_str(status.as_str()),
                Ok(*status)
            );
        }
        for outcome in InteractiveCallbackAuditOutcome::ALL {
            assert_eq!(
                InteractiveCallbackAuditOutcome::from_str(outcome.as_str()),
                Ok(*outcome)
            );
            assert_eq!(
                serde_json::to_string(outcome).unwrap(),
                format!("\"{}\"", outcome.as_str())
            );
        }
    }

    #[test]
    fn chat_transport_domain_interactive_prompt_validation_enforces_bounds_and_bindings() {
        let decision_binding =
            InteractiveDecisionBinding::parse(Uuid::new_v4(), 1, valid_artifact()).unwrap();
        let prompt = InteractivePrompt::parse(
            InteractivePromptId::random(),
            InteractivePromptKind::HumanDecision,
            "Approve release",
            "Please review and approve.",
            vec![InteractiveMetadataPair::parse("Env", "Production").unwrap()],
            vec![
                approve_action(),
                InteractiveAction::parse("reject", "Reject", InteractiveActionStyle::Danger, true)
                    .unwrap(),
            ],
            Some(decision_binding.clone()),
        );
        assert!(prompt.is_ok());

        // Missing decision binding for HumanDecision
        assert!(matches!(
            InteractivePrompt::parse(
                InteractivePromptId::random(),
                InteractivePromptKind::HumanDecision,
                "Approve",
                "Body",
                vec![],
                vec![approve_action()],
                None,
            ),
            Err(InteractiveValidationError::MissingDecisionBinding(
                InteractivePromptKind::HumanDecision
            ))
        ));

        // Unexpected decision binding for ConnectAppCard
        assert!(matches!(
            InteractivePrompt::parse(
                InteractivePromptId::random(),
                InteractivePromptKind::ConnectAppCard,
                "Connect app",
                "Click to connect.",
                vec![],
                vec![approve_action()],
                Some(decision_binding.clone()),
            ),
            Err(InteractiveValidationError::UnexpectedDecisionBinding(
                InteractivePromptKind::ConnectAppCard
            ))
        ));

        // Duplicate action_id rejected
        assert!(matches!(
            InteractivePrompt::parse(
                InteractivePromptId::random(),
                InteractivePromptKind::HumanDecision,
                "Approve",
                "Body",
                vec![],
                vec![approve_action(), approve_action()],
                Some(decision_binding.clone()),
            ),
            Err(InteractiveValidationError::DuplicateActionId(_))
        ));

        // Empty actions rejected
        assert!(matches!(
            InteractivePrompt::parse(
                InteractivePromptId::random(),
                InteractivePromptKind::ConnectAppCard,
                "Connect",
                "Body",
                vec![],
                vec![],
                None,
            ),
            Err(InteractiveValidationError::EmptyActions)
        ));

        // Oversized title rejected
        assert!(matches!(
            InteractivePrompt::parse(
                InteractivePromptId::random(),
                InteractivePromptKind::ConnectAppCard,
                "x".repeat(MAX_INTERACTIVE_TITLE_BYTES + 1),
                "Body",
                vec![],
                vec![approve_action()],
                None,
            ),
            Err(InteractiveValidationError::TooLarge { field: "title", .. })
        ));

        // Non-positive revision and invalid artifact hex rejected
        assert!(matches!(
            InteractiveDecisionBinding::parse(Uuid::new_v4(), 0, valid_artifact()),
            Err(InteractiveValidationError::InvalidDecisionRevision)
        ));
        assert!(matches!(
            InteractiveDecisionBinding::parse(Uuid::new_v4(), 1, "Z".repeat(64)),
            Err(InteractiveValidationError::InvalidDecisionArtifact)
        ));
    }

    #[test]
    fn chat_transport_domain_interactive_callback_validation_enforces_bounds() {
        let mut cb = InteractiveCallback {
            company_id: Uuid::new_v4(),
            installation_id: Some(InstallationId::random()),
            actor_identity: QualifiedIdentity::new(
                TransportKind::Slack,
                IdentityNamespace::parse("T12345").unwrap(),
                IdentitySubject::parse("U12345").unwrap(),
            ),
            binding_id: ChannelBindingId::random(),
            external_message_key: ExternalMessageKey::parse("1700000000.000100").unwrap(),
            prompt_id: InteractivePromptId::random(),
            action_id: "approve".into(),
            note: Some("Looks good".into()),
            callback_correlation_id: "cb-001".into(),
        };
        assert!(cb.validate().is_ok());

        cb.action_id = "bad action".into();
        assert!(matches!(
            cb.validate(),
            Err(InteractiveValidationError::InvalidCharacters {
                field: "callback.action_id"
            })
        ));
        cb.action_id = "approve".into();
        cb.note = Some("n".repeat(MAX_INTERACTIVE_CALLBACK_NOTE_BYTES + 1));
        assert!(matches!(
            cb.validate(),
            Err(InteractiveValidationError::TooLarge {
                field: "callback.note",
                ..
            })
        ));
    }
}
