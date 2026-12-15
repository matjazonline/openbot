//! What an agent's plan may not do (plan 10 p05, gate `10B-P05-D1` D1.3 r2): rules over the
//! planned operations, not the stated fields, so a document that restates live state unchanged
//! is not refused. They are enforced in `plan`, so the preview, the tool and the apply agree.
//! `blueprint.procedure_source` is the carried-procedure rule (`procedures.rs`). A person's plan
//! shares one rule, [`check_person`].
use std::collections::{HashMap, HashSet};

use super::super::document::DeskAccess;
use super::super::operation::{
    AgentKey, BindingTarget, ChannelChanges, ChannelSettings, Operation, PrincipalRef, RefusalCode,
    Refusals, ResolvedTool, Step,
};
use crate::application::ports::blueprint::PlanInputs;
use crate::entities::agent_capability::AgentBuiltinTool;
use crate::entities::department::DepartmentId;
use crate::entities::transport::PrincipalId;

/// Refuse every operation of `steps` an agent's plan may not make. `inputs.target` is the
/// target and its ancestors; `own_unit` is the run's unit, and `selected` its frozen agents.
pub(super) fn check(
    steps: &[Step],
    inputs: &PlanInputs,
    own_unit: DepartmentId,
    selected: &[AgentKey],
    refusals: &mut Refusals,
) {
    if !inputs.target.iter().any(|unit| unit.id == own_unit) {
        refusals.push(
            RefusalCode::OutsideRunUnit,
            "unit",
            "an agent plans at its run's unit or below it",
        );
    }
    let root_unit = inputs.target.last().map(|unit| unit.id);
    let chains: HashMap<DepartmentId, &[DepartmentId]> = inputs
        .chains
        .iter()
        .map(|entry| (entry.unit, entry.chain.as_slice()))
        .collect();
    let created_agents: HashSet<&str> = steps
        .iter()
        .filter_map(|step| match &step.operation {
            Operation::CreateAgent(agent) => Some(agent.slug.as_str()),
            _ => None,
        })
        .collect();
    let principals: HashSet<PrincipalId> = selected.iter().map(|agent| agent.principal).collect();
    for (index, step) in steps.iter().enumerate() {
        let operation = &step.operation;
        let path = format!("operations[{index}]");
        if changes_selected(operation, selected, &principals)
            || archives_own_unit(operation, own_unit)
        {
            refusals.push(
                RefusalCode::SelfChange,
                path.clone(),
                "an agent's plan does not change the agents its own run uses",
            );
        }
        if opens_outside_access(operation) {
            refusals.push(
                RefusalCode::PublicAccess,
                path.clone(),
                "opening a unit to outsiders stays a person's action in the product",
            );
        }
        if grants_builtin(operation, AgentBuiltinTool::is_withheld_from_agents) {
            refusals.push(
                RefusalCode::ProvisioningGrant,
                path.clone(),
                "an agent's plan does not grant the tools that create agents, apply blueprints \
                 or read other runs",
            );
        }
        let procedure_id = match operation {
            Operation::CreateProcedure { id, .. }
            | Operation::UpdateProcedure { procedure: id, .. } => Some(*id),
            _ => None,
        };
        if let Some(id) = procedure_id
            && let Some(Ok(bundle)) = inputs
                .carried
                .iter()
                .find(|carried| carried.id == id)
                .map(|carried| &carried.compiled)
        {
            check_procedure_audit(
                &bundle.audit,
                &path,
                own_unit,
                root_unit,
                &chains,
                selected,
                &principals,
                &created_agents,
                refusals,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_procedure_audit(
    audit: &crate::application::ports::blueprint::ProcedureAuditSummary,
    path: &str,
    own_unit: DepartmentId,
    root_unit: Option<DepartmentId>,
    chains: &HashMap<DepartmentId, &[DepartmentId]>,
    selected: &[AgentKey],
    principals: &HashSet<PrincipalId>,
    created_agents: &HashSet<&str>,
    refusals: &mut Refusals,
) {
    if !audit.agent_role_steps.is_empty() {
        refusals.push(
            RefusalCode::Invalid,
            path,
            format!(
                "an agent's procedure may not select agents by unit role (steps: {}); name \
                 explicit agents in this run's unit subtree",
                audit.agent_role_steps.join(", ")
            ),
        );
    }
    for invoked in &audit.invoked_agents {
        match &invoked.existing {
            Some(existing) => {
                if selected.iter().any(|key| key.agent == existing.agent)
                    || principals.contains(&existing.principal)
                {
                    refusals.push(
                        RefusalCode::SelfChange,
                        path,
                        format!(
                            "an agent's procedure may not invoke `{}` because it is used by the \
                             proposing run",
                            invoked.slug
                        ),
                    );
                }
                if existing.has_provisioning_tool {
                    refusals.push(
                        RefusalCode::ProvisioningGrant,
                        path,
                        format!(
                            "an agent's procedure may not invoke `{}` because it holds \
                             provisioning tools",
                            invoked.slug
                        ),
                    );
                }
                let effective_home = existing.home_unit.or(root_unit);
                let in_subtree = effective_home.is_some_and(|home| {
                    home == own_unit
                        || chains
                            .get(&home)
                            .is_some_and(|chain| chain.contains(&own_unit))
                });
                if !in_subtree {
                    refusals.push(
                        RefusalCode::OutsideRunUnit,
                        path,
                        format!(
                            "an agent's procedure may not invoke `{}` because it is outside this \
                             run's unit subtree",
                            invoked.slug
                        ),
                    );
                }
            }
            None => {
                if !created_agents.contains(invoked.slug.as_str()) {
                    refusals.push(
                        RefusalCode::UnknownReference,
                        path,
                        format!(
                            "procedure invokes unknown agent `{}` not created by this blueprint",
                            invoked.slug
                        ),
                    );
                }
            }
        }
    }
}

/// What a person's plan may not do: grant a provisioning built-in, which the product's agent save
/// refuses at apply (it keeps or removes one, never adds one). Refused here so the preview says so
/// before apply does (10B-C007 item 15).
pub(super) fn check_person(steps: &[Step], refusals: &mut Refusals) {
    for (index, step) in steps.iter().enumerate() {
        if grants_builtin(&step.operation, AgentBuiltinTool::is_provisioning) {
            refusals.push(
                RefusalCode::ProvisioningGrant,
                format!("operations[{index}]"),
                "a blueprint does not grant the tools that create agents or apply blueprints; \
                 copy the Agent Builder from the library instead",
            );
        }
    }
}

/// An operation on one of the run's own agents: its configuration, membership, roles, rooms,
/// or a desk it answers.
fn changes_selected(
    operation: &Operation,
    selected: &[AgentKey],
    principals: &HashSet<PrincipalId>,
) -> bool {
    let existing = |principal: &PrincipalRef| matches!(principal, PrincipalRef::Existing(id) if principals.contains(id));
    match operation {
        Operation::UpdateAgent { agent, .. } => selected.iter().any(|key| key.agent == agent.agent),
        Operation::AddMember { principal, .. } | Operation::AddRoomMember { principal, .. } => {
            existing(principal)
        }
        Operation::AssignRole {
            principal,
            replaces,
            ..
        } => existing(principal) || replaces.is_some_and(|id| principals.contains(&id)),
        Operation::RemoveMember { principal, .. }
        | Operation::ClearRole { principal, .. }
        | Operation::RemoveRoomMember { principal, .. } => principals.contains(principal),
        Operation::CreateBinding {
            target: BindingTarget::Responder { agent, .. },
            ..
        } => existing(agent),
        // A new unit led by one of them: the lead is assigned with the unit (`roles.rs`).
        Operation::CreateUnit(unit) => unit.lead.is_some_and(|lead| principals.contains(&lead)),
        _ => false,
    }
}

/// Archiving the run's own unit takes its agents' placements and desks with it (B1-R1-F3). The
/// target is at or below the run's unit, so no other archive in the plan contains it.
fn archives_own_unit(
    operation: &Operation,
    own_unit: crate::entities::department::DepartmentId,
) -> bool {
    matches!(operation, Operation::ArchiveUnit { unit } if *unit == own_unit.as_uuid())
}

/// An operation that lets outsiders in: an agent open to the public, a public desk, third
/// parties, or an allowlist entry added.
fn opens_outside_access(operation: &Operation) -> bool {
    match operation {
        Operation::CreateAgent(agent) => agent.open_to_public == Some(true),
        Operation::UpdateAgent { changes, .. } => changes
            .open_to_public
            .as_ref()
            .is_some_and(|change| change.to),
        Operation::SetUpOwnDesk { settings, .. }
        | Operation::CreateDesk { settings, .. }
        | Operation::CreateRoom { settings, .. } => opens_new(settings),
        Operation::UpdateDesk { changes, .. } | Operation::UpdateRoom { changes, .. } => {
            opens_changed(changes)
        }
        _ => false,
    }
}

fn opens_new(settings: &ChannelSettings) -> bool {
    settings.access == Some(DeskAccess::Public)
        || settings.third_parties == Some(true)
        || settings
            .allowlist
            .as_ref()
            .is_some_and(|allowlist| !allowlist.is_empty())
}

fn opens_changed(changes: &ChannelChanges) -> bool {
    changes
        .access
        .as_ref()
        .is_some_and(|change| change.to == DeskAccess::Public)
        || changes
            .third_parties
            .as_ref()
            .is_some_and(|change| change.to)
        || changes
            .allowlist
            .as_ref()
            .is_some_and(|change| change.to.iter().any(|entry| !change.from.contains(entry)))
}

/// An operation that gives an agent a `selected` built-in binding it did not have. A binding is
/// its alias and tool, as the agent save keeps one only when both match: a held tool restated
/// under another alias is a new binding, which the save refuses (10B-P07-B1-R1-S1).
fn grants_builtin(operation: &Operation, selected: fn(AgentBuiltinTool) -> bool) -> bool {
    let provisioning = |tools: &[ResolvedTool]| -> HashSet<(String, String)> {
        tools
            .iter()
            .filter_map(|tool| match tool {
                ResolvedTool::Builtin { alias, tool } if selected(*tool) => {
                    Some((alias.as_str().to_owned(), tool.name().to_owned()))
                }
                _ => None,
            })
            .collect()
    };
    match operation {
        Operation::CreateAgent(agent) => !provisioning(&agent.tools).is_empty(),
        Operation::UpdateAgent { changes, .. } => changes.tools.as_ref().is_some_and(|change| {
            let before = provisioning(&change.from);
            provisioning(&change.to)
                .iter()
                .any(|tool| !before.contains(tool))
        }),
        _ => false,
    }
}
