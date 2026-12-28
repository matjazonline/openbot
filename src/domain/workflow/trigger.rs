//! Workflow trigger contracts: message admission rules (p08 D1.2) and the unified trigger domain
//! model spanning inbound messages, schedules, signed webhooks, and diff-gated change-watchers
//! (plan/.archive/07-external-event-triggers 01A).

use crate::domain::entities::transport::RecipientRole;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// The most bindings with a message trigger one channel may have active at once, so the
/// admission work one accepted message causes stays bounded (p08 D1.2).
pub const MAX_MESSAGE_BINDINGS_PER_CHANNEL: i64 = 8;

/// Maximum UTF-8 byte length of a [`TriggerSlug`].
pub const MAX_TRIGGER_SLUG_BYTES: usize = 64;
/// Maximum UTF-8 byte length of a [`TriggerConnectionSlug`].
pub const MAX_TRIGGER_CONNECTION_SLUG_BYTES: usize = 128;
/// Maximum UTF-8 byte length of a [`TriggerOperationName`].
pub const MAX_TRIGGER_OPERATION_NAME_BYTES: usize = 256;

/// Unified workflow trigger source kind across all admission paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowTriggerKind {
    Message,
    Schedule,
    Webhook,
    ChangeWatch,
    #[serde(rename = "meeting.completed")]
    MeetingCompleted,
}

impl WorkflowTriggerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Schedule => "schedule",
            Self::Webhook => "webhook",
            Self::ChangeWatch => "change_watch",
            Self::MeetingCompleted => "meeting.completed",
        }
    }

    pub const fn is_external(self) -> bool {
        matches!(self, Self::Webhook | Self::ChangeWatch)
    }
}

impl fmt::Display for WorkflowTriggerKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for WorkflowTriggerKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "message" => Ok(Self::Message),
            "schedule" => Ok(Self::Schedule),
            "webhook" => Ok(Self::Webhook),
            "change_watch" => Ok(Self::ChangeWatch),
            "meeting.completed" => Ok(Self::MeetingCompleted),
            other => Err(format!("unknown workflow trigger kind {other}")),
        }
    }
}

/// Lifecycle state shared by `workflow_webhook_triggers` and `workflow_change_watchers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalTriggerStatus {
    Active,
    Paused,
    ErrorBackoff,
}

impl ExternalTriggerStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::ErrorBackoff => "error_backoff",
        }
    }
}

impl fmt::Display for ExternalTriggerStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ExternalTriggerStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "active" => Ok(Self::Active),
            "paused" => Ok(Self::Paused),
            "error_backoff" => Ok(Self::ErrorBackoff),
            other => Err(format!("unknown external trigger status {other}")),
        }
    }
}

/// Supported signature verification schemes for signed inbound webhook triggers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookVerifierKind {
    StandardWebhooksV1,
    StripeV1,
    #[serde(rename = "github_sha256")]
    GitHubSha256,
    LinearSha256,
    GenericHmacSha256,
}

impl WebhookVerifierKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StandardWebhooksV1 => "standard_webhooks_v1",
            Self::StripeV1 => "stripe_v1",
            Self::GitHubSha256 => "github_sha256",
            Self::LinearSha256 => "linear_sha256",
            Self::GenericHmacSha256 => "generic_hmac_sha256",
        }
    }
}

impl fmt::Display for WebhookVerifierKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for WebhookVerifierKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "standard_webhooks_v1" => Ok(Self::StandardWebhooksV1),
            "stripe_v1" => Ok(Self::StripeV1),
            "github_sha256" => Ok(Self::GitHubSha256),
            "linear_sha256" => Ok(Self::LinearSha256),
            "generic_hmac_sha256" => Ok(Self::GenericHmacSha256),
            other => Err(format!("unknown webhook verifier kind {other}")),
        }
    }
}

/// Approved external integration source kind for a change-watcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeWatchSourceKind {
    HttpOperation,
    McpTool,
    ConnectedAppEvent,
}

impl ChangeWatchSourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HttpOperation => "http_operation",
            Self::McpTool => "mcp_tool",
            Self::ConnectedAppEvent => "connected_app_event",
        }
    }
}

