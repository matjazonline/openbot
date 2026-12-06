//! The preview response (02D.3): the plan's operations, each marked with whether the viewer could
//! perform it, long texts bounded, and the refusals. The marks are the viewer's and are not part of
//! the digest.
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use uuid::Uuid;

use super::operation::{
    Authority, ChangePlan, MAX_PLAN_COST, Operation, Refusal, Refusals, Skipped, Step, UnitRef,
};
use super::plan;
use crate::app_error::{AppError, AppResult};
use crate::application::ports::blueprint::{AddressTarget, PlanInputs};

/// A before/after pair (or a single text) at or over this many bytes is returned as digests.
pub const MAX_INLINE_TEXT_BYTES: usize = 64 * 1024;

#[derive(Debug, Serialize)]
pub struct Preview {
    /// Absent when there are refusals.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_digest: Option<String>,
    pub document_digest: String,
    pub operations: Vec<Value>,
    pub skipped: Vec<Skipped>,
    pub refusals: Vec<Refusal>,
    pub truncated: bool,
    /// What applying the plan costs of the `max_cost` one apply holds (0 when refused), so a
    /// larger document can be applied in parts.
    pub cost: u32,
    pub max_cost: u32,
    /// The address of each person or agent the response names by id.
    pub principals: BTreeMap<String, String>,
}

pub fn view(
    outcome: Result<ChangePlan, Refusals>,
    document_digest: String,
    inputs: &PlanInputs,
    viewer: &plan::Viewer,
) -> AppResult<Preview> {
    let mut principals: BTreeMap<String, String> = inputs
        .principals
        .iter()
        .filter_map(|principal| {
            Some((
                principal.id.to_string(),
                principal.slug.as_ref()?.to_string(),
            ))
        })
        .collect();
    for address in &inputs.addresses {
        if let AddressTarget::Person(principal) | AddressTarget::Agent(principal) = address.target {
            principals.insert(principal.to_string(), address.slug.clone());
        }
    }
    match outcome {
        Err(refusals) => Ok(Preview {
            plan_digest: None,
            document_digest,
            operations: Vec::new(),
            skipped: Vec::new(),
            refusals: refusals.list,
            truncated: refusals.truncated,
            cost: 0,
            max_cost: MAX_PLAN_COST,
            principals,
        }),
        Ok(change) => {
            let mut operations = Vec::with_capacity(change.steps.len());
            for step in &change.steps {
                let mut value = serde_json::to_value(step).map_err(|error| {
                    AppError::Internal(format!("plan serialization failed: {error}"))
                })?;
                bound_texts(&mut value);
                if let Value::Object(object) = &mut value {
                    object.insert(
                        "permitted".into(),
                        Value::Bool(plan::permitted(step, viewer, inputs)),
                    );
                    // The unit it belongs to and its call-outs, for a page that shows the plan.
                    object.insert("group".into(), Value::String(unit_label(step, inputs)));
                    object.insert(
                        "callouts".into(),
                        Value::from(callouts(&step.operation, inputs, None)),
                    );
                }
                operations.push(value);
            }
            Ok(Preview {
                plan_digest: Some(change.plan_digest),
                document_digest: change.document_digest,
                operations,
                skipped: change.skipped,
                refusals: Vec::new(),
                truncated: false,
                cost: plan::cost::cost(&change.steps, inputs),
                max_cost: MAX_PLAN_COST,
                principals,
            })
        }
    }
}

