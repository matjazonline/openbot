//! What a plan does (plan 10, 02B; gate 10B-P02-D1 r3): the ordered operations apply (03)
//! executes, each naming the existing rows it touches by id and, for an update, the value it
//! replaces; and the refusals a document can meet instead.
//!
//! Values are the document's own types, so a field compares exactly as export writes it and the
//! round trip of an unedited export is empty by construction.
use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;
use uuid::Uuid;

use super::document::{
    BudgetPeriod, Cadence, DeskAccess, PinnedModel, ProcedureOperationSpec, ReplySpec, TriggerSpec,
};
use crate::application::workflow::templates::CustomStep;
use crate::domain::entities::schedule::ScheduleTimezone;
use crate::domain::local_agents::LocalPermissions;
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, ResourceName, RuntimeResourceId,
    TriggerConnectionSlug, TriggerOperationName, TriggerSlug, TypeName, WebhookVerifierKind,
};
use crate::entities::agent_capability::{AgentBuiltinTool, AgentId, AgentToolAlias};
use crate::entities::department::{DepartmentKind, DepartmentRole};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{
    ChannelSlug, DepartmentSlug, EmailAddress, HttpConnectionSlug, McpConnectionSlug,
    PrincipalSlug, SkillSlug,
};
use crate::entities::workflow_escalation::EscalationPolicy;

/// At most this many refusals are collected; the result says when it stopped there (02C.4).
pub const MAX_REFUSALS: usize = 64;
/// A plan that costs more is `blueprint.too_large` (plan 10 p05 gate D1.9, 10B-C006 item 7):
/// units of about 2 ms of a release build's apply, so a plan at the budget applies in about
/// 0.77 s, inside the 1.25 s apply deadline. Checked by
/// `blueprint_apply_timing_each_kind_stays_under_its_cost_budget`.
pub const MAX_PLAN_COST: u32 = 384;

/// A unit the plan touches: an existing row, or one an earlier operation creates.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitRef {
    Existing(Uuid),
    New(DepartmentSlug),
}

/// A person or agent: an existing principal, or an agent an earlier operation creates.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalRef {
    Existing(PrincipalId),
    NewAgent(PrincipalSlug),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillRef {
    Existing(Uuid),
    New(SkillSlug),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelRef {
    Existing(Uuid),
    New(ChannelSlug),
    /// The own desk of a unit this plan creates (plan 10 p04): the desk its creation provisions.
    OwnDesk(crate::entities::value_objects::DepartmentSlug),
}

/// The management target the operation's owner checks (03C). Digested: it is a fact of the plan,
/// unlike the viewer's `permitted` mark, which is not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    /// The company owner: a role at the root (`root_role_authority_on`).
    Owner,
    /// Company administration (owner or root admin, never a root lead): e.g. root spend caps
    /// (Plan 11 04B).
    CompanyAdmin,
    Root,
    Unit(UnitRef),
    Agent(AgentId),
    /// A `run_as` naming another person than the actor: the owner's, or that person's own
    /// (`check_run_as`; gate 10B-P04-D1 r2.3).
    RunAs(PrincipalId),
    /// Every one of these.
    All(Vec<Authority>),
    /// An existing definition: a manager of a unit in its live management set (r2.3).
    Definition(Uuid),
    /// A level the actor may grant: their own at most, any for the owner (plan 11 D1.2).
    Level(crate::entities::access_level::AccessLevel),
}

/// One replaced value and its replacement.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change<T> {
    pub from: T,
    pub to: T,
}

impl<T: PartialEq> Change<T> {
    /// `Some` when the stated value differs from the live one.
    pub fn of(from: T, to: T) -> Option<Self> {
        (from != to).then_some(Self { from, to })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct UnitChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Change<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Change<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charter: Option<Change<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation: Option<Change<Option<EscalationPolicy>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Change<DepartmentKind>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_date: Option<Change<Option<NaiveDate>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SkillChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Change<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Change<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Change<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_tools: Option<Change<Vec<TypeName>>>,
}

/// A tool as the plan resolved it: what the agent's binding will be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResolvedTool {
    Builtin {
        alias: AgentToolAlias,
        tool: AgentBuiltinTool,
    },
    /// The operation's currently reviewed version (01A.5), so a new review changes the digest.
    Mcp {
        alias: AgentToolAlias,
        connection: Uuid,
        operation: TypeName,
        reviewed_version: Uuid,
        remote_name: String,
    },
    /// A registered HTTP operation on a company HTTP connection.
    Http {
        alias: AgentToolAlias,
        connection: Uuid,
        operation: TypeName,
    },
    /// A live binding a document cannot describe (workflow), kept by its alias.
    Kept {
        alias: AgentToolAlias,
        binding: Uuid,
    },
}

