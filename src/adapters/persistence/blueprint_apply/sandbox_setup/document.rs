//! The internal setup envelope. It is separate from Blueprint's parser and request types.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        agent::ApprovedActionPolicy,
        blueprint::{
            canonical,
            document::{Blueprint, Omission},
        },
        ports::sandbox_setup::SetupLoss,
        workflow::{publication::ToolSnapshot, registry::ToolContract},
    },
    domain::workflow::CompanyId,
    entities::{transport::PrincipalId, value_objects::DepartmentSlug},
};

pub(super) const VERSION: u32 = 1;
pub(super) const MAX_SETUP_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_ASSET_BYTES: usize = 48 * 1024 * 1024;
pub(super) const MAX_ATTACHMENT_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MAX_ASSETS: usize = 3;
pub(super) const MAX_PEOPLE: i64 = 512;
pub(super) const MAX_STUBS: i64 = 256;
pub(super) const MAX_OPERATIONS: i64 = 512;
pub(super) const MAX_SELECTED_DOCUMENTS: usize = 64;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetupDocument {
    pub format: u32,
    pub source: CompanyId,
    pub ceiling: i16,
    pub base_blueprint_digest: String,
    pub blueprint: Blueprint,
    pub people: Vec<Person>,
    pub stubs: Vec<Stub>,
    pub agents: BTreeMap<String, Option<ActiveAgent>>,
    pub learning: Vec<super::learning::ManagedPass>,
    pub bindings: Vec<super::binding_setup::BindingDetails>,
    pub responders: Vec<super::responders::Responder>,
    pub workflow_graph: super::workflow_graph::Graph,
    pub inherited_losses: Vec<SetupLoss>,
    pub assets: BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct ActiveAgent {
    pub model: Option<crate::application::agent::ModelSettings>,
    pub instructions: String,
    pub native_permissions: crate::domain::local_agents::LocalPermissions,
    pub skills: Vec<ActiveSkill>,
    pub tools: Vec<ActiveTool>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct ActiveTool {
    pub alias: crate::entities::agent_capability::AgentToolAlias,
    pub source: ActiveToolSource,
    pub contract_digest: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) enum ActiveToolSource {
    Builtin {
        tool: crate::entities::agent_capability::AgentBuiltinTool,
    },
    Http {
        original: Uuid,
        operation: crate::domain::workflow::TypeName,
    },
    Mcp {
        original: Uuid,
        operation: crate::domain::workflow::TypeName,
        remote_name: crate::domain::entities::mcp::McpToolName,
    },
    Workflow {
        selection: super::workflow_graph::WorkflowSelection,
        policy: WorkflowToolPolicy,
    },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct WorkflowToolPolicy {
    pub capability: crate::domain::workflow::TypeName,
    pub effect: crate::application::agent::ActionEffect,
    pub recovery: crate::application::agent::ActionRecovery,
    pub approval_required: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct ActiveSkill {
    pub slug: String,
    pub historical: Option<usize>,
    pub content_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Person {
    pub original: PrincipalId,
    pub label: String,
    pub address: String,
    pub root_level: i16,
    pub root_owner: bool,
    pub root_admin: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stub {
    pub original: Uuid,
    pub unit: DepartmentSlug,
    pub connection: Connection,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Connection {
    Model {
        provider: String,
        models: Vec<String>,
        is_default: bool,
    },
    Http {
        slug: String,
        origin: String,
        enabled: bool,
        level: i16,
        integration: bool,
        operations: Vec<Operation>,
    },
    Mcp {
        slug: String,
        endpoint: String,
        enabled: bool,
        level: i16,
        integration: bool,
        discovery: Vec<crate::entities::mcp::McpDiscoveredTool>,
        grants: Vec<crate::entities::mcp::McpToolName>,
        operations: Vec<Operation>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Operation {
    pub contract: ToolContract,
    pub policy: ApprovedActionPolicy,
    pub approval: bool,
}

impl Operation {
    pub fn from_snapshot(
        source: CompanyId,
        snapshot: ToolSnapshot,
        approval: bool,
    ) -> AppResult<Self> {
        if snapshot.company_id != source
            || snapshot.contract.connection.is_some()
            || snapshot.workflow.is_some()
        {
            return Err(invalid("stub operation scope changed"));
        }
        Ok(Self {
            contract: snapshot.contract,
            policy: snapshot.policy,
            approval,
        })
    }

    pub fn snapshot(&self, company: CompanyId) -> ToolSnapshot {
        ToolSnapshot {
            company_id: company,
            contract: self.contract.clone(),
            policy: self.policy.clone(),
            workflow: None,
        }
    }
}

impl Connection {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Model { .. } => "model",
            Self::Http { .. } => "http",
            Self::Mcp { .. } => "mcp",
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Model { provider, .. } => provider,
            Self::Http { slug, .. } | Self::Mcp { slug, .. } => slug,
        }
    }

    pub fn level(&self) -> i16 {
        match self {
            Self::Model { .. } => 0,
            Self::Http { level, .. } | Self::Mcp { level, .. } => *level,
        }
    }
}

pub(super) struct Capture {
    pub document: SetupDocument,
    pub assets: BTreeMap<String, Vec<u8>>,
}

impl Capture {
    pub fn new(mut document: SetupDocument, assets: BTreeMap<String, Vec<u8>>) -> AppResult<Self> {
        canonical::normalize(&mut document.blueprint);
        document
            .people
            .sort_by_key(|person| person.original.as_uuid());
        document
            .stubs
            .sort_by_key(|stub| (stub.connection.kind(), stub.original));
        document.assets = assets
            .iter()
            .map(|(kind, bytes)| (kind.clone(), asset_digest(bytes)))
            .collect();
        let capture = Self { document, assets };
        capture.validate()?;
        Ok(capture)
    }

    pub fn bytes(&self) -> AppResult<Vec<u8>> {
        let value =
            serde_json::to_value(&self.document).map_err(|_| invalid("invalid setup document"))?;
        let bytes = serde_json::to_vec(&value).map_err(|_| invalid("invalid setup document"))?;
        if bytes.len() > MAX_SETUP_BYTES {
            return Err(bound("clone setup metadata", MAX_SETUP_BYTES));
        }
        Ok(bytes)
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.document.format != VERSION || self.assets.len() > MAX_ASSETS {
            return Err(invalid("unsupported setup snapshot"));
        }
        if self.document.people.len() > MAX_PEOPLE as usize {
            return Err(bound("stand-ins", MAX_PEOPLE as usize));
        }
        if self.document.stubs.len() > MAX_STUBS as usize {
            return Err(bound("connection stubs", MAX_STUBS as usize));
        }
        if self.document.assets.len() != self.assets.len() {
            return Err(invalid("setup snapshot assets are incomplete"));
        }
        for (kind, bytes) in &self.assets {
            if bytes.len() > MAX_ASSET_BYTES {
                return Err(bound("snapshot asset bytes", MAX_ASSET_BYTES));
            }
            if self
                .document
                .assets
                .get(kind)
                .is_none_or(|digest| *digest != asset_digest(bytes))
            {
                return Err(invalid("setup snapshot asset checksum changed"));
            }
        }
        clone_omissions(&self.document.blueprint.omitted)?;
        self.bytes()?;
        Ok(())
    }
}

pub(super) fn asset_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn setup_digest(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"openbot sandbox setup v1:");
    digest.update(bytes);
    format!("{:x}", digest.finalize())
}

pub(super) fn invalid(reason: &str) -> AppError {
    AppError::BadRequest(format!("Cannot install sandbox setup: {reason}."))
}

pub(super) fn bound(label: &str, max: usize) -> AppError {
    invalid(&format!("the {label} limit is {max}"))
}

/// These variants are carried through setup extensions and only become omissions when an
/// owning capture or binding cannot include the named item. Ordinary export remains unchanged.
pub(super) fn clone_omissions(omissions: &[Omission]) -> AppResult<Vec<SetupLoss>> {
    omissions.iter().filter_map(|omission| Some(match omission {
        Omission::ModelConnection { .. } | Omission::McpConnection { .. } | Omission::HttpConnection { .. }
        | Omission::WorkflowTool { .. } | Omission::BindingEscalation { .. } | Omission::SkillFiles { .. } => return None,
        Omission::KnowledgeDocuments { unit, count } => Ok(loss(unit, "Knowledge excluded by default", false, *count)),
        Omission::ArchivedUnit { unit } => Ok(loss(unit, "Archived unit", false, 1)),
        Omission::SpentSchedule { desk, .. } => Ok(loss(desk, "Spent schedule", false, 1)),
        Omission::BindingResources { desk, .. } => Ok(loss(desk, "Missing or unsupported binding resources", true, 1)),
        Omission::UnaddressedMember { unit, count } => Ok(loss(unit, "Unaddressed member", true, *count)),
        Omission::BindingRunAs { desk, .. } => Ok(loss(desk, "No eligible mapped run-as seat", true, 1)),
        Omission::AmbiguousBindings { desk } => Ok(loss(desk, "Ambiguous bindings", true, 1)),
        Omission::Binding { desk, reason, .. } => Ok(loss(desk, match reason {
            crate::application::blueprint::document::BindingOmission::EditedResponder => "Edited responder",
            crate::application::blueprint::document::BindingOmission::UnaddressedAgent => "Unaddressed agent",
            crate::application::blueprint::document::BindingOmission::SupersededVersion => "Superseded binding version",
        }, true, 1)),
        Omission::Schedules { desk, count, .. } => Ok(loss(desk, "Unwritten binding schedules", true, *count)),
        Omission::AmbiguousSchedules { desk, .. } => Ok(loss(desk, "Ambiguous schedules", true, 1)),
        Omission::CompanyWideSchedule { desk, count } => Ok(loss(desk, "Company-wide schedules", true, *count)),
        Omission::ProcedureDraft { unit, .. } => Ok(loss(unit, "Unwritten procedure draft", false, 1)),
        Omission::ProcedureOperation { procedure, .. } => Ok(loss(procedure, "Missing procedure operation", true, 1)),
        Omission::ProcedureLeftOut { .. } => Err(invalid("MAX_PROCEDURES or MAX_DOCUMENT_BYTES omitted a procedure")),
    })).collect()
}

pub(in crate::adapters::persistence::blueprint_apply) const UNAVAILABLE_BINDING_SEAT: &str =
    "No eligible mapped run-as seat";
pub(in crate::adapters::persistence::blueprint_apply) const UNAVAILABLE_SCHEDULE_BINDING: &str =
    "Schedule omitted with its ineligible binding";
pub(in crate::adapters::persistence::blueprint_apply) const UNAVAILABLE_WEBHOOK_BINDING: &str =
    "Webhook omitted with its ineligible binding";
pub(in crate::adapters::persistence::blueprint_apply) const UNAVAILABLE_WATCHER_BINDING: &str =
    "Change watcher omitted with its ineligible binding";

pub(in crate::adapters::persistence::blueprint_apply) fn loss(
    object: &impl ToString,
    reason: &str,
    unfaithful: bool,
    count: u64,
) -> SetupLoss {
    SetupLoss {
        object: object.to_string(),
        reason: reason.to_owned(),
        unfaithful,
        count,
    }
}

/// A frozen attempt repeats its inherited fidelity losses. A single loss present in both the
/// snapshot and the fresh apply is still one reportable category with the larger observed count.
pub(super) fn carry_losses(current: Vec<SetupLoss>, inherited: Vec<SetupLoss>) -> Vec<SetupLoss> {
    fn counts(losses: Vec<SetupLoss>) -> BTreeMap<(String, String, bool), u64> {
        let mut tallies = BTreeMap::new();
        for loss in losses {
            let count = tallies
                .entry((loss.object, loss.reason, loss.unfaithful))
                .or_insert(0u64);
            *count = count.saturating_add(loss.count);
        }
        tallies
    }
    let mut tallies = counts(current);
    for (key, previous) in counts(inherited) {
        let count = tallies.entry(key).or_default();
        *count = (*count).max(previous);
    }
    tallies
        .into_iter()
        .map(|((object, reason, unfaithful), count)| SetupLoss {
            object,
            reason,
            unfaithful,
            count,
        })
        .collect()
}