/// Replace a long before/after pair, or any other long text, by `{sha256, bytes}`.
fn bound_texts(value: &mut Value) {
    match value {
        Value::Object(object) => {
            let pair = |key: &str| object.get(key).map_or(Some(0), text_len);
            if let (Some(from), Some(to)) = (pair("from"), pair("to"))
                && object.contains_key("from")
                && from + to >= MAX_INLINE_TEXT_BYTES
            {
                for key in ["from", "to"] {
                    if let Some(side) = object.get_mut(key) {
                        digest_text(side);
                    }
                }
                return;
            }
            for child in object.values_mut() {
                bound_texts(child);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(bound_texts),
        Value::String(text) if text.len() >= MAX_INLINE_TEXT_BYTES => digest_text(value),
        _ => {}
    }
}

/// The byte length of a text side (`null` is empty); `None` for anything else.
fn text_len(value: &Value) -> Option<usize> {
    match value {
        Value::String(text) => Some(text.len()),
        Value::Null => Some(0),
        _ => None,
    }
}

fn digest_text(value: &mut Value) {
    if let Value::String(text) = value {
        *value = serde_json::json!({
            "sha256": format!("{:x}", Sha256::digest(text.as_bytes())),
            "bytes": text.len(),
        });
    }
}

/// What a reviewer must not miss in one operation (06A.3, 05C.3): tool grants, public and desk
/// access changes, budgets, archives and run-as identities. `archived` lists, for each unit an
/// operation archives, the agents placed in its subtree, when the caller read them.
pub fn callouts(
    operation: &Operation,
    inputs: &PlanInputs,
    archived: Option<&BTreeMap<Uuid, Vec<String>>>,
) -> Vec<String> {
    let tools = |granted: &[super::operation::ResolvedTool]| {
        let mut items = Vec::new();
        let names: Vec<String> = granted
            .iter()
            .map(|tool| tool.alias().as_str().to_owned())
            .collect();
        if !names.is_empty() {
            items.push(format!("Grants tools: {}", names.join(", ")));
        }
        for tool in granted {
            if let super::operation::ResolvedTool::Http {
                alias,
                connection,
                operation,
            } = tool
            {
                let (slug, level) = inputs
                    .http_connections
                    .iter()
                    .find(|row| row.id == *connection)
                    .map(|row| (row.slug.to_string(), row.access_level.as_i16().to_string()))
                    .unwrap_or_else(|| (connection.to_string(), "unknown".to_owned()));
                items.push(format!(
                    "HTTP tool `{}`: connection `{slug}` (access level {level}), operation `{operation}`",
                    alias.as_str()
                ));
            }
        }
        items
    };
    let mut notes = Vec::new();
    match operation {
        Operation::CreateAgent(agent) => {
            notes.extend(tools(&agent.tools));
            if agent.open_to_public == Some(true) {
                notes.push("Opens the agent to the public".into());
            }
        }
        Operation::UpdateAgent { changes, .. } => {
            if let Some(change) = &changes.tools {
                notes.extend(tools(&change.to));
            }
            if changes
                .open_to_public
                .as_ref()
                .is_some_and(|change| change.to)
            {
                notes.push("Opens the agent to the public".into());
            }
        }
        Operation::SetBudget {
            period, from, to, ..
        } => notes.push(format!(
            "Budget ({}): {} → {}",
            serde_json::to_value(period)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_default(),
            from.map_or_else(|| "none".to_owned(), |value| value.to_string()),
            to.map_or_else(|| "none".to_owned(), |value| value.to_string()),
        )),
        Operation::SetRequestRule {
            asking_slug,
            from,
            to,
            ..
        } => notes.push(format!(
            "Requests from `{asking_slug}`: {} → {}",
            from.map_or_else(|| "none".to_owned(), |level| level.label().to_owned()),
            to.map_or_else(|| "none".to_owned(), |level| level.label().to_owned()),
        )),
        Operation::ArchiveUnit { unit } => notes.push(match archived.map(|read| read.get(unit)) {
            None => "Archives the unit and everything under it".into(),
            Some(Some(agents)) if !agents.is_empty() => {
                format!("Archives the unit; affects agents: {}", agents.join(", "))
            }
            Some(_) => "Archives the unit; no agent is placed in it".into(),
        }),
        Operation::CreateDesk { settings, .. }
        | Operation::CreateRoom { settings, .. }
        | Operation::SetUpOwnDesk { settings, .. } => notes.extend(access(
            settings.access.as_ref(),
            settings.allowlist.as_deref(),
            settings.third_parties,
        )),
        Operation::UpdateDesk { changes, .. } | Operation::UpdateRoom { changes, .. } => notes
            .extend(access(
                changes.access.as_ref().map(|change| &change.to),
                changes
                    .allowlist
                    .as_ref()
                    .map(|change| change.to.as_slice()),
                changes.third_parties.as_ref().map(|change| change.to),
            )),
        Operation::CreateBinding {
            run_as, resources, ..
        } => {
            notes.push(match run_as {
                Some(principal) => format!("Runs as {}", principal_label(*principal, inputs)),
                None => "Runs as the approving person".into(),
            });
            for (slot, resource) in resources {
                notes.push(format!(
                    "Binds resource slot `{slot}` to {}",
                    binding_resource_label(resource, inputs)
                ));
            }
        }
        Operation::UpdateBinding { changes, .. } => {
            if let Some(change) = &changes.run_as {
                notes.push(format!(
                    "Runs as {} instead of {}",
                    principal_label(change.to, inputs),
                    principal_label(change.from, inputs)
                ));
            }
            if let Some(change) = &changes.resources {
                for (slot, resource) in &change.to {
                    if change.from.get(slot) != Some(resource) {
                        notes.push(format!(
                            "Binds resource slot `{slot}` to {}",
                            binding_resource_label(resource, inputs)
                        ));
                    }
                }
            }
        }
        Operation::CreateProcedure { content, .. } => {
            notes.extend(procedure_operation_callouts(&content.operations, inputs));
        }
        Operation::UpdateProcedure { changes, .. } => {
            if let Some(change) = &changes.operations
                && let Some(operations) = &change.to
            {
                notes.extend(procedure_operation_callouts(operations, inputs));
            }
        }
        _ => {}
    }
    notes
}

fn binding_resource_label(
    resource: &super::operation::ResolvedBindingResource,
    inputs: &PlanInputs,
) -> String {
    use super::operation::ResolvedBindingResource;
    match resource {
        ResolvedBindingResource::Http { id, slug } => {
            let level = inputs
                .http_connections
                .iter()
                .find(|row| row.id == id.as_uuid())
                .map(|row| format!(" (access level {})", row.access_level.as_i16()))
                .unwrap_or_default();
            format!("HTTP connection `{slug}`{level}")
        }
        ResolvedBindingResource::Mcp { slug, .. } => format!("MCP connection `{slug}`"),
        ResolvedBindingResource::Opaque { id } => format!("resource `{}`", id.as_uuid()),
    }
}

fn procedure_operation_callouts(
    operations: &[super::document::ProcedureOperationSpec],
    inputs: &PlanInputs,
) -> Vec<String> {
    use super::document::ProcedureOperationTarget;
    operations
        .iter()
        .map(|entry| {
            let slot = entry
                .slot
                .as_ref()
                .map_or_else(String::new, |slot| format!(" on slot `{slot}`"));
            match &entry.target {
                ProcedureOperationTarget::Http(http) => {
                    let level = inputs
                        .http_connections
                        .iter()
                        .find(|row| row.slug == http.connection)
                        .map(|row| format!(" (access level {})", row.access_level.as_i16()))
                        .unwrap_or_default();
                    format!(
                        "Captures HTTP operation `{}` from `{}`{level}{slot}",
                        http.operation, http.connection
                    )
                }
                ProcedureOperationTarget::Mcp(mcp) => format!(
                    "Captures MCP operation `{}` from `{}`{slot}",
                    mcp.operation, mcp.connection
                ),
            }
        })
        .collect()
}

fn principal_label(
    principal: crate::entities::transport::PrincipalId,
    inputs: &PlanInputs,
) -> String {
    let id = principal.to_string();
    inputs
        .principals
        .iter()
        .find(|record| record.id == principal)
        .and_then(|record| record.slug.as_ref().map(ToString::to_string))
        .unwrap_or(id)
}

/// The unit an operation belongs to: the unit it names, else the unit whose manager it checks,
/// else the target.
pub fn unit_label(step: &Step, inputs: &PlanInputs) -> String {
    let named = match &step.operation {
        Operation::CreateUnit(unit) => return unit.slug.to_string(),
        Operation::SetUpOwnDesk { unit, .. } => return unit.to_string(),
        Operation::RestoreUnit { unit }
        | Operation::ArchiveUnit { unit }
        | Operation::UpdateUnit { unit, .. } => Some(UnitRef::Existing(*unit)),
        Operation::CreateAgent(agent) => Some(agent.unit.clone()),
        Operation::AddMember { unit, .. }
        | Operation::AssignRole { unit, .. }
        | Operation::RemoveMember { unit, .. }
        | Operation::ClearRole { unit, .. }
        | Operation::CreateDesk { unit, .. }
        | Operation::CreateRoom { unit, .. }
        | Operation::SetBudget { unit, .. }
        | Operation::SetRequestRule { unit, .. }
        | Operation::CreateProcedure { unit, .. } => Some(unit.clone()),
        _ => None,
    };
    let unit = named.or_else(|| match &step.authority {
        Authority::Unit(unit) => Some(unit.clone()),
        Authority::Root | Authority::Owner | Authority::CompanyAdmin => inputs
            .target
            .last()
            .map(|root| UnitRef::Existing(root.id.as_uuid())),
        Authority::Agent(agent) => inputs
            .agents
            .iter()
            .find(|candidate| candidate.record.id == *agent)
            .and_then(|agent| agent.home())
            .map(|home| UnitRef::Existing(home.as_uuid())),
        _ => None,
    });
    match unit {
        Some(UnitRef::New(slug)) => slug.to_string(),
        Some(UnitRef::Existing(id)) => unit_slug(id, inputs),
        None => inputs
            .target
            .first()
            .map_or_else(String::new, |target| target.slug.to_string()),
    }
}

fn unit_slug(id: Uuid, inputs: &PlanInputs) -> String {
    inputs
        .target
        .iter()
        .chain(inputs.units.iter().map(|unit| &unit.department))
        .find(|department| department.id.as_uuid() == id)
        .map_or_else(|| id.to_string(), |department| department.slug.to_string())
}

/// The access a desk or room is given: who may write it and from where.
fn access(
    access: Option<&crate::application::blueprint::document::DeskAccess>,
    allowlist: Option<&[crate::entities::value_objects::EmailAddress]>,
    third_parties: Option<bool>,
) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(access) = access {
        let access = serde_json::to_value(access)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        notes.push(format!("Access: {access}"));
    }
    if let Some(allowlist) = allowlist.filter(|list| !list.is_empty()) {
        notes.push(format!(
            "Allows writers: {}",
            allowlist
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if third_parties == Some(true) {
        notes.push("Accepts mail from third parties".into());
    }
    notes
}
