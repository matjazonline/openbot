//! Reading a unit's setup for a blueprint (plan 10, 01C): one tenant-scoped snapshot of the unit
//! and its active descendants, holding the columns the document states and nothing else (no
//! credential, connection definition, knowledge content or provenance).
//!
//! Every collection is read with a bound one past the document's, so the pure export can refuse
//! an over-bound subtree with `blueprint.too_large` instead of reading it whole or truncating it.
use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    application::blueprint::document::{BudgetPeriod, ProcedureOperationSpec},
    domain::local_agents::LocalPermissions,
    domain::workflow::{CompanyId, ResourceName, ResourceRequirement, TypeName},
    entities::{
        agent_capability::{AgentBuiltinTool, AgentId, AgentToolAlias},
        channel::Channel,
        department::{Department, DepartmentId, DepartmentRole},
        transport::PrincipalId,
        value_objects::{
            HttpConnectionSlug, McpConnectionSlug, ModelName, ModelProvider, PrincipalSlug,
            SkillSlug,
        },
    },
};

#[async_trait]
pub trait BlueprintReads: Send + Sync {
    /// The unit and its active descendants in one `REPEATABLE READ` snapshot. A unit of another
    /// company is the stranger's `NotFound`. An archived unit is returned alone (export refuses
    /// it); an archived descendant is listed in [`UnitState::archived`] and not read further.
    async fn unit_state(
        &self,
        company: CompanyId,
        unit: DepartmentId,
        catalogue: &crate::application::workflow::templates::TemplateCatalogue,
    ) -> AppResult<UnitState>;

    /// What a plan of a document against `target` reads (gate 10B-P02-D1 r3, r2.1/r3.1), in one
    /// `REPEATABLE READ` snapshot: exactly the entities `names` lists, each stated list in full up
    /// to [`MAX_PLAN_LIST_ROWS`], and `blueprint.too_large` past it. Never the export read.
    /// `actor` is the person the plan is for (`PlanInputs::actor`); the deployment's catalogue
    /// classifies the live bindings of the named desks (gate 10B-P04-D1 r2.1), and its refused
    /// kinds compile the carried procedures (B2).
    async fn plan_inputs(
        &self,
        company: CompanyId,
        target: DepartmentId,
        names: &PlanNames,
        actor: uuid::Uuid,
        deployment: &crate::application::blueprint::BlueprintDeployment,
    ) -> AppResult<PlanInputs>;

    /// The newest [`MAX_LISTED_APPLICATIONS`] documents applied to `unit` (plan 10, 06A.5).
    async fn applications(
        &self,
        company: CompanyId,
        unit: DepartmentId,
    ) -> AppResult<Vec<AppliedDocument>>;
}

/// The department page lists this many of a unit's applications.
pub const MAX_LISTED_APPLICATIONS: usize = 10;

/// One document applied to a unit, as its history shows it (06A.5).
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedDocument {
    pub applied_at: chrono::DateTime<chrono::Utc>,
    /// The person the document was applied as.
    pub actor_label: String,
    /// The agent that proposed it; `None` when the person applied their own document.
    pub proposer_label: Option<String>,
    pub operations: Vec<SummaryOperation>,
}

impl AppliedDocument {
    /// How many operations of each kind, in first-seen order.
    pub fn counts(&self) -> Vec<(&str, usize)> {
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for operation in &self.operations {
            match counts.iter_mut().find(|(op, _)| *op == operation.op) {
                Some((_, count)) => *count += 1,
                None => counts.push((&operation.op, 1)),
            }
        }
        counts
    }
}

/// A stated list is read in full up to this many rows; past it the plan is refused (r3.1).
pub const MAX_PLAN_LIST_ROWS: usize = 2_000;
/// An agent's placements and bindings are read up to this many (r2.1).
pub const MAX_PLAN_AGENT_ROWS: usize = 1_000;

