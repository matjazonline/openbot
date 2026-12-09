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
pub const MAX_INTERACTIVE_ACTION_URL_BYTES: usize = 1_024;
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
        RequestSecretCard => "request_secret_card",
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
    #[error(
        "interactive action_url must target an OpenBots HTTPS or relative /ui/profile/vault/ path"
    )]
    InvalidActionUrl,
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

/// A card's link is a path on this application, never a URL: external renderers join it with
/// the configured public origin, so no card can point anywhere else (finding 02 #3).
fn validate_safe_action_url(value: &str) -> Result<(), InteractiveValidationError> {
    if value.is_empty() {
        return Err(InteractiveValidationError::Blank {
            field: "action.action_url",
        });
    }
    if value.len() > MAX_INTERACTIVE_ACTION_URL_BYTES {
        return Err(InteractiveValidationError::TooLarge {
            field: "action.action_url",
            actual: value.len(),
            max: MAX_INTERACTIVE_ACTION_URL_BYTES,
        });
    }
    if !value.bytes().all(|b| (33..=126).contains(&b)) {
        return Err(InteractiveValidationError::InvalidCharacters {
            field: "action.action_url",
        });
    }
    let path = value.split(['?', '#']).next().unwrap_or_default();
    if !value.starts_with("/ui/profile/vault/")
        || value.starts_with("//")
        || value.contains('\\')
        || path
            .split('/')
            .any(|segment| segment == ".." || segment == ".")
        || path.contains("//")
        // Vault paths need no escapes, so an encoded dot or slash in the path is refused
        // outright (FC-P02-S2).
        || path.contains('%')
    {
        return Err(InteractiveValidationError::InvalidActionUrl);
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
    /// Optional OpenBots authenticated HTTPS/relative URL (`/ui/profile/vault/...`) opened
    /// directly by link-button cards (`ConnectAppCard`, `RequestSecretCard`) so credentials
    /// never pass through external chat platforms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_url: Option<String>,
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
            action_url: None,
        };
        action.validate()?;
        Ok(action)
    }

    pub fn parse_link(
        action_id: impl Into<String>,
        label: impl Into<String>,
        style: InteractiveActionStyle,
        action_url: impl Into<String>,
    ) -> Result<Self, InteractiveValidationError> {
        let action = Self {
            action_id: action_id.into(),
            label: label.into(),
            style,
            confirm_required: false,
            action_url: Some(action_url.into()),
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
        if let Some(url) = &self.action_url {
            validate_safe_action_url(url)?;
        }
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

    /// Builds a validated [`InteractivePromptKind::ConnectAppCard`] directing a member to
    /// OpenBots' authenticated `/ui/profile/vault/connect` consent screen.
    pub fn connect_app_card(spec: &ConnectAppCardSpec) -> Result<Self, InteractiveValidationError> {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("company_id", &spec.company_id.to_string());
        query.append_pair("app", &spec.app_slug);
        query.append_pair("destination", &spec.destination_origin);
        if !spec.scopes.is_empty() {
            query.append_pair("scopes", &spec.scopes.join(" "));
        }
        if let Some(proposal_id) = spec.proposal_id {
            query.append_pair("proposal_id", &proposal_id.to_string());
        }
        if let Some(run_id) = spec.run_id {
            query.append_pair("run_id", &run_id.to_string());
        }
        if let Some(correlation) = spec.correlation.as_deref().filter(|s| !s.trim().is_empty()) {
            query.append_pair("correlation", correlation);
        }
        let action_url = format!("/ui/profile/vault/connect?{}", query.finish());

        let mut metadata = vec![
            InteractiveMetadataPair::parse("Company", &spec.company_name)?,
            InteractiveMetadataPair::parse("App", &spec.app_display_name)?,
            InteractiveMetadataPair::parse("Destination", &spec.destination_origin)?,
        ];
        if !spec.scopes.is_empty() {
            metadata.push(InteractiveMetadataPair::parse(
                "Scopes",
                spec.scopes.join(", "),
            )?);
        }
        if let Some(run_id) = spec.run_id {
            metadata.push(InteractiveMetadataPair::parse(
                "Workflow Run",
                run_id.to_string(),
            )?);
        }

        let summary = format!(
            "Connect **{}** for **{}** at `{}` to continue. Review requested permissions on OpenBots' authenticated consent page.",
            spec.app_display_name, spec.company_name, spec.destination_origin
        );
        let action_label = format!("Connect {}", spec.app_display_name);
        let label = if action_label.len() > MAX_INTERACTIVE_ACTION_LABEL_BYTES {
            "Connect app".to_string()
        } else {
            action_label
        };

        Self::parse(
            spec.prompt_id,
            InteractivePromptKind::ConnectAppCard,
            format!("Connect {}", spec.app_display_name),
            summary,
            metadata,
            vec![InteractiveAction::parse_link(
                "connect_app",
                label,
                InteractiveActionStyle::Primary,
                action_url,
            )?],
            None,
        )
    }

    /// Builds a validated [`InteractivePromptKind::RequestSecretCard`] directing a member to
    /// OpenBots' authenticated `/ui/profile/vault/request-secret` HTTPS page so credentials never
    /// enter chat transcripts or model context.
    pub fn request_secret_card(
        spec: &RequestSecretCardSpec,
    ) -> Result<Self, InteractiveValidationError> {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("company_id", &spec.company_id.to_string());
        query.append_pair("key", &spec.secret_key);
        query.append_pair("app", &spec.auth_app);
        query.append_pair("label", &spec.credential_label);
        query.append_pair("destination", &spec.destination_origin);
        if let Some(proposal_id) = spec.proposal_id {
            query.append_pair("proposal_id", &proposal_id.to_string());
        }
        if let Some(run_id) = spec.run_id {
            query.append_pair("run_id", &run_id.to_string());
        }
        if let Some(correlation) = spec.correlation.as_deref().filter(|s| !s.trim().is_empty()) {
            query.append_pair("correlation", correlation);
        }
        let action_url = format!("/ui/profile/vault/request-secret?{}", query.finish());

        let mut metadata = vec![
            InteractiveMetadataPair::parse("Company", &spec.company_name)?,
            InteractiveMetadataPair::parse("Credential", &spec.credential_label)?,
            InteractiveMetadataPair::parse("Destination", &spec.destination_origin)?,
        ];
        if let Some(run_id) = spec.run_id {
            metadata.push(InteractiveMetadataPair::parse(
                "Workflow Run",
                run_id.to_string(),
            )?);
        }

        let summary = format!(
            "**{}** needs **{}** for `{}`. Enter this secret only on OpenBots' authenticated HTTPS vault page — never paste credentials into chat.",
            spec.company_name, spec.credential_label, spec.destination_origin
        );

        Self::parse(
            spec.prompt_id,
            InteractivePromptKind::RequestSecretCard,
            format!("Provide credential: {}", spec.credential_label),
            summary,
            metadata,
            vec![InteractiveAction::parse_link(
                "provide_secret",
                "Open secure vault form",
                InteractiveActionStyle::Primary,
                action_url,
            )?],
            None,
        )
    }

    /// Encodes a validated `ConnectAppCard` or `RequestSecretCard` into the canonical JSON
    /// envelope stored in an outbound agent/system thread message so `/ui` Mailbox and Rooms
    /// render it natively as a server-rendered HTMX card fragment.
    ///
    /// No production caller: cards come from a trusted prompt-delivery record, never a message
    /// body (finding 02 #3). `plan/fix-connections/02` wires the trusted producer.
    pub fn encode_in_app_card(&self) -> Result<String, InteractiveValidationError> {
        self.validate()?;
        if !matches!(
            self.kind,
            InteractivePromptKind::ConnectAppCard | InteractivePromptKind::RequestSecretCard
        ) {
            return Err(InteractiveValidationError::InvalidActionUrl);
        }
        serde_json::to_string(&serde_json::json!({
            "openbot_interactive_card_v1": self,
        }))
        .map_err(|_| InteractiveValidationError::InvalidActionUrl)
    }

    /// Decodes and strictly validates an in-app `ConnectAppCard` or `RequestSecretCard` envelope
    /// from an outbound agent/system message body. Returns `None` for ordinary text or invalid
    /// payloads.
    ///
    /// No production caller: cards come from a trusted prompt-delivery record, never a message
    /// body (finding 02 #3). `plan/fix-connections/02` wires the trusted producer.
    pub fn decode_in_app_card(body: &str) -> Option<Self> {
        let trimmed = body.trim();
        if !trimmed.starts_with('{') || !trimmed.contains("\"openbot_interactive_card_v1\"") {
            return None;
        }
        let value: serde_json::Value = serde_json::from_str(trimmed).ok()?;
        let obj = value.as_object()?;
        if obj.len() != 1 {
            return None;
        }
        let prompt: Self =
            serde_json::from_value(obj.get("openbot_interactive_card_v1")?.clone()).ok()?;
        if !matches!(
            prompt.kind,
            InteractivePromptKind::ConnectAppCard | InteractivePromptKind::RequestSecretCard
        ) {
            return None;
        }
        prompt.validate().ok()?;
        Some(prompt)
    }
}

/// Non-secret specification for an in-chat `ConnectAppCard`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectAppCardSpec {
    pub prompt_id: InteractivePromptId,
    pub company_id: Uuid,
    pub company_name: String,
    pub app_slug: String,
    pub app_display_name: String,
    pub destination_origin: String,
    pub scopes: Vec<String>,
    pub proposal_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub correlation: Option<String>,
}

