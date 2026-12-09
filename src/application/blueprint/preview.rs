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
                        Value::from(callouts_for_plan(
                            &step.operation,
                            inputs,
                            None,
                            &change.live_desk_switches,
                            &change.steps,
                            change.agent_origin,
                        )),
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
    callouts_for_plan(operation, inputs, archived, &[], &[], false)
}

/// The callout on a step that starts a change-watcher: the apply checks its operation after its
/// last step and is refused if the watcher cannot poll it (finding 03 #10, D11 r2).
fn watcher_check_callout(connection: &str, operation: &str) -> String {
    format!(
        "Applying checks that `{connection}`.`{operation}` is a read-only operation this desk can \
         reach; the apply is refused if it is not"
    )
}

/// Call-outs for `operation`, including procedure audit summaries, binding resource slots,
/// live-desk switch warnings, and agent-origin notices (`builder-workflow` 03A).
pub fn callouts_for_plan(
    operation: &Operation,
    inputs: &PlanInputs,
    archived: Option<&BTreeMap<Uuid, Vec<String>>>,
    live_desk_switches: &[super::operation::LiveDeskSwitch],
    steps: &[Step],
    agent_origin: bool,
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
            target,
            active,
            run_as,
            resources,
            ..
        } => {
            notes.push(match run_as {
                Some(principal) => format!("Runs as {}", principal_label(*principal, inputs)),
                None => "Runs as the approving person".into(),
            });
            notes.push(if *active {
                "Binding state: active on apply".into()
            } else {
                "Binding state: starts paused".into()
            });
            for (slot, resource) in resources {
                notes.push(format!(
                    "Binds resource slot `{slot}` → {}",
                    binding_resource_label(resource, inputs)
                ));
            }
            if agent_origin
                && *active
                && let super::operation::BindingTarget::Procedure {
                    id,
                    version: super::operation::ProcedureVersion::Published(_),
                } = target
                && let Some(audit) = inputs
                    .procedures
                    .iter()
                    .find(|p| p.id == *id)
                    .and_then(|p| p.published.as_ref())
                    .and_then(|p| p.audit.as_ref())
            {
                notes.extend(procedure_audit_callouts(audit, steps, inputs, false));
            }
        }
        Operation::UpdateBinding { binding, changes } => {
            let live = inputs.bindings.iter().find(|row| row.id == *binding);
            if let Some(switch) = live_desk_switches
                .iter()
                .find(|switch| switch.binding == *binding)
            {
                notes.push(format!(
                    "Live desk `{}` switches from version {} to this change on approval",
                    switch.desk_slug, switch.from_version_number
                ));
            }
            if let Some(change) = &changes.run_as {
                notes.push(format!(
                    "Runs as {} instead of {}",
                    principal_label(change.to, inputs),
                    principal_label(change.from, inputs)
                ));
            }
            if let Some(live) = live
                && (changes.version.is_some() || changes.resources.is_some())
            {
                notes.push(if live.active {
                    "Binding state: remains active".into()
                } else {
                    "Binding state: remains paused".into()
                });
            }
            if let Some(change) = &changes.resources {
                for (slot, resource) in &change.to {
                    if change.from.get(slot) != Some(resource) {
                        notes.push(format!(
                            "Binds resource slot `{slot}` → {}",
                            binding_resource_label(resource, inputs)
                        ));
                    }
                }
            }
        }
        Operation::SetBindingActive { binding, active } => {
            notes.push(if *active {
                "Binding state: activates binding".into()
            } else {
                "Binding state: pauses binding".into()
            });
            if agent_origin
                && *active
                && let Some(live) = inputs.bindings.iter().find(|row| row.id == *binding)
                && !steps.iter().any(|s| {
                    matches!(
                        &s.operation,
                        Operation::CreateProcedure { id, .. } if *id == live.definition
                    ) || matches!(
                        &s.operation,
                        Operation::UpdateProcedure { procedure, .. } if *procedure == live.definition
                    )
                })
                && let Some(audit) = inputs
                    .procedures
                    .iter()
                    .find(|p| p.id == live.definition)
                    .and_then(|p| p.published.as_ref())
                    .and_then(|p| p.audit.as_ref())
            {
                notes.extend(procedure_audit_callouts(audit, steps, inputs, false));
            }
        }
        Operation::CreateProcedure { id, content, .. } => {
            if let Some(audit) = carried_audit(*id, inputs) {
                notes.extend(procedure_audit_callouts(audit, steps, inputs, agent_origin));
            } else {
                notes.extend(procedure_operation_callouts(&content.operations, inputs));
                if agent_origin {
                    notes.push(AGENT_PAUSED_BINDINGS_NOTICE.into());
                }
            }
        }
        Operation::UpdateProcedure {
            procedure, changes, ..
        } => {
            if let Some(audit) = carried_audit(*procedure, inputs).or_else(|| {
                inputs
                    .procedures
                    .iter()
                    .find(|p| p.id == *procedure)
                    .and_then(|p| p.published.as_ref())
                    .and_then(|p| p.audit.as_ref())
            }) {
                notes.extend(procedure_audit_callouts(audit, steps, inputs, agent_origin));
            } else {
                if let Some(change) = &changes.operations
                    && let Some(operations) = &change.to
                {
                    notes.extend(procedure_operation_callouts(operations, inputs));
                }
                if agent_origin {
                    notes.push(AGENT_PAUSED_BINDINGS_NOTICE.into());
                }
            }
        }
        Operation::EnsureUnboundHttpConnection { slug, origin, .. } => {
            notes.push(format!(
                "Creates unbound HTTP connection slot `{slug}` pinned to `{origin}` with zero credentials"
            ));
        }
        Operation::CreateWebhookTrigger { webhook, .. } => {
            notes.push(format!(
                "Imported webhook trigger `{}` starts paused without a signing secret; set the \
                 provider's signing secret or generate one, then activate it before sending live \
                 events",
                webhook.slug
            ));
        }
        Operation::UpdateChangeWatcher { watcher, changes } if changes.redefines_source() => {
            notes.push(
                "Redefines the source: the baseline, cursor and seen items are reset, and the \
                 next poll seeds again"
                    .into(),
            );
            if let Some(live) = inputs.watchers.iter().find(|row| row.id == *watcher)
                && live.enabled
            {
                let connection = changes
                    .connection_slug
                    .as_ref()
                    .map_or(&live.connection_slug, |change| &change.to);
                let operation = changes
                    .operation_name
                    .as_ref()
                    .map_or(&live.operation_name, |change| &change.to);
                notes.push(watcher_check_callout(
                    connection.as_str(),
                    operation.as_str(),
                ));
            }
        }
        Operation::CreateChangeWatcher { watcher, .. } if watcher.enabled => {
            notes.push(watcher_check_callout(
                watcher.connection_slug.as_str(),
                watcher.operation_name.as_str(),
            ));
        }
        Operation::SetChangeWatcherEnabled {
            watcher,
            enabled: true,
        } => {
            if let Some(live) = inputs.watchers.iter().find(|row| row.id == *watcher) {
                notes.push(watcher_check_callout(
                    live.connection_slug.as_str(),
                    live.operation_name.as_str(),
                ));
            }
        }
        Operation::UpsertHttpConnectionOperation { spec, .. } => {
            notes.push(format!(
                "HTTP operation `{}` on `{}` ({} {}, approval={})",
                spec.operation_slug,
                spec.connection,
                spec.method,
                spec.path_template,
                if spec.requires_approval {
                    "required"
                } else {
                    "auto"
                }
            ));
            // What a GraphQL operation runs is its document, not its method and path, so an
            // approver sees it (finding 02 #5).
            if let Some(document) = spec
                .protocol
                .get("document")
                .and_then(serde_json::Value::as_str)
            {
                notes.push(format!(
                    "GraphQL document of `{}`: {}",
                    spec.operation_slug,
                    document.split_whitespace().collect::<Vec<_>>().join(" ")
                ));
            }
        }
        _ => {}
    }
    notes
}