impl ResolvedTool {
    pub fn alias(&self) -> &AgentToolAlias {
        match self {
            Self::Builtin { alias, .. }
            | Self::Mcp { alias, .. }
            | Self::Http { alias, .. }
            | Self::Kept { alias, .. } => alias,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AgentChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Change<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Change<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<Change<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<Change<Option<PinnedModel>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Change<Vec<ResolvedTool>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<Change<Vec<SkillRef>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_to_public: Option<Change<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_permissions: Option<Change<LocalPermissions>>,
}

/// The settings a document states for a desk or room it creates; every unstated field takes the
/// product's default.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ChannelSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<ChannelSlug>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<DeskAccess>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowlist: Option<Vec<EmailAddress>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub third_parties: Option<bool>,
}

/// Changed settings of an existing desk or room.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ChannelChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<Change<ChannelSlug>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Change<Vec<ChannelSlug>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Change<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Change<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<Change<DeskAccess>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowlist: Option<Change<Vec<EmailAddress>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<Change<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub third_parties: Option<Change<bool>>,
}

impl UnitChanges {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
impl SkillChanges {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
impl AgentChanges {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
impl ChannelChanges {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewUnit {
    pub slug: DepartmentSlug,
    pub parent: UnitRef,
    pub name: String,
    pub description: Option<String>,
    pub charter: Option<String>,
    pub escalation: Option<EscalationPolicy>,
    pub kind: DepartmentKind,
    pub target_date: Option<NaiveDate>,
    /// A lead that exists before the plan: the product's create-with-lead, which provisions the
    /// own desk with it. A lead this plan creates is a later `AssignRole`.
    pub lead: Option<PrincipalId>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewSkill {
    pub unit: UnitRef,
    pub slug: SkillSlug,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub required_tools: Vec<TypeName>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewAgent {
    pub unit: UnitRef,
    pub slug: PrincipalSlug,
    pub name: String,
    pub description: Option<String>,
    pub prompt: Option<String>,
    /// Always pinned: `default` is resolved by the plan (r2.2).
    pub model: PinnedModel,
    pub native_permissions: Option<LocalPermissions>,
    pub open_to_public: Option<bool>,
    pub tools: Vec<ResolvedTool>,
    pub skills: Vec<SkillRef>,
}

/// An existing agent: the agent row and its principal.
impl Operation {
    /// What applying this operation costs against [`MAX_PLAN_COST`] (D1.9 r7), from the
    /// measurement: 20 when its owner compiles or publishes a workflow or an agent revision, 12
    /// for an own desk, an archive or a restore, 3 when it creates a row set without a compile, 1
    /// otherwise. A new kind must choose; `plan::cost` adds an archive's contents.
    pub fn cost(&self) -> u32 {
        match self {
            // A unit created with a lead provisions its own desk's workflow with it.
            Self::CreateUnit(unit) if unit.lead.is_some() => 20,
            Self::CreateAgent(_)
            | Self::UpdateAgent { .. }
            | Self::CreateBinding { .. }
            | Self::UpdateBinding { .. }
            | Self::CreateProcedure { .. }
            | Self::UpdateProcedure { .. } => 20,
            // Measured at about 20–30 ms in release whatever the unit holds; an archive's subtree
            // is added by `plan::cost` (r7).
            Self::SetUpOwnDesk { .. } | Self::RestoreUnit { .. } | Self::ArchiveUnit { .. } => 12,
            Self::CreateUnit(_)
            | Self::CreateSkill(_)
            | Self::UpdateSkill { .. }
            | Self::CreateDesk { .. }
            | Self::CreateRoom { .. }
            | Self::CreateSchedule { .. }
            | Self::CreateWebhookTrigger { .. }
            | Self::CreateChangeWatcher { .. }
            | Self::EnsureUnboundHttpConnection { .. } => 3,
            Self::UpsertHttpConnectionOperation { .. } => 2,
            Self::AddMember { .. }
            | Self::AssignRole { .. }
            | Self::RemoveMember { .. }
            | Self::ClearRole { .. }
            | Self::UpdateDesk { .. }
            | Self::UpdateRoom { .. }
            | Self::AddRoomMember { .. }
            | Self::RemoveRoomMember { .. }
            | Self::UpdateUnit { .. }
            | Self::SetBudget { .. }
            | Self::SetRequestRule { .. }
            | Self::SetBindingActive { .. }
            | Self::UpdateSchedule { .. }
            | Self::SetScheduleEnabled { .. }
            | Self::UpdateWebhookTrigger { .. }
            | Self::UpdateChangeWatcher { .. }
            | Self::SetChangeWatcherEnabled { .. } => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AgentKey {
    pub agent: AgentId,
    pub principal: PrincipalId,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Operation {
    RestoreUnit {
        unit: Uuid,
    },
    CreateUnit(NewUnit),
    CreateSkill(NewSkill),
    UpdateSkill {
        skill: Uuid,
        changes: SkillChanges,
    },
    CreateAgent(NewAgent),
    AddMember {
        unit: UnitRef,
        principal: PrincipalRef,
    },
    AssignRole {
        unit: UnitRef,
        role: DepartmentRole,
        principal: PrincipalRef,
        decider: bool,
        /// The lead this assignment replaces in the same write.
        replaces: Option<PrincipalId>,
    },
    UpdateAgent {
        agent: AgentKey,
        changes: AgentChanges,
    },
    RemoveMember {
        unit: UnitRef,
        principal: PrincipalId,
    },
    ClearRole {
        unit: UnitRef,
        role: DepartmentRole,
        principal: PrincipalId,
    },
    /// The own desk a unit this plan creates gets with its creation, set up as stated.
    SetUpOwnDesk {
        unit: DepartmentSlug,
        slug: Option<ChannelSlug>,
        settings: ChannelSettings,
    },
    CreateDesk {
        unit: UnitRef,
        slug: ChannelSlug,
        settings: ChannelSettings,
    },
    UpdateDesk {
        desk: Uuid,
        changes: ChannelChanges,
    },
    CreateRoom {
        unit: UnitRef,
        slug: ChannelSlug,
        settings: ChannelSettings,
    },
    UpdateRoom {
        room: Uuid,
        changes: ChannelChanges,
    },
    AddRoomMember {
        room: ChannelRef,
        principal: PrincipalRef,
    },
    RemoveRoomMember {
        room: Uuid,
        principal: PrincipalId,
    },
    UpdateUnit {
        unit: Uuid,
        changes: UnitChanges,
    },
    SetBudget {
        unit: UnitRef,
        period: BudgetPeriod,
        from: Option<u64>,
        to: Option<u64>,
    },
    /// Set (`to`) or remove (`None`) the rule letting `asking` ask `unit` (plan 11 D1.8),
    /// through the unit page's writer.
    SetRequestRule {
        unit: UnitRef,
        asking: UnitRef,
        asking_slug: crate::entities::value_objects::DepartmentSlug,
        from: Option<crate::entities::access_level::AccessLevel>,
        to: Option<crate::entities::access_level::AccessLevel>,
    },
    ArchiveUnit {
        unit: Uuid,
    },
    /// A new binding on a desk (04A): configured, then activated unless stated paused.
    CreateBinding {
        desk: ChannelRef,
        target: BindingTarget,
        params: serde_json::Value,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        resources: BTreeMap<ResourceName, ResolvedBindingResource>,
        trigger: Option<TriggerSpec>,
        /// A chosen run-as; unstated, the applying person.
        run_as: Option<PrincipalId>,
        active: bool,
    },
    /// A new configuration revision of a live binding.
    UpdateBinding {
        binding: Uuid,
        changes: BindingChanges,
    },
    SetBindingActive {
        binding: Uuid,
        active: bool,
    },
    /// A carried procedure the company does not have (04C.2): saved as the stating unit's draft,
    /// compiled and published.
    CreateProcedure {
        unit: UnitRef,
        id: Uuid,
        content: ProcedureContent,
    },
    /// A carried procedure whose source, title or description differs from its publication: the
    /// next draft revision and its publication.
    UpdateProcedure {
        procedure: Uuid,
        /// The live draft revision the new one follows (r2.6).
        revision: u64,
        /// The publication it replaces.
        version: Uuid,
        content_hash: String,
        changes: ProcedureChanges,
    },
    /// A new schedule of a desk binding (04B).
    CreateSchedule {
        binding: BindingRef,
        schedule: NewSchedule,
    },
    UpdateSchedule {
        schedule: Uuid,
        changes: ScheduleChanges,
    },
    SetScheduleEnabled {
        schedule: Uuid,
        enabled: bool,
    },
    /// A new signed inbound webhook trigger on a desk binding (starts `paused`, zero secret).
    CreateWebhookTrigger {
        binding: BindingRef,
        webhook: NewWebhookTrigger,
    },
    UpdateWebhookTrigger {
        webhook: Uuid,
        changes: WebhookTriggerChanges,
    },
    /// A new diff-gated change-watcher on a desk binding.
    CreateChangeWatcher {
        binding: BindingRef,
        watcher: NewChangeWatcher,
    },
    UpdateChangeWatcher {
        watcher: Uuid,
        changes: ChangeWatcherChanges,
    },
    SetChangeWatcherEnabled {
        watcher: Uuid,
        enabled: bool,
    },
    /// Creates an unbound HTTP connection slot (zero credentials) for portable OpenAPI/GraphQL
    /// operations imported into a target company.
    EnsureUnboundHttpConnection {
        unit: UnitRef,
        slug: HttpConnectionSlug,
        origin: String,
    },
    /// Creates or updates a generated OpenAPI/GraphQL HTTP operation on an existing or newly
    /// ensured unbound HTTP connection slot.
    UpsertHttpConnectionOperation {
        unit: UnitRef,
        connection: HttpConnectionTarget,
        spec: super::document::HttpConnectionOperationSpec,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpConnectionTarget {
    Existing(Uuid),
    New(HttpConnectionSlug),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewWebhookTrigger {
    pub slug: TriggerSlug,
    pub verifier: WebhookVerifierKind,
    pub verifier_config: serde_json::Value,
    pub filter_rules: Vec<serde_json::Value>,
    pub input_mapping: serde_json::Value,
    pub idempotency_key_path: Option<String>,
    pub max_payload_bytes: u32,
    pub max_runs_per_minute: u32,
    pub retention_days: u32,
    pub max_dedup_rows: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WebhookTriggerChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verifier: Option<Change<WebhookVerifierKind>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verifier_config: Option<Change<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_rules: Option<Change<Vec<serde_json::Value>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_mapping: Option<Change<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key_path: Option<Change<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_payload_bytes: Option<Change<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_runs_per_minute: Option<Change<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention_days: Option<Change<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_dedup_rows: Option<Change<u32>>,
}

impl WebhookTriggerChanges {
    pub fn is_empty(&self) -> bool {
        self.verifier.is_none()
            && self.verifier_config.is_none()
            && self.filter_rules.is_none()
            && self.input_mapping.is_none()
            && self.idempotency_key_path.is_none()
            && self.max_payload_bytes.is_none()
            && self.max_runs_per_minute.is_none()
            && self.retention_days.is_none()
            && self.max_dedup_rows.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewChangeWatcher {
    pub slug: TriggerSlug,
    pub source_kind: ChangeWatchSourceKind,
    pub connection_slug: TriggerConnectionSlug,
    pub operation_name: TriggerOperationName,
    pub query_template: serde_json::Value,
    pub timezone: ScheduleTimezone,
    pub check_interval_seconds: u32,
    pub diff_mode: ChangeWatchDiffModeKind,
    pub diff_config: serde_json::Value,
    pub seed_without_firing: bool,
    pub emit_on_no_change: bool,
    pub max_runs_per_poll: u32,
    pub max_runs_per_minute: u32,
    pub retention_days: u32,
    pub max_seen_items: u32,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ChangeWatcherChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_kind: Option<Change<ChangeWatchSourceKind>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_slug: Option<Change<TriggerConnectionSlug>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_name: Option<Change<TriggerOperationName>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_template: Option<Change<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<Change<ScheduleTimezone>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_interval_seconds: Option<Change<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_mode: Option<Change<ChangeWatchDiffModeKind>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_config: Option<Change<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed_without_firing: Option<Change<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emit_on_no_change: Option<Change<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_runs_per_poll: Option<Change<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_runs_per_minute: Option<Change<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention_days: Option<Change<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_seen_items: Option<Change<u32>>,
}

impl ChangeWatcherChanges {
    /// Whether the change alters what the watcher reads or how it compares it, which makes its
    /// baseline, cursor, watermark and seen items describe another source (finding 03 #9).
    pub fn redefines_source(&self) -> bool {
        self.source_kind.is_some()
            || self.connection_slug.is_some()
            || self.operation_name.is_some()
            || self.query_template.is_some()
            || self.diff_mode.is_some()
            || self.diff_config.is_some()
    }

    pub fn is_empty(&self) -> bool {
        self.source_kind.is_none()
            && self.connection_slug.is_none()
            && self.operation_name.is_none()
            && self.query_template.is_none()
            && self.timezone.is_none()
            && self.check_interval_seconds.is_none()
            && self.diff_mode.is_none()
            && self.diff_config.is_none()
            && self.seed_without_firing.is_none()
            && self.emit_on_no_change.is_none()
            && self.max_runs_per_poll.is_none()
            && self.max_runs_per_minute.is_none()
            && self.retention_days.is_none()
            && self.max_seen_items.is_none()
    }
}

/// A binding a schedule runs: a live one, or the `n`th binding this plan creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingRef {
    Existing(Uuid),
    New(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProcedureContent {
    pub title: String,
    pub description: String,
    /// The stored text: the document's, with its `workflow_id` rebased to `id` (D1.4).
    pub source: String,
    /// Canonical publish-time HTTP and MCP operation selections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<ProcedureOperationSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProcedureChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<Change<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Change<String>>,
    /// Before and after, which the preview shows as a text diff (04C.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Change<String>>,
    /// Canonical operation selections before (`None` when a prior captured connection was deleted)
    /// and after (`Some(canonical_ops)`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operations: Option<Change<Option<Vec<ProcedureOperationSpec>>>>,
}

impl ProcedureChanges {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.source.is_none()
            && self.operations.is_none()
    }
}

/// A live schedule's cadence: the stated forms, or a one-off that has run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveCadence {
    Every(u64),
    At(chrono::DateTime<chrono::Utc>),
    Spent,
}

impl From<Cadence> for LiveCadence {
    fn from(cadence: Cadence) -> Self {
        match cadence {
            Cadence::Every(seconds) => Self::Every(seconds),
            Cadence::At(at) => Self::At(at),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewSchedule {
    pub name: String,
    pub cadence: Cadence,
    pub timezone: ScheduleTimezone,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ScheduleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cadence: Option<Change<LiveCadence>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<Change<ScheduleTimezone>>,
}

impl ScheduleChanges {
    pub fn is_empty(&self) -> bool {
        self.cadence.is_none() && self.timezone.is_none()
    }
}

/// The version a procedure binding binds: a live publication, or the one this apply publishes
/// for a procedure the document carries (04C.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcedureVersion {
    Published(Uuid),
    Carried,
}

/// What a binding binds (04A.1).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "form", rename_all = "snake_case")]
pub enum BindingTarget {
    /// The agent's reply workflow, composed as `create_desk_for_agent` composes it.
    Responder {
        agent: PrincipalRef,
        reply: ReplySpec,
        steps: Vec<CustomStep>,
    },
    /// A per-binding copy of a shipped template (r2.1).
    Template { name: String, revision: u64 },
    /// A company procedure at its current published version.
    Procedure { id: Uuid, version: ProcedureVersion },
}

/// A resolved runtime resource slot assignment on a planned binding operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResolvedBindingResource {
    Http {
        id: RuntimeResourceId,
        slug: HttpConnectionSlug,
    },
    Mcp {
        id: RuntimeResourceId,
        slug: McpConnectionSlug,
    },
    /// Only appears in `BindingChanges.resources.from` when replacing a previously opaque or
    /// deleted connection.
    Opaque { id: RuntimeResourceId },
}

impl ResolvedBindingResource {
    pub fn id(&self) -> RuntimeResourceId {
        match self {
            Self::Http { id, .. } | Self::Mcp { id, .. } | Self::Opaque { id } => *id,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BindingChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Change<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<Change<BTreeMap<ResourceName, ResolvedBindingResource>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<Change<Option<TriggerSpec>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_as: Option<Change<PrincipalId>>,
    /// A procedure binding moved to the definition's current version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Change<ProcedureVersion>>,
    /// A responder's reply mode and steps, recomposed into a new version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub responder: Option<Change<ResponderShape>>,
}

impl BindingChanges {
    pub fn is_empty(&self) -> bool {
        self.params.is_none()
            && self.resources.is_none()
            && self.trigger.is_none()
            && self.run_as.is_none()
            && self.version.is_none()
            && self.responder.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResponderShape {
    pub reply: ReplySpec,
    pub steps: Vec<CustomStep>,
}

/// An operation and the target its owner checks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    #[serde(flatten)]
    pub operation: Operation,
    pub authority: Authority,
}

/// An active desk binding that an apply moves onto a new version of a procedure the same plan
/// changes (builder-workflow 02B/03A): surfaced on preview callouts and the decision page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveDeskSwitch {
    pub binding: Uuid,
    pub desk: Uuid,
    pub desk_slug: ChannelSlug,
    pub procedure: Uuid,
    pub from_version: Uuid,
    pub from_version_number: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChangePlan {
    pub steps: Vec<Step>,
    pub plan_digest: String,
    pub document_digest: String,
    /// Units archived live that the document leaves archived: nothing of theirs is planned
    /// (r2.4). Not digested.
    pub skipped: Vec<Skipped>,
    /// Live desk bindings kept active while moving to a newly changed procedure version (02B).
    /// Not digested (`UpdateBinding.changes.version` is already digested).
    pub live_desk_switches: Vec<LiveDeskSwitch>,
    /// Whether this plan was computed for an `Origin::Agent` caller (outside the digest; used by
    /// preview & decision-page callouts).
    #[serde(skip)]
    pub agent_origin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum RefusalCode {
    #[serde(rename = "blueprint.invalid")]
    Invalid,
    #[serde(rename = "blueprint.conflict")]
    Conflict,
    #[serde(rename = "blueprint.outside_target")]
    OutsideTarget,
    #[serde(rename = "blueprint.move_unsupported")]
    MoveUnsupported,
    #[serde(rename = "blueprint.unknown_reference")]
    UnknownReference,
    #[serde(rename = "blueprint.root_membership")]
    RootMembership,
    #[serde(rename = "blueprint.too_large")]
    TooLarge,
    #[serde(rename = "unit.archived")]
    UnitArchived,
    #[serde(rename = "blueprint.ambiguous_binding")]
    AmbiguousBinding,
    #[serde(rename = "blueprint.role_unfilled")]
    RoleUnfilled,
    #[serde(rename = "blueprint.binding_resources")]
    BindingResources,
    #[serde(rename = "blueprint.procedure_draft")]
    ProcedureDraft,
    #[serde(rename = "blueprint.procedure_source")]
    ProcedureSource,
    #[serde(rename = "learning.schedule_managed_by_department")]
    ManagedLearningPass,
    #[serde(rename = "skill.too_large_for_step")]
    ModelOnlyStepSkillsTooLarge,
    /// An agent's plan targets a unit outside its run's unit (p05 D1.3).
    #[serde(rename = "blueprint.outside_run_unit")]
    OutsideRunUnit,
    /// An agent's plan changes an agent its own run uses (p05 D1.3).
    #[serde(rename = "blueprint.self_change")]
    SelfChange,
    /// An agent's plan opens a unit to outsiders (p05 D1.3, README proposal 4).
    #[serde(rename = "blueprint.public_access")]
    PublicAccess,
    /// A plan grants a provisioning built-in: an agent's (p05 D1.3 r2, `10B-P05-D1-F7`) or a
    /// person's, which apply would refuse (p07, 10B-C007 item 15).
    #[serde(rename = "blueprint.provisioning_grant")]
    ProvisioningGrant,
    /// An agent's plan tried to activate a binding for a procedure it creates or changes
    /// (`builder-workflow` 02B).
    #[serde(rename = "blueprint.agent_activation")]
    AgentActivation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub code: RefusalCode,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Refusals {
    pub list: Vec<Refusal>,
    /// More refusals existed than [`MAX_REFUSALS`].
    pub truncated: bool,
}

impl Refusals {
    pub fn push(&mut self, code: RefusalCode, path: impl Into<String>, message: impl Into<String>) {
        if self.list.len() < MAX_REFUSALS {
            self.list.push(Refusal {
                code,
                path: path.into(),
                message: message.into(),
            });
        } else {
            self.truncated = true;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// Who plans (02A.6). The agent-origin refusals are `plan/agent_rules.rs` (p05) and the
/// carried-procedure rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Person,
    Agent {
        own_unit: crate::entities::department::DepartmentId,
        /// The agents the run froze at admission, with their principals.
        selected_agents: Vec<AgentKey>,
    },
}