/// Every name a document defines or references, and which lists it states per unit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanNames {
    pub units: Vec<UnitNeeds>,
    /// The units request rules name as `from` (plan 11 D1.8), wherever they are.
    pub request_units: Vec<crate::entities::value_objects::DepartmentSlug>,
    /// Address slugs: agents, people, desks, rooms, their aliases, own-desk addresses.
    pub addresses: Vec<String>,
    pub skills: Vec<SkillSlug>,
    pub mcp_connections: Vec<McpConnectionSlug>,
    /// Operation names the document's MCP grants name.
    pub mcp_operations: Vec<String>,
    pub http_connections: Vec<HttpConnectionSlug>,
    /// Operation names the document's HTTP grants name.
    pub http_operations: Vec<String>,
    /// Definition ids the document's `procedure` bindings name (04A).
    pub procedures: Vec<Uuid>,
    /// Address slugs bindings name as `run_as`: whose management plan reads (r2.3).
    pub run_as: Vec<String>,
    /// The procedures the document carries, which the read compiles (04C, B2). Their ids are also
    /// in `procedures`.
    pub carried: Vec<CarriedSource>,
    /// The agent slugs the document states: a carried source may name one the apply creates
    /// (B2-F2).
    pub agents: Vec<String>,
    /// Webhook trigger slugs stated anywhere in the document for bounded company-wide conflict checks.
    pub webhook_slugs: Vec<String>,
    /// Change-watcher slugs stated anywhere in the document for bounded company-wide conflict checks.
    pub watcher_slugs: Vec<String>,
}

/// A carried procedure as the document states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedSource {
    pub id: Uuid,
    /// Stating unit first, up to the blueprint root unit, for resolving the effective managing
    /// department when the procedure or stating unit does not exist yet.
    pub unit_chain: Vec<crate::entities::value_objects::DepartmentSlug>,
    pub title: String,
    pub description: String,
    pub source: String,
    pub operations: Vec<ProcedureOperationSpec>,
}

