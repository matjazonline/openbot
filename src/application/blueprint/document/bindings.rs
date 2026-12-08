//! A desk's bindings, their schedules, and carried procedures (plan 10 p04, 04A–04C; gate
//! `10B-P04-D1` D1.1). Split from the document types when the module crossed its length bound.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{HttpGrant, McpGrant, present};
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, ResourceName, TriggerConnectionSlug,
    TriggerOperationName, TriggerSlug, TypeName, WebhookVerifierKind,
};
use crate::entities::value_objects::{HttpConnectionSlug, McpConnectionSlug, PrincipalSlug};

/// One workflow bound to a desk: exactly one of `responder`, `template` and `procedure`, and the
/// binding's own settings (04A, gate 10B-P04-D1 D1.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingSpec {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub responder: Option<ResponderSpec>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub template: Option<TemplateBindingSpec>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub procedure: Option<ProcedureBindingSpec>,
    /// Unstated on a new binding, it is active.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub active: Option<bool>,
    /// The person the binding's runs act as. Unstated on a new binding, the applying person.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub run_as: Option<PrincipalSlug>,
    /// A set keyed by name (04B). A stated list configures the schedules it names and leaves the
    /// others as they are; none is ever deleted (D1.1).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub schedules: Option<Vec<ScheduleSpec>>,
    /// Runtime resource slot assignments keyed by slot name: each slot names an HTTP or MCP
    /// connection by slug. Absent means unchanged on update and empty on create.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub resources: Option<BTreeMap<ResourceName, ConnectionRef>>,
    /// Signed inbound webhook triggers attached to this binding, keyed by company-unique `slug`.
    /// Never carries signing secrets or endpoint keys; newly imported triggers start `paused`.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub webhooks: Option<Vec<WebhookTriggerSpec>>,
    /// Diff-gated change-watchers attached to this binding, keyed by company-unique `slug`.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub watchers: Option<Vec<ChangeWatcherSpec>>,
}

/// A portable reference to an HTTP or MCP connection by its company slug.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "RawConnectionRef", into = "RawConnectionRef")]
pub enum ConnectionRef {
    Http(HttpConnectionSlug),
    Mcp(McpConnectionSlug),
}