/// Merge `audit.desk_calls` with any `AgentBuiltinTool::ChannelCall` grants added or removed by
/// `Operation::CreateAgent` / `Operation::UpdateAgent` in the same blueprint plan (BW-P02-D1 F5).
pub fn effective_desk_calls(
    audit: &crate::application::ports::blueprint::ProcedureAuditSummary,
    steps: &[Step],
    inputs: &PlanInputs,
) -> Vec<crate::application::ports::blueprint::DeskCallSummary> {
    use crate::application::blueprint::operation::ResolvedTool;
    use crate::application::ports::blueprint::{DeskCallSummary, DeskCallTarget};
    use crate::entities::agent_capability::AgentBuiltinTool;
    use std::collections::HashMap;

    let has_channel_call = |tools: &[ResolvedTool]| {
        tools.iter().any(|t| {
            matches!(
                t,
                ResolvedTool::Builtin {
                    tool: AgentBuiltinTool::ChannelCall,
                    ..
                }
            )
        })
    };
    let mut planned_grants: HashMap<&str, bool> = HashMap::new();
    for step in steps {
        match &step.operation {
            Operation::CreateAgent(agent) => {
                planned_grants.insert(agent.slug.as_str(), has_channel_call(&agent.tools));
            }
            Operation::UpdateAgent { agent, changes } => {
                if let Some(change) = &changes.tools
                    && let Some(live) = inputs.agents.iter().find(|a| a.record.id == agent.agent)
                {
                    planned_grants.insert(live.record.slug.as_str(), has_channel_call(&change.to));
                }
            }
            _ => {}
        }
    }

    let mut calls: Vec<DeskCallSummary> = audit
        .desk_calls
        .iter()
        .filter(|call| {
            call.via_agent
                .as_deref()
                .and_then(|slug| planned_grants.get(slug).copied())
                .unwrap_or(true)
        })
        .cloned()
        .collect();
    for invoked in &audit.invoked_agents {
        if !invoked.uses_tools {
            continue;
        }
        let granted_by_plan = planned_grants
            .get(invoked.slug.as_str())
            .copied()
            .unwrap_or(false);
        let already_listed = calls
            .iter()
            .any(|call| call.via_agent.as_deref() == Some(invoked.slug.as_str()));
        if granted_by_plan && !already_listed {
            calls.push(DeskCallSummary {
                step_id: "agent.run".to_owned(),
                via_agent: Some(invoked.slug.clone()),
                target: DeskCallTarget::Dynamic,
            });
        }
    }
    calls
}