/// A carried procedure compiled as the editor's publication compiles it, with its stated HTTP and
/// MCP operation selections captured by slug.
#[derive(Debug, Clone, PartialEq)]
pub struct CarriedProcedure {
    pub id: Uuid,
    /// The source with its `workflow_id` rebased to `id`: the text a draft stores (D1.4).
    pub source: String,
    pub compiled: Result<CarriedBundle, CarriedDiagnostic>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CarriedBundle {
    pub requirements: Vec<crate::application::workflow::roles::RoleRequirement>,
    pub resource_requirements: Vec<ResourceRequirement>,
    /// Structured audit facts extracted directly from the compiled workflow graph and its
    /// transitive children (never regex over raw YAML).
    pub audit: ProcedureAuditSummary,
    /// Current instruction sizes of the skills attached to candidate model-only steps.
    pub step_skill_bytes: BTreeMap<String, BTreeMap<Uuid, usize>>,
}

/// Structured audit summary of a compiled procedure (and its transitive children) used by agent
/// guardrails (`plan/agent_rules.rs`) and blueprint decision-page callouts (`preview.rs`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProcedureAuditSummary {
    /// Every step type appearing in the compiled procedure or any transitive child workflow.
    pub step_kinds: BTreeSet<String>,
    /// Every agent invoked by `agent.run`, `ai.classify`, `decision.agent`, or as the direct
    /// owner of a called child workflow (`workflow.call` / `flow.repeat`), sorted by slug.
    pub invoked_agents: Vec<InvokedAgentSummary>,
    /// Step ids across root or transitive children that select an agent by unit role
    /// (`RoleNeed::Agent`), which agent-authored blueprints refuse.
    pub agent_role_steps: Vec<String>,
    /// Every `message.send`, `message.reply`, and `message.ask` step across root & children.
    pub outbound_messages: Vec<OutboundMessageSummary>,
    /// Every `channel.call` desk call (literal/dynamic `tool.call`, or via an invoked agent that
    /// holds `AgentBuiltinTool::ChannelCall`).
    pub desk_calls: Vec<DeskCallSummary>,
    /// Every HTTP operation selected on the procedure (or transitive children).
    pub http_operations: Vec<SelectedOperationSummary>,
    /// Every MCP operation selected on the procedure (or transitive children).
    pub mcp_operations: Vec<SelectedOperationSummary>,
    /// Distinct child workflow ids pinned by `workflow.call` / `flow.repeat`.
    pub child_workflows: Vec<Uuid>,
    /// Whether any `decision.human` step appears in the compiled procedure or transitive children.
    pub has_human_gate: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InvokedAgentSummary {
    pub slug: String,
    pub step_kinds: BTreeSet<String>,
    pub uses_tools: bool,
    pub existing: Option<InvokedExistingAgent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InvokedExistingAgent {
    pub agent: AgentId,
    pub principal: PrincipalId,
    pub home_unit: Option<DepartmentId>,
    pub has_provisioning_tool: bool,
    pub has_channel_call_tool: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutboundMessageSummary {
    pub step_id: String,
    pub kind: String,
    pub destination_kind: OutboundDestinationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboundDestinationKind {
    LiteralInternal,
    Dynamic,
    ReplyToSender,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeskCallSummary {
    pub step_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via_agent: Option<String>,
    pub target: DeskCallTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeskCallTarget {
    Literal { desk_slug: String },
    Dynamic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelectedOperationSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<ResourceName>,
    pub connection_slug: String,
    pub unit_slug: String,
    pub access_level: crate::entities::access_level::AccessLevel,
    pub operation: TypeName,
}

/// Why a carried source or its operations do not compile: the compiler or capture diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedDiagnostic {
    pub code: String,
    pub message: String,
    /// Field path suffix under the procedure entry (e.g. `".operations[0].http.connection"`).
    /// `None` defaults to `".source"`.
    pub field: Option<String>,
    /// Where in the source, when the compiler names a place.
    pub path: Option<String>,
}

/// A live schedule on a desk (04B, r2.5).
#[derive(Debug, Clone, PartialEq)]
pub struct PlanSchedule {
    pub id: Uuid,
    pub desk: Uuid,
    pub binding: Uuid,
    /// The binding is the company's, not the desk's: the format cannot nest it (r2.5).
    pub company_wide: bool,
    pub name: String,
    pub cadence: crate::application::blueprint::operation::LiveCadence,
    pub timezone: crate::domain::entities::schedule::ScheduleTimezone,
    pub enabled: bool,
}

/// Portable live webhook trigger fields read by Blueprint planning/export.
/// Deliberately omits `encrypted_primary_secret`, `encrypted_secondary_secret`,
/// `secondary_expires_at`, and `endpoint_key`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanWebhookTrigger {
    pub id: Uuid,
    pub desk: Uuid,
    pub binding: Uuid,
    pub slug: crate::domain::workflow::TriggerSlug,
    pub verifier: crate::domain::workflow::WebhookVerifierKind,
    pub verifier_config: serde_json::Value,
    pub filter_rules: Vec<serde_json::Value>,
    pub input_mapping: serde_json::Value,
    pub idempotency_key_path: Option<String>,
    pub max_payload_bytes: u32,
    pub max_runs_per_minute: u32,
    pub retention_days: u32,
    pub max_dedup_rows: u32,
}

/// Portable live change-watcher fields read by Blueprint planning/export.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanChangeWatcher {
    pub id: Uuid,
    pub desk: Uuid,
    pub binding: Uuid,
    pub slug: crate::domain::workflow::TriggerSlug,
    pub source_kind: crate::domain::workflow::ChangeWatchSourceKind,
    pub connection_slug: crate::domain::workflow::TriggerConnectionSlug,
    pub operation_name: crate::domain::workflow::TriggerOperationName,
    pub query_template: serde_json::Value,
    pub timezone: crate::domain::entities::schedule::ScheduleTimezone,
    pub check_interval_seconds: u32,
    pub diff_mode: crate::domain::workflow::ChangeWatchDiffModeKind,
    pub diff_config: serde_json::Value,
    pub seed_without_firing: bool,
    pub emit_on_no_change: bool,
    pub max_runs_per_poll: u32,
    pub max_runs_per_minute: u32,
    pub retention_days: u32,
    pub max_seen_items: u32,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitNeeds {
    pub slug: crate::entities::value_objects::DepartmentSlug,
    pub members: bool,
    pub roles: bool,
    /// The document archives it: its contents are counted for the plan's cost (D1.9 r7).
    pub archived: bool,
}

#[derive(Debug, Clone)]
pub struct PlanInputs {
    /// The target first, then its ancestors to the root.
    pub target: Vec<Department>,
    /// The named units that exist.
    pub units: Vec<PlanUnit>,
    /// The named addresses that exist.
    pub addresses: Vec<AddressRecord>,
    /// The named agents that exist.
    pub agents: Vec<PlanAgent>,
    /// The named skills that exist, whoever owns them.
    pub skills: Vec<PlanSkill>,
    /// The named desks and rooms that exist, with a room's roster.
    pub channels: Vec<ChannelRecord>,
    /// Stored desk overrides. An absent override inherits the department setting.
    pub desk_learning_modes: BTreeMap<Uuid, crate::entities::learning::LearningMode>,
    /// Reserved workflow IDs among the procedures named by the document.
    pub managed_learning_procedures: BTreeSet<Uuid>,
    /// The address of every principal a read list names.
    pub principals: Vec<PrincipalRecord>,
    /// The named MCP connections an agent may bind: enabled, not deleted.
    pub mcp_connections: Vec<McpConnectionRecord>,
    /// The named HTTP connections an agent may bind: enabled.
    pub http_connections: Vec<HttpConnectionRecord>,
    /// Active generated OpenAPI/GraphQL operations on the named HTTP connections.
    pub http_connection_operations: Vec<HttpConnectionOperationRecord>,
    /// Ready models: a keyed connection's models, with the connection's unit.
    pub models: Vec<ReadyModel>,
    /// The ancestor chain (self first) of every unit the read names or reaches.
    pub chains: Vec<UnitChain>,
    /// `unit_default_model` of each named unit that exists and of the target.
    pub default_models: Vec<UnitDefaultModel>,
    /// The role holders of every unit in `chains`, for the binding role check (gate 10B-P04-D1
    /// r2.4). A unit with no holders has no entry.
    pub holders: Vec<UnitHolder>,
    /// The non-automatic bindings of every desk in `channels` (D1.2).
    pub bindings: Vec<PlanBinding>,
    /// The definitions `PlanNames::procedures` names that exist.
    pub procedures: Vec<PlanProcedure>,
    /// For each person a read list may name as `run_as`, the units they manage (r2.3).
    pub managers: Vec<PersonManagement>,
    /// The planning person's principal in the company: a new binding's run-as when unstated.
    pub actor: Option<PrincipalId>,
    /// The planning person's access level: a request rule's bound (plan 11 D1.2).
    pub actor_level: crate::entities::access_level::AccessLevel,
    /// The existing units `PlanNames::request_units` names.
    pub request_units: Vec<RequestUnit>,
    /// `PlanNames::carried`, compiled, in the same order.
    pub carried: Vec<CarriedProcedure>,
    /// The schedules on the desks in `channels` (B2).
    pub schedules: Vec<PlanSchedule>,
    /// Portable webhook triggers on the desks in `channels` (zero secrets/endpoint keys).
    pub webhooks: Vec<PlanWebhookTrigger>,
    /// Portable change-watchers on the desks in `channels`.
    pub watchers: Vec<PlanChangeWatcher>,
    /// Company-wide live webhook trigger slugs mapped to their owning `workflow_binding_id`,
    /// used to refuse cross-binding slug conflicts at plan time.
    pub company_webhook_slugs:
        std::collections::BTreeMap<crate::domain::workflow::TriggerSlug, Uuid>,
    /// Company-wide live change-watcher slugs mapped to their owning `workflow_binding_id`.
    pub company_watcher_slugs:
        std::collections::BTreeMap<crate::domain::workflow::TriggerSlug, Uuid>,
    /// Owner-controlled company setting (`companies.allow_agent_procedures`).
    pub allow_agent_procedures: bool,
    /// The database clock, read with the rest; outside the digest (r2.8).
    pub now: chrono::DateTime<chrono::Utc>,
}

/// One role holder of a unit in a read chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitHolder {
    pub unit: DepartmentId,
    pub role: DepartmentRole,
    pub principal: PrincipalId,
    pub kind: crate::entities::participant::PrincipalKind,
    pub decider: bool,
}

/// One resource slot assignment read from a live desk binding, resolved in SQL against live
/// HTTP and non-deleted MCP connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveBindingResource {
    Http {
        id: Uuid,
        slug: HttpConnectionSlug,
    },
    Mcp {
        id: Uuid,
        slug: McpConnectionSlug,
    },
    /// Non-HTTP/MCP resource kind or a deleted/soft-deleted connection.
    Opaque {
        id: Uuid,
    },
}

/// A live desk binding plan may configure (D1.2 classes 2 to 4).
#[derive(Debug, Clone, PartialEq)]
pub struct PlanBinding {
    pub desk: Uuid,
    pub id: Uuid,
    pub state_revision: i64,
    pub form: LiveBindingForm,
    pub active: bool,
    /// The pinned version and the definition it belongs to.
    pub version: Uuid,
    /// The pinned version's revision number (`workflow_versions.draft_revision`).
    pub version_number: u64,
    pub definition: Uuid,
    pub params: serde_json::Value,
    pub trigger: Option<crate::domain::workflow::MessageTrigger>,
    /// The run-as person's principal in the company.
    pub run_as: PrincipalId,
    /// The binding's configured resource slots, resolved to live HTTP/MCP slugs or `Opaque`.
    pub resources: BTreeMap<ResourceName, LiveBindingResource>,
    /// Whether the escalation is not the default (r2.2).
    pub escalation: bool,
    /// Whether its definition has published a version after the pinned one (D1.6).
    pub superseded: bool,
}

/// How a live binding reads in the format.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveBindingForm {
    /// Verified against the reply template with the steps its blueprint record names (B1
    /// refinement 1, R1-F1).
    Responder {
        agent: PrincipalId,
        reply: crate::application::blueprint::document::ReplySpec,
        steps: Vec<crate::application::workflow::templates::CustomStep>,
    },
    /// Named by a desk provisioning record, but no longer the reply template's text.
    EditedResponder {
        agent: PrincipalId,
    },
    /// An unedited copy of a shipped template (r2.1).
    Template {
        name: String,
    },
    Procedure,
}

/// A company definition a `procedure` binding names.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanProcedure {
    pub id: Uuid,
    pub archived: bool,
    /// Owned by an agent: its direct workflow, never bound to a desk.
    pub agent_owned: bool,
    /// The draft revision (r2.6): an update's compare-and-set.
    pub revision: u64,
    /// The current published version, if any.
    pub published: Option<PublishedProcedure>,
    /// A draft newer than the current publication (r2.6).
    pub unpublished_draft: bool,
    /// The units whose managers may manage it (`workflow_definition_management_role`).
    pub managing_units: Vec<DepartmentId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PublishedProcedure {
    pub version: Uuid,
    pub content_hash: String,
    /// What it was published with: what a carried procedure is compared with (04C.4).
    pub title: String,
    pub description: String,
    pub source: String,
    /// Canonical publish-time HTTP/MCP selections when every captured connection is still live
    /// (not deleted or soft-deleted); `None` when any captured connection is missing.
    pub operations: Option<Vec<ProcedureOperationSpec>>,
    pub requirements: Vec<crate::application::workflow::roles::RoleRequirement>,
    pub resource_requirements: Vec<ResourceRequirement>,
    /// Structured audit summary of the currently published version (used when an agent plan
    /// activates a binding to an unchanged procedure).
    pub audit: Option<ProcedureAuditSummary>,
}

/// The units a person manages, for a `run_as` that names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonManagement {
    pub principal: PrincipalId,
    pub owner_or_admin: bool,
    /// Units they hold a managing role in (lead), each covering its descendants.
    pub units: Vec<DepartmentId>,
}