impl ConnectionRef {
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Http(_) => "http",
            Self::Mcp(_) => "mcp",
        }
    }

    pub fn slug_str(&self) -> &str {
        match self {
            Self::Http(slug) => slug.as_str(),
            Self::Mcp(slug) => slug.as_str(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConnectionRef {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    http: Option<HttpConnectionSlug>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    mcp: Option<McpConnectionSlug>,
}

impl TryFrom<RawConnectionRef> for ConnectionRef {
    type Error = String;
    fn try_from(raw: RawConnectionRef) -> Result<Self, String> {
        match (raw.http, raw.mcp) {
            (Some(slug), None) => Ok(Self::Http(slug)),
            (None, Some(slug)) => Ok(Self::Mcp(slug)),
            _ => Err("a binding resource states exactly one of `http` or `mcp`".into()),
        }
    }
}

impl From<ConnectionRef> for RawConnectionRef {
    fn from(value: ConnectionRef) -> Self {
        match value {
            ConnectionRef::Http(slug) => Self {
                http: Some(slug),
                mcp: None,
            },
            ConnectionRef::Mcp(slug) => Self {
                http: None,
                mcp: Some(slug),
            },
        }
    }
}

impl BindingSpec {
    /// The form this entry states; parse has refused any other number of forms.
    pub fn form(&self) -> BindingForm<'_> {
        match (&self.responder, &self.template, &self.procedure) {
            (Some(responder), _, _) => BindingForm::Responder(responder),
            (_, Some(template), _) => BindingForm::Template(template),
            (_, _, Some(procedure)) => BindingForm::Procedure(procedure),
            (None, None, None) => unreachable!("parse refuses a binding without a form"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BindingForm<'a> {
    Responder(&'a ResponderSpec),
    Template(&'a TemplateBindingSpec),
    Procedure(&'a ProcedureBindingSpec),
}

/// An agent answering the desk, as `create_desk_for_agent` provisions it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponderSpec {
    pub agent: PrincipalSlug,
    pub reply: ReplySpec,
    /// Custom steps of the builder's step types (`BUILDER_STEP_TYPES`), at most
    /// `MAX_CUSTOM_STEPS`. Unstated means none.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub steps: Option<Vec<crate::application::workflow::templates::CustomStep>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplySpec {
    Autonomous,
    Reviewed,
}

/// A shipped template, by its catalogue id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateBindingSpec {
    pub name: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parameters: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub trigger: Option<TriggerSpec>,
}

/// A procedure of the company, by definition id, bound at its current published version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcedureBindingSpec {
    pub id: uuid::Uuid,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parameters: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub trigger: Option<TriggerSpec>,
}

/// Which messages start the binding's runs (`MessageTrigger`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerSpec {
    Direct,
    Any,
    Mentioned,
    MentionedOrReply,
}

impl From<TriggerSpec> for crate::domain::workflow::MessageTrigger {
    fn from(trigger: TriggerSpec) -> Self {
        match trigger {
            TriggerSpec::Direct => Self::Direct,
            TriggerSpec::Any => Self::Any,
            TriggerSpec::Mentioned => Self::Mentioned,
            TriggerSpec::MentionedOrReply => Self::MentionedOrReply,
        }
    }
}

impl From<crate::domain::workflow::MessageTrigger> for TriggerSpec {
    fn from(trigger: crate::domain::workflow::MessageTrigger) -> Self {
        use crate::domain::workflow::MessageTrigger;
        match trigger {
            MessageTrigger::Direct => Self::Direct,
            MessageTrigger::Any => Self::Any,
            MessageTrigger::Mentioned => Self::Mentioned,
            MessageTrigger::MentionedOrReply => Self::MentionedOrReply,
        }
    }
}

/// A schedule of a desk binding (04B, gate D1.1, r2.5): exactly one of `every` (seconds, at least
/// 60) and `at` (a one-off, the instant it runs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSpec {
    pub name: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub every: Option<u64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<chrono::DateTime<chrono::Utc>>,
    pub timezone: crate::domain::entities::schedule::ScheduleTimezone,
    /// Unstated on a new schedule, it is enabled.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<bool>,
}

/// A schedule's cadence as a document states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cadence {
    Every(u64),
    At(chrono::DateTime<chrono::Utc>),
}

impl ScheduleSpec {
    /// The stated cadence; parse has refused any other combination.
    pub fn cadence(&self) -> Cadence {
        match (self.every, self.at) {
            (Some(seconds), _) => Cadence::Every(seconds),
            (None, Some(at)) => Cadence::At(at),
            (None, None) => unreachable!("parse refuses a schedule without a cadence"),
        }
    }
}

/// Default `max_payload_bytes` for newly created webhook triggers (256 KiB).
pub const DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES: u32 = 262_144;
/// Default `max_runs_per_minute` for newly created webhook triggers.
pub const DEFAULT_WEBHOOK_MAX_RUNS_PER_MINUTE: u32 = 60;
/// Default `max_runs_per_minute` for newly created change-watchers.
pub const DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE: u32 = 30;
/// Default `retention_days` for external triggers.
pub const DEFAULT_TRIGGER_RETENTION_DAYS: u32 = 30;
/// Default bounded cursor/dedup row cap for external triggers.
pub const DEFAULT_TRIGGER_BOUNDED_ROWS: u32 = 10_000;
/// Default `max_runs_per_poll` for newly created change-watchers.
pub const DEFAULT_WATCHER_MAX_RUNS_PER_POLL: u32 = 10;

/// Portable configuration for a signed inbound webhook trigger on a desk binding.
/// Signing secrets and endpoint keys are deliberately unrepresentable in Blueprints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookTriggerSpec {
    pub slug: TriggerSlug,
    pub verifier: WebhookVerifierKind,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub verifier_config: Option<serde_json::Value>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub filter_rules: Option<Vec<serde_json::Value>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub input_mapping: Option<serde_json::Value>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub idempotency_key_path: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_payload_bytes: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_runs_per_minute: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub retention_days: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_dedup_rows: Option<u32>,
}

/// Portable configuration for a diff-gated change-watcher on a desk binding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeWatcherSpec {
    pub slug: TriggerSlug,
    pub source_kind: ChangeWatchSourceKind,
    pub connection_slug: TriggerConnectionSlug,
    pub operation_name: TriggerOperationName,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub query_template: Option<serde_json::Value>,
    pub timezone: crate::domain::entities::schedule::ScheduleTimezone,
    pub check_interval_seconds: u32,
    pub diff_mode: ChangeWatchDiffModeKind,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub diff_config: Option<serde_json::Value>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub seed_without_firing: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub emit_on_no_change: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_runs_per_poll: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_runs_per_minute: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub retention_days: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_seen_items: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<bool>,
}