impl fmt::Display for ChangeWatchSourceKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ChangeWatchSourceKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "http_operation" => Ok(Self::HttpOperation),
            "mcp_tool" => Ok(Self::McpTool),
            "connected_app_event" => Ok(Self::ConnectedAppEvent),
            other => Err(format!("unknown change-watch source kind {other}")),
        }
    }
}

/// Deterministic diffing mode for a change-watcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeWatchDiffModeKind {
    WholeSnapshotHash,
    ItemCollection,
}

impl ChangeWatchDiffModeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WholeSnapshotHash => "whole_snapshot_hash",
            Self::ItemCollection => "item_collection",
        }
    }
}

impl fmt::Display for ChangeWatchDiffModeKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ChangeWatchDiffModeKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "whole_snapshot_hash" => Ok(Self::WholeSnapshotHash),
            "item_collection" => Ok(Self::ItemCollection),
            other => Err(format!("unknown change-watch diff mode {other}")),
        }
    }
}

/// Validation failure for trigger slug, connection slug, or operation name newtypes.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TriggerSlugError {
    #[error(
        "trigger slug must be 1..={MAX_TRIGGER_SLUG_BYTES} lowercase ASCII letters, digits, '-' or '_' starting and ending with a letter or digit"
    )]
    InvalidTriggerSlug,
    #[error(
        "connection slug must be 1..={MAX_TRIGGER_CONNECTION_SLUG_BYTES} lowercase ASCII letters, digits, '.', '-' or '_' starting and ending with a letter or digit"
    )]
    InvalidConnectionSlug,
    #[error(
        "operation name must be 1..={MAX_TRIGGER_OPERATION_NAME_BYTES} non-blank bytes with no control characters"
    )]
    InvalidOperationName,
}