#[derive(Debug, Clone)]
pub struct PlanUnit {
    pub department: Department,
    pub budgets: Vec<BudgetRecord>,
    /// Its request rules, always read (a small set, at most `MAX_REQUEST_RULES`).
    pub requests: Vec<RequestRecord>,
    pub own_desk: Option<Uuid>,
    /// Read only when the document states `members`.
    pub members: Option<Vec<PrincipalId>>,
    /// Read only when the document states `roles`.
    pub roles: Option<Vec<RoleRecord>>,
    /// What an archive of it walks: its descendant units, the channels and the placed principals
    /// of its subtree. Read only when the document archives it (D1.9 r7).
    pub contents: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressRecord {
    pub slug: String,
    pub target: AddressTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressTarget {
    Person(PrincipalId),
    Agent(PrincipalId),
    /// A desk or room; `primary` is false for an alias.
    Channel {
        channel: Uuid,
        primary: bool,
    },
}

#[derive(Debug, Clone)]
pub struct PlanAgent {
    pub record: AgentRecord,
    /// Every unit it is a member of or holds a role in.
    pub placements: Vec<Placement>,
    /// The rows behind `record.skills`, in the same order.
    pub skills: Vec<AgentSkillRow>,
}

impl PlanAgent {
    /// Its home: the one unit it is a member of (plan 11 02A).
    pub fn home(&self) -> Option<DepartmentId> {
        self.placements
            .iter()
            .find(|placement| placement.role.is_none())
            .map(|placement| placement.unit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentSkillRow {
    pub id: Uuid,
    pub unit: DepartmentId,
    pub access_level: crate::entities::access_level::AccessLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub unit: DepartmentId,
    /// `None` for a membership.
    pub role: Option<DepartmentRole>,
}

#[derive(Debug, Clone)]
pub struct PlanSkill {
    pub id: Uuid,
    pub record: SkillRecord,
}

#[derive(Debug, Clone)]
pub struct McpConnectionRecord {
    pub id: Uuid,
    pub slug: McpConnectionSlug,
    pub unit: DepartmentId,
    pub access_level: crate::entities::access_level::AccessLevel,
    /// Matches `mcp::status_on`: enabled, at least one live tool grant, and bearer secret set when
    /// bearer auth is selected.
    pub ready: bool,
    /// The operations a binding may name now: not revoked, with a live grant.
    pub operations: Vec<McpOperationRecord>,
}

#[derive(Debug, Clone)]
pub struct McpOperationRecord {
    pub name: TypeName,
    pub version: Uuid,
    pub remote_name: String,
}

#[derive(Debug, Clone)]
pub struct HttpConnectionRecord {
    pub id: Uuid,
    pub slug: HttpConnectionSlug,
    pub origin: String,
    pub unit: DepartmentId,
    pub access_level: crate::entities::access_level::AccessLevel,
    /// Whether the connection is currently enabled (`workflow_http_connections.enabled`).
    pub enabled: bool,
    /// Matches `http::status_on`: enabled and owned-bearer secret present when required.
    pub ready: bool,
    /// Active (non-revoked) registered HTTP operations on this connection.
    pub operations: Vec<TypeName>,
}

/// Active generated OpenAPI/GraphQL operation on a company HTTP connection (no credentials).
#[derive(Debug, Clone, PartialEq)]
pub struct HttpConnectionOperationRecord {
    pub unit: DepartmentId,
    pub connection_id: Uuid,
    pub spec: crate::application::blueprint::document::HttpConnectionOperationSpec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpConnectionSummary {
    pub slug: HttpConnectionSlug,
    pub origin: String,
}

#[derive(Debug, Clone)]
pub struct ReadyModel {
    pub provider: ModelProvider,
    pub model: ModelName,
    pub unit: DepartmentId,
}

#[derive(Debug, Clone)]
pub struct UnitChain {
    pub unit: DepartmentId,
    /// `unit` first, then its ancestors to the root.
    pub chain: Vec<DepartmentId>,
}

#[derive(Debug, Clone)]
pub struct UnitDefaultModel {
    pub unit: DepartmentId,
    pub model: Option<(ModelProvider, ModelName)>,
}

#[derive(Debug, Clone)]
pub struct UnitState {
    /// The target first, then its active descendants in any order (parents name them).
    pub units: Vec<UnitRecord>,
    /// The topmost archived descendants: each stands for itself and everything under it.
    pub archived: Vec<ArchivedUnit>,
    /// The address of every principal a unit, role or room roster names; `None` when it has none.
    pub principals: Vec<PrincipalRecord>,
    /// Agents that are members of a unit of the subtree.
    pub agents: Vec<AgentRecord>,
    /// Skills owned by a unit of the subtree.
    pub skills: Vec<SkillRecord>,
    /// Desks and rooms owned by a unit of the subtree.
    pub channels: Vec<ChannelRecord>,
    /// The non-automatic bindings of those desks (plan 10 p04 D1.6), as plan reads them.
    pub bindings: Vec<PlanBinding>,
    /// The schedules on those desks (B2).
    pub schedules: Vec<PlanSchedule>,
    /// Portable webhook triggers on those desks (zero secrets/endpoint keys).
    pub webhooks: Vec<PlanWebhookTrigger>,
    /// Portable change-watchers on those desks.
    pub watchers: Vec<PlanChangeWatcher>,
    /// The procedures the subtree's units manage, but agent-owned definitions, template copies
    /// and provisioning copies (D1.6).
    pub procedures: Vec<UnitProcedure>,
    /// Active generated OpenAPI/GraphQL operations on HTTP connections owned by units in the
    /// subtree (zero secrets).
    pub http_connection_operations: Vec<HttpConnectionOperationRecord>,
}

/// A publish-time selection whose captured connection was deleted or soft-deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingProcedureOperation {
    pub slot: Option<ResourceName>,
    pub operation: TypeName,
}

/// A procedure a unit of the subtree manages.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitProcedure {
    pub unit: DepartmentId,
    pub id: Uuid,
    /// Its current publication, when it has no newer draft and every captured connection is live;
    /// `None` is omitted (`ProcedureDraft` or `ProcedureOperation`).
    pub published: Option<crate::application::blueprint::document::ProcedureSpec>,
    /// Missing/deleted capture connections on its latest published version; when non-empty, export
    /// omits the procedure and emits `Omission::ProcedureOperation` for each entry.
    pub missing_operations: Vec<MissingProcedureOperation>,
}

#[derive(Debug, Clone)]
pub struct UnitRecord {
    pub department: Department,
    pub budgets: Vec<BudgetRecord>,
    pub requests: Vec<RequestRecord>,
    pub roles: Vec<RoleRecord>,
    pub members: Vec<PrincipalId>,
    /// The desk the unit's provisioning record names (`department:{id}`); the root has none.
    pub own_desk: Option<Uuid>,
    pub mcp_connections: Vec<McpConnectionSlug>,
    /// HTTP connections owned by this unit (slug + origin).
    pub http_connections: Vec<HttpConnectionSummary>,
    pub model_connections: Vec<ModelConnectionRecord>,
    pub knowledge_documents: u64,
}

#[derive(Debug, Clone)]
pub struct ArchivedUnit {
    pub parent: DepartmentId,
    pub slug: crate::entities::value_objects::DepartmentSlug,
}

/// A live request rule of a unit: the asking unit and its level (plan 11 D1.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecord {
    pub from: DepartmentId,
    pub from_slug: crate::entities::value_objects::DepartmentSlug,
    pub max_level: crate::entities::access_level::AccessLevel,
}

/// An existing unit a request rule names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestUnit {
    pub id: DepartmentId,
    pub slug: crate::entities::value_objects::DepartmentSlug,
    pub archived: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct BudgetRecord {
    pub period: BudgetPeriod,
    pub cap_micros: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct RoleRecord {
    pub role: DepartmentRole,
    pub principal: PrincipalId,
    pub decider: bool,
}

#[derive(Debug, Clone)]
pub struct ModelConnectionRecord {
    pub provider: ModelProvider,
    /// The unit's default model comes from this connection.
    pub default: bool,
}

#[derive(Debug, Clone)]
pub struct PrincipalRecord {
    pub id: PrincipalId,
    pub slug: Option<PrincipalSlug>,
    /// An agent, which has one home (plan 11 02A); a person otherwise.
    pub agent: bool,
}

/// An agent as its editor writes it: the agent row, its principal setting and its draft bindings
/// and skills.
#[derive(Debug, Clone)]
pub struct AgentRecord {
    pub id: AgentId,
    pub principal: PrincipalId,
    pub slug: PrincipalSlug,
    pub name: String,
    pub description: Option<String>,
    pub system_prompt: Option<String>,
    pub model: Option<(ModelProvider, ModelName)>,
    pub native_permissions: LocalPermissions,
    pub open_to_public: bool,
    /// In the agent's order.
    pub bindings: Vec<BindingRecord>,
    /// In the agent's order, by slug whoever owns them.
    pub skills: Vec<SkillSlug>,
}

/// One draft binding, reduced to what a document can say about it.
#[derive(Debug, Clone)]
pub enum BindingRecord {
    Builtin {
        alias: AgentToolAlias,
        tool: AgentBuiltinTool,
    },
    Mcp {
        alias: AgentToolAlias,
        connection: McpConnectionSlug,
        operation: TypeName,
        /// The connection row, reviewed version and remote name the binding pins.
        connection_id: Uuid,
        reviewed_version: Uuid,
        remote_name: String,
    },
    Http {
        alias: AgentToolAlias,
        connection: HttpConnectionSlug,
        operation: TypeName,
        connection_id: Uuid,
    },
    Workflow {
        alias: AgentToolAlias,
        binding: Uuid,
    },
}

#[derive(Debug, Clone)]
pub struct SkillRecord {
    pub unit: DepartmentId,
    pub slug: SkillSlug,
    pub current_revision_id: Uuid,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub required_tools: Vec<TypeName>,
    pub files: u64,
}

#[derive(Debug, Clone)]
pub struct ChannelRecord {
    pub channel: Channel,
    /// A room's roster; empty for a desk.
    pub roster: Vec<PrincipalId>,
}

/// Apply a planned document (plan 10 p03, gate `10B-P03-D1` r2).
#[derive(Debug, Clone)]
pub struct ApplyCommand {
    pub company: CompanyId,
    /// Always a person: a `WorkflowActor` is a signed-in account.
    pub actor: crate::application::workflow::WorkflowActor,
    pub target: DepartmentId,
    pub blueprint: crate::application::blueprint::document::Blueprint,
    pub document_digest: String,
    /// The digest of the plan the person previewed.
    pub plan_digest: String,
    /// The client's idempotency key, 1–128 bytes.
    pub key: String,
    /// The deployment's spam scanning, which the agent owner's public-ingress interlock reads.
    pub spam: crate::application::use_cases::agent::SpamScanning,
    /// A person's own apply, or an agent's proposal a person approved (p05, C003 items 3–4).
    pub origin: ApplyOrigin,
}

/// Who proposed an apply. The actor is always the person who applies or approved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOrigin {
    Person,
    Agent(AgentProposal),
}

/// An agent's proposal (p05 05B.8): the run and invocation that made it, the proposing agent,
/// and what the plan's agent rules read (gate `10B-P05-D1` D1.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProposal {
    pub run: Uuid,
    pub invocation: Uuid,
    pub proposer: crate::entities::transport::PrincipalId,
    pub proposer_label: String,
    /// The run's own unit: the target must be at or below it.
    pub own_unit: DepartmentId,
    /// The agents the run froze at admission: the plan changes none of them.
    pub selected_agents: Vec<crate::application::blueprint::operation::AgentKey>,
}

impl ApplyOrigin {
    /// The origin the plan reads.
    pub fn plan_origin(&self) -> crate::application::blueprint::operation::Origin {
        use crate::application::blueprint::operation::Origin;
        match self {
            Self::Person => Origin::Person,
            Self::Agent(proposal) => Origin::Agent {
                own_unit: proposal.own_unit,
                selected_agents: proposal.selected_agents.clone(),
            },
        }
    }
}

/// One applied document, as recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Application {
    pub id: Uuid,
    pub operations: Vec<SummaryOperation>,
    /// A replay of an earlier apply with the same key and fingerprint.
    #[serde(skip)]
    pub replayed: bool,
}

impl Application {
    /// The addresses the apply created: each create's slug (05B.8's success receipt).
    pub fn created(&self) -> Vec<&str> {
        const CREATES: [&str; 5] = [
            "create_unit",
            "create_agent",
            "create_desk",
            "create_room",
            "set_up_own_desk",
        ];
        self.operations
            .iter()
            .filter(|operation| CREATES.contains(&operation.op.as_str()))
            .filter_map(|operation| operation.slug.as_deref())
            .collect()
    }
}

/// An operation in the application's summary: its kind and the names it touched, no texts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryOperation {
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
}

/// Why an apply changed nothing.
#[derive(Debug)]
pub enum ApplyRefusal {
    /// The document plans to another digest now; `plan_digest` is the fresh one.
    Stale { plan_digest: String },
    /// The document no longer plans.
    Refused(crate::application::blueprint::operation::Refusals),
    /// The key was used for another document, actor or target.
    KeyConflict,
    /// The apply ran past `APPLY_DEADLINE` before its last step.
    Deadline,
    /// The owner of step `index` refused it.
    Operation {
        index: usize,
        op: String,
        error: crate::app_error::AppError,
    },
}

#[async_trait]
pub trait BlueprintApply: Send + Sync {
    async fn apply(&self, command: ApplyCommand) -> AppResult<Result<Application, ApplyRefusal>>;
}