/// Non-secret specification for an in-chat `RequestSecretCard` (`request_secret` flow).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestSecretCardSpec {
    pub prompt_id: InteractivePromptId,
    pub company_id: Uuid,
    pub company_name: String,
    pub secret_key: String,
    pub auth_app: String,
    pub credential_label: String,
    pub destination_origin: String,
    pub proposal_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub correlation: Option<String>,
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

    /// Finding 02 #3: a card link is a path on this application. A link to any other host, a
    /// scheme-relative link, and paths that climb or hide a separator are refused.
    #[test]
    fn card_links_are_application_paths_only() {
        for accepted in [
            "/ui/profile/vault/connect?company_id=1&app=github-read_only",
            "/ui/profile/vault/request-secret?label=Stripe%20key",
        ] {
            assert_eq!(validate_safe_action_url(accepted), Ok(()), "{accepted}");
        }
        for refused in [
            "https://evil.example/ui/profile/vault/request-secret?label=Stripe",
            "https://app.openbots.example/ui/profile/vault/connect",
            "//evil.example/ui/profile/vault/connect",
            "/ui/profile/vault/../../admin",
            "/ui/profile/vault/./connect",
            "/ui/profile/vault//evil.example",
            "/ui/profile/vault/\\evil.example",
            "/ui/profile/vault/%2e%2e/%2E%2E/admin",
            "/ui/profile/vault/%2fevil.example",
            "/ui/other",
            "javascript:alert(1)",
        ] {
            assert_eq!(
                validate_safe_action_url(refused),
                Err(InteractiveValidationError::InvalidActionUrl),
                "{refused}"
            );
        }
    }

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