fn is_lower_alnum(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

/// Company-unique portable slug for a webhook trigger or change-watcher.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct TriggerSlug(String);

impl TriggerSlug {
    pub fn parse(value: impl AsRef<str>) -> Result<Self, TriggerSlugError> {
        let value = value.as_ref();
        let bytes = value.as_bytes();
        let valid = !bytes.is_empty()
            && bytes.len() <= MAX_TRIGGER_SLUG_BYTES
            && is_lower_alnum(bytes[0])
            && is_lower_alnum(bytes[bytes.len() - 1])
            && bytes
                .iter()
                .all(|&b| is_lower_alnum(b) || b == b'-' || b == b'_');
        if !valid {
            return Err(TriggerSlugError::InvalidTriggerSlug);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TriggerSlug {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for TriggerSlug {
    type Err = TriggerSlugError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl<'de> Deserialize<'de> for TriggerSlug {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(decoder)?;
        Self::parse(raw).map_err(serde::de::Error::custom)
    }
}

/// Portable connection slug referenced by a change-watcher (HTTP, MCP, or connected app).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct TriggerConnectionSlug(String);

impl TriggerConnectionSlug {
    pub fn parse(value: impl AsRef<str>) -> Result<Self, TriggerSlugError> {
        let value = value.as_ref();
        let bytes = value.as_bytes();
        let valid = !bytes.is_empty()
            && bytes.len() <= MAX_TRIGGER_CONNECTION_SLUG_BYTES
            && is_lower_alnum(bytes[0])
            && is_lower_alnum(bytes[bytes.len() - 1])
            && bytes
                .iter()
                .all(|&b| is_lower_alnum(b) || b == b'-' || b == b'_' || b == b'.');
        if !valid {
            return Err(TriggerSlugError::InvalidConnectionSlug);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TriggerConnectionSlug {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for TriggerConnectionSlug {
    type Err = TriggerSlugError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl<'de> Deserialize<'de> for TriggerConnectionSlug {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(decoder)?;
        Self::parse(raw).map_err(serde::de::Error::custom)
    }
}

/// Approved read-only operation, tool, or event name polled by a change-watcher.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct TriggerOperationName(String);

impl TriggerOperationName {
    pub fn parse(value: impl AsRef<str>) -> Result<Self, TriggerSlugError> {
        let value = value.as_ref();
        let valid = !value.trim().is_empty()
            && value.len() <= MAX_TRIGGER_OPERATION_NAME_BYTES
            && !value.chars().any(char::is_control);
        if !valid {
            return Err(TriggerSlugError::InvalidOperationName);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TriggerOperationName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for TriggerOperationName {
    type Err = TriggerSlugError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl<'de> Deserialize<'de> for TriggerOperationName {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(decoder)?;
        Self::parse(raw).map_err(serde::de::Error::custom)
    }
}

/// Uniform structured refusal reasons recorded on external triggers without retrying permanently
/// invalid admissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriggerRefusalReason {
    ActorInactive,
    BindingPaused,
    RateLimited,
    SchemaMismatch,
    BudgetExceeded,
    /// The company has as many runs waiting to start as its limit allows.
    QueueFull,
    SandboxBlocked,
    Unavailable,
    UnitArchived,
    KeyConflict,
    RoomStepUnsupported,
    KnowledgeAboveCeiling,
    RequestAboveLevel,
    ResourceOutsideUnit(&'static str),
}

impl TriggerRefusalReason {
    pub const fn code(self) -> &'static str {
        match self {
            Self::ActorInactive => "actor_inactive",
            Self::BindingPaused => "binding_paused",
            Self::RateLimited => "rate_limited",
            Self::SchemaMismatch => "schema_mismatch",
            Self::BudgetExceeded => "budget_exceeded",
            Self::QueueFull => "queue_full",
            Self::SandboxBlocked => "sandbox_blocked",
            Self::Unavailable => "unavailable",
            Self::UnitArchived => "unit.archived",
            Self::KeyConflict => "key_conflict",
            Self::RoomStepUnsupported => "room.step_unsupported",
            Self::KnowledgeAboveCeiling => "knowledge.trigger_above_ceiling",
            Self::RequestAboveLevel => "knowledge.request_above_level",
            Self::ResourceOutsideUnit(code) => code,
        }
    }
}

impl fmt::Display for TriggerRefusalReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

/// A binding's message admission rule. A binding without one is never admitted by messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageTrigger {
    /// Addressed in `To`, or mentioned.
    Direct,
    /// Addressed in `To` or `Cc`, or mentioned.
    Any,
    /// Mentioned by name, alias, address or handle.
    Mentioned,
    /// Mentioned, or a direct reply to a message a workflow run published in the thread.
    MentionedOrReply,
}

/// What ingress established about one accepted message on one channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageFacts {
    pub role: RecipientRole,
    pub mentioned: bool,
    pub replies_to_workflow: bool,
}

impl MessageTrigger {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Any => "any",
            Self::Mentioned => "mentioned",
            Self::MentionedOrReply => "mentioned_or_reply",
        }
    }

    pub const fn admits(self, facts: MessageFacts) -> bool {
        match self {
            Self::Direct => matches!(facts.role, RecipientRole::To) || facts.mentioned,
            Self::Any => true,
            Self::Mentioned => facts.mentioned,
            Self::MentionedOrReply => facts.mentioned || facts.replies_to_workflow,
        }
    }
}

impl fmt::Display for MessageTrigger {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for MessageTrigger {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "direct" => Ok(Self::Direct),
            "any" => Ok(Self::Any),
            "mentioned" => Ok(Self::Mentioned),
            "mentioned_or_reply" => Ok(Self::MentionedOrReply),
            other => Err(format!("unknown message trigger {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(role: RecipientRole, mentioned: bool, replies_to_workflow: bool) -> MessageFacts {
        MessageFacts {
            role,
            mentioned,
            replies_to_workflow,
        }
    }

    #[test]
    fn message_trigger_admission_matrix() {
        use MessageTrigger::*;
        use RecipientRole::{Cc, To};
        // (trigger, role, mentioned, replies_to_workflow, admitted)
        let cases = [
            (Direct, To, false, false, true),
            (Direct, Cc, false, false, false),
            (Direct, Cc, true, false, true),
            (Direct, Cc, false, true, false),
            (Any, To, false, false, true),
            (Any, Cc, false, false, true),
            (Mentioned, To, false, false, false),
            (Mentioned, Cc, true, false, true),
            (Mentioned, To, false, true, false),
            (MentionedOrReply, To, false, false, false),
            (MentionedOrReply, Cc, false, true, true),
            (MentionedOrReply, Cc, true, false, true),
        ];
        for (trigger, role, mentioned, reply, admitted) in cases {
            assert_eq!(
                trigger.admits(facts(role, mentioned, reply)),
                admitted,
                "{trigger} {role:?} mentioned={mentioned} reply={reply}"
            );
        }
    }

    #[test]
    fn message_trigger_round_trips_its_stored_name() {
        for trigger in [
            MessageTrigger::Direct,
            MessageTrigger::Any,
            MessageTrigger::Mentioned,
            MessageTrigger::MentionedOrReply,
        ] {
            assert_eq!(trigger.as_str().parse::<MessageTrigger>(), Ok(trigger));
        }
        assert!("always".parse::<MessageTrigger>().is_err());
    }

    #[test]
    fn workflow_trigger_kind_and_external_enums_round_trip() {
        for kind in [
            WorkflowTriggerKind::Message,
            WorkflowTriggerKind::Schedule,
            WorkflowTriggerKind::Webhook,
            WorkflowTriggerKind::ChangeWatch,
        ] {
            assert_eq!(kind.as_str().parse::<WorkflowTriggerKind>(), Ok(kind));
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(
                serde_json::from_str::<WorkflowTriggerKind>(&json).unwrap(),
                kind
            );
        }
        assert!(!WorkflowTriggerKind::Message.is_external());
        assert!(!WorkflowTriggerKind::Schedule.is_external());
        assert!(WorkflowTriggerKind::Webhook.is_external());
        assert!(WorkflowTriggerKind::ChangeWatch.is_external());

        for status in [
            ExternalTriggerStatus::Active,
            ExternalTriggerStatus::Paused,
            ExternalTriggerStatus::ErrorBackoff,
        ] {
            assert_eq!(status.as_str().parse::<ExternalTriggerStatus>(), Ok(status));
        }
        for verifier in [
            WebhookVerifierKind::StandardWebhooksV1,
            WebhookVerifierKind::StripeV1,
            WebhookVerifierKind::GitHubSha256,
            WebhookVerifierKind::LinearSha256,
            WebhookVerifierKind::GenericHmacSha256,
        ] {
            assert_eq!(
                verifier.as_str().parse::<WebhookVerifierKind>(),
                Ok(verifier)
            );
            let json = serde_json::to_string(&verifier).unwrap();
            assert_eq!(
                serde_json::from_str::<WebhookVerifierKind>(&json).unwrap(),
                verifier
            );
        }
        for source in [
            ChangeWatchSourceKind::HttpOperation,
            ChangeWatchSourceKind::McpTool,
            ChangeWatchSourceKind::ConnectedAppEvent,
        ] {
            assert_eq!(source.as_str().parse::<ChangeWatchSourceKind>(), Ok(source));
        }
        for mode in [
            ChangeWatchDiffModeKind::WholeSnapshotHash,
            ChangeWatchDiffModeKind::ItemCollection,
        ] {
            assert_eq!(mode.as_str().parse::<ChangeWatchDiffModeKind>(), Ok(mode));
        }
    }

    #[test]
    fn trigger_slug_and_watcher_newtypes_enforce_sql_bounds() {
        assert!(TriggerSlug::parse("a").is_ok());
        assert!(TriggerSlug::parse("stripe-invoices_v1").is_ok());
        for bad in ["", "-lead", "trail-", "Upper", "bad.dot", &"a".repeat(65)] {
            assert!(TriggerSlug::parse(bad).is_err(), "{bad}");
        }

        assert!(TriggerConnectionSlug::parse("hubspot.prod-1_a").is_ok());
        for bad in ["", "-bad", "Upper", "has space", &"a".repeat(129)] {
            assert!(TriggerConnectionSlug::parse(bad).is_err(), "{bad}");
        }

        assert!(TriggerOperationName::parse("GET /v1/invoices").is_ok());
        for bad in ["", "   ", "bad\nline", "bad\0null", &"a".repeat(257)] {
            assert!(TriggerOperationName::parse(bad).is_err(), "{bad}");
        }
    }
}