/// A company procedure carried as workflow YAML v1 source (04C): the unit that states it is its
/// managing department.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcedureSpec {
    pub id: uuid::Uuid,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub source: String,
    /// Publish-time HTTP and MCP operation selections frozen into the procedure's published bundle.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub operations: Option<Vec<ProcedureOperationSpec>>,
}

/// Target of a publish-time procedure operation selection: either HTTP or MCP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcedureOperationTarget {
    Http(HttpGrant),
    Mcp(McpGrant),
}

/// One publish-time HTTP or MCP operation captured when compiling a carried procedure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawProcedureOperation", into = "RawProcedureOperation")]
pub struct ProcedureOperationSpec {
    pub slot: Option<ResourceName>,
    pub target: ProcedureOperationTarget,
}

impl ProcedureOperationSpec {
    pub fn kind_rank(&self) -> u8 {
        match self.target {
            ProcedureOperationTarget::Http(_) => 0,
            ProcedureOperationTarget::Mcp(_) => 1,
        }
    }

    pub fn kind_str(&self) -> &'static str {
        match self.target {
            ProcedureOperationTarget::Http(_) => "http",
            ProcedureOperationTarget::Mcp(_) => "mcp",
        }
    }

    pub fn connection_str(&self) -> &str {
        match &self.target {
            ProcedureOperationTarget::Http(http) => http.connection.as_str(),
            ProcedureOperationTarget::Mcp(mcp) => mcp.connection.as_str(),
        }
    }

    pub fn operation(&self) -> &TypeName {
        match &self.target {
            ProcedureOperationTarget::Http(http) => &http.operation,
            ProcedureOperationTarget::Mcp(mcp) => &mcp.operation,
        }
    }

    /// Canonical sort key independent of input ordering.
    pub fn sort_key(&self) -> (&str, u8, &str, &str) {
        (
            self.slot.as_ref().map_or("", ResourceName::as_str),
            self.kind_rank(),
            self.connection_str(),
            self.operation().as_str(),
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProcedureOperation {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    slot: Option<ResourceName>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    http: Option<HttpGrant>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    mcp: Option<McpGrant>,
}

impl TryFrom<RawProcedureOperation> for ProcedureOperationSpec {
    type Error = String;
    fn try_from(raw: RawProcedureOperation) -> Result<Self, String> {
        let target = match (raw.http, raw.mcp) {
            (Some(http), None) => ProcedureOperationTarget::Http(http),
            (None, Some(mcp)) => {
                if raw.slot.is_none() {
                    return Err("an `mcp` procedure operation requires `slot`".into());
                }
                ProcedureOperationTarget::Mcp(mcp)
            }
            _ => {
                return Err("a procedure operation states exactly one of `http` or `mcp`".into());
            }
        };
        Ok(Self {
            slot: raw.slot,
            target,
        })
    }
}

impl From<ProcedureOperationSpec> for RawProcedureOperation {
    fn from(spec: ProcedureOperationSpec) -> Self {
        match spec.target {
            ProcedureOperationTarget::Http(http) => Self {
                slot: spec.slot,
                http: Some(http),
                mcp: None,
            },
            ProcedureOperationTarget::Mcp(mcp) => Self {
                slot: spec.slot,
                http: None,
                mcp: Some(mcp),
            },
        }
    }
}