const AGENT_PAUSED_BINDINGS_NOTICE: &str =
    "New bindings to this procedure start paused; a desk manager turns them on after the apply";

fn carried_audit(
    id: Uuid,
    inputs: &PlanInputs,
) -> Option<&crate::application::ports::blueprint::ProcedureAuditSummary> {
    inputs
        .carried
        .iter()
        .find(|entry| entry.id == id)
        .and_then(|entry| entry.compiled.as_ref().ok())
        .map(|bundle| &bundle.audit)
}

/// Structured audit callouts emitted from a compiled [`ProcedureAuditSummary`] (03A).
pub fn procedure_audit_callouts(
    audit: &crate::application::ports::blueprint::ProcedureAuditSummary,
    steps: &[Step],
    inputs: &PlanInputs,
    agent_origin: bool,
) -> Vec<String> {
    use crate::application::ports::blueprint::{DeskCallTarget, OutboundDestinationKind};

    let mut notes = Vec::new();
    if !audit.step_kinds.is_empty() {
        let kinds: Vec<&str> = audit.step_kinds.iter().map(String::as_str).collect();
        notes.push(format!("Steps: {}", kinds.join(", ")));
    }
    for op in &audit.http_operations {
        let slot = op
            .slot
            .as_ref()
            .map_or_else(String::new, |s| format!(" (slot `{s}`)"));
        notes.push(format!(
            "HTTP: {} (L{}) → {}{slot}",
            op.connection_slug,
            op.access_level.as_i16(),
            op.operation
        ));
    }
    for op in &audit.mcp_operations {
        let slot = op
            .slot
            .as_ref()
            .map_or_else(String::new, |s| format!(" (slot `{s}`)"));
        notes.push(format!(
            "MCP: {} (L{}) → {}{slot}",
            op.connection_slug,
            op.access_level.as_i16(),
            op.operation
        ));
    }
    if !audit.invoked_agents.is_empty() {
        let agents: Vec<&str> = audit
            .invoked_agents
            .iter()
            .map(|agent| agent.slug.as_str())
            .collect();
        notes.push(format!("Invokes agents: {}", agents.join(", ")));
    }
    let desk_calls = effective_desk_calls(audit, steps, inputs);
    for call in &desk_calls {
        let via = call
            .via_agent
            .as_deref()
            .map_or_else(String::new, |slug| format!(" via agent `{slug}`"));
        let line = match &call.target {
            DeskCallTarget::Literal { desk_slug } => {
                format!("Calls desk {desk_slug}{via} (runs as its own run-as)")
            }
            DeskCallTarget::Dynamic => {
                format!("Calls desk dynamically{via} via channel.call (runs as its own run-as)")
            }
        };
        notes.push(line);
    }
    for msg in &audit.outbound_messages {
        if msg.kind == "message.send" {
            let dest = match msg.destination_kind {
                OutboundDestinationKind::LiteralInternal => "internal destination",
                OutboundDestinationKind::Dynamic => "dynamic destination",
                OutboundDestinationKind::ReplyToSender => "sender reply",
            };
            notes.push(format!("Sends outbound message ({}, {dest})", msg.step_id));
        }
    }
    if !audit.child_workflows.is_empty() {
        let children: Vec<String> = audit
            .child_workflows
            .iter()
            .map(ToString::to_string)
            .collect();
        notes.push(format!("Calls child workflows: {}", children.join(", ")));
    } else if audit.step_kinds.contains("workflow.call") {
        notes.push("Calls child workflow (workflow.call)".into());
    }
    let has_outbound_write = audit.step_kinds.contains("http.request")
        || audit.step_kinds.contains("mcp.call")
        || audit.step_kinds.contains("message.send")
        || !desk_calls.is_empty();
    if !audit.has_human_gate && has_outbound_write {
        notes.push("Warning: performs outbound writes without a decision.human gate".into());
    }
    if agent_origin {
        notes.push(AGENT_PAUSED_BINDINGS_NOTICE.into());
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
                .map(|row| format!(" (L{})", row.access_level.as_i16()))
                .unwrap_or_default();
            format!("HTTP {slug}{level}")
        }
        ResolvedBindingResource::Mcp { id, slug } => {
            let level = inputs
                .mcp_connections
                .iter()
                .find(|row| row.id == id.as_uuid())
                .map(|row| format!(" (L{})", row.access_level.as_i16()))
                .unwrap_or_default();
            format!("MCP {slug}{level}")
        }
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
                .map_or_else(String::new, |slot| format!(" (slot `{slot}`)"));
            match &entry.target {
                ProcedureOperationTarget::Http(http) => {
                    let level = inputs
                        .http_connections
                        .iter()
                        .find(|row| row.slug == http.connection)
                        .map(|row| format!(" (L{})", row.access_level.as_i16()))
                        .unwrap_or_default();
                    format!(
                        "HTTP: {}{level} → {}{slot}",
                        http.connection, http.operation
                    )
                }
                ProcedureOperationTarget::Mcp(mcp) => {
                    let level = inputs
                        .mcp_connections
                        .iter()
                        .find(|row| row.slug == mcp.connection)
                        .map(|row| format!(" (L{})", row.access_level.as_i16()))
                        .unwrap_or_default();
                    format!("MCP: {}{level} → {}{slot}", mcp.connection, mcp.operation)
                }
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
        | Operation::CreateProcedure { unit, .. }
        | Operation::EnsureUnboundHttpConnection { unit, .. }
        | Operation::UpsertHttpConnectionOperation { unit, .. } => Some(unit.clone()),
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
