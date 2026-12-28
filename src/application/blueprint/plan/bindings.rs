//! Desk bindings (plan 10 p04, 04A; gate `10B-P04-D1` D1.1–D1.3, r2.1–r2.4): each stated
//! binding is matched to the desk's live binding of the same key, created when there is none, and
//! changed field by field when there is. A binding the list does not name is left as it is
//! (r2.7). The role check runs once every role step is planned.
use std::collections::BTreeMap;

use serde_json::{Map, Value};
use uuid::Uuid;

use super::{Phase, Planner};
use crate::application::blueprint::document::{
    BindingForm, BindingSpec, ConnectionRef, DeskSpec, ProcedureBindingSpec,
};
use crate::application::blueprint::operation::{
    Authority, BindingChanges, BindingRef, BindingTarget, Change, ChannelRef, LiveDeskSwitch,
    Operation, PrincipalRef, ProcedureVersion, RefusalCode, ResolvedBindingResource,
    ResponderShape, UnitRef,
};
use crate::application::ports::blueprint::{
    AddressTarget, LiveBindingForm, LiveBindingResource, PlanBinding,
};
use crate::application::workflow::roles::{
    RoleDepartment, RoleHolder, RoleRequirement, resolve_role,
};
use crate::domain::workflow::{
    MessageTrigger, ResourceName, ResourceRequirement, RuntimeResourceId,
};
use crate::entities::department::{DepartmentId, DepartmentRole};
use crate::entities::participant::PrincipalKind;
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::PrincipalSlug;

/// A desk whose bindings a document states: how later steps name it, and its live id.
pub(super) struct Desk<'s> {
    pub(super) reference: ChannelRef,
    pub(super) live: Option<Uuid>,
    pub(super) unit: &'s UnitRef,
}

/// A role check deferred until every role step is planned (r2.4).
pub(super) struct RoleCheck {
    unit: UnitRef,
    requirements: Vec<RoleRequirement>,
    path: String,
}

/// A stated binding resolved against what exists: its key, what it binds, and what binding it
/// needs from the desk's unit chain.
struct Resolved {
    key: Key,
    target: BindingTarget,
    requirements: Vec<RoleRequirement>,
    resource_requirements: Vec<ResourceRequirement>,
}

#[derive(PartialEq)]
enum Key {
    Responder(PrincipalRef),
    Template(String),
    Procedure(Uuid),
}

impl Key {
    fn matches(&self, live: &PlanBinding) -> bool {
        match (self, &live.form) {
            (
                Key::Responder(PrincipalRef::Existing(agent)),
                LiveBindingForm::Responder { agent: live, .. }
                | LiveBindingForm::EditedResponder { agent: live },
            ) => agent == live,
            (Key::Template(name), LiveBindingForm::Template { name: live }) => name == live,
            // A definition named by id is that definition, however it reads.
            (Key::Procedure(id), _) => *id == live.definition,
            _ => false,
        }
    }
}

impl<'a> Planner<'a> {
    pub(super) fn bindings(&mut self, spec: &DeskSpec, desk: Desk<'_>, path: &str) {
        let Some(bindings) = &spec.bindings else {
            return;
        };
        let inputs = self.inputs;
        let live: Vec<&PlanBinding> = desk.live.map_or_else(Vec::new, |id| {
            inputs
                .bindings
                .iter()
                .filter(|binding| binding.desk == id)
                .collect()
        });
        for (index, binding) in bindings.iter().enumerate() {
            self.binding(binding, &desk, &live, &format!("{path}.bindings[{index}]"));
        }
    }

    fn binding(&mut self, spec: &BindingSpec, desk: &Desk<'_>, live: &[&PlanBinding], at: &str) {
        let Some(resolved) = self.resolve_binding(spec, at) else {
            return;
        };
        let run_as = match &spec.run_as {
            Some(slug) => match self.run_as(slug, desk.unit, &format!("{at}.run_as")) {
                Some(principal) => Some(principal),
                None => return,
            },
            None => None,
        };
        let matched: Vec<&PlanBinding> = live
            .iter()
            .copied()
            .filter(|binding| resolved.key.matches(binding))
            .collect();
        match matched.as_slice() {
            [] => {
                let new = BindingRef::New(self.new_bindings);
                if self.create_binding(spec, desk, resolved, run_as, at) {
                    self.schedules(spec, new, desk.unit, at);
                    self.external_triggers(spec, new, desk.unit, at);
                }
            }
            [binding] => {
                self.update_binding(spec, desk, resolved, run_as, binding, at);
                self.schedules(spec, BindingRef::Existing(binding.id), desk.unit, at);
                self.external_triggers(spec, BindingRef::Existing(binding.id), desk.unit, at);
            }
            _ => self.refuse(
                RefusalCode::AmbiguousBinding,
                at,
                "this desk has more than one binding of this agent, template or procedure; \
                 change them in the product",
            ),
        }
    }

    /// What the stated form names, refusing what does not exist (02C.2).
    fn resolve_binding(&mut self, spec: &BindingSpec, at: &str) -> Option<Resolved> {
        match spec.form() {
            BindingForm::Responder(responder) => {
                let at = format!("{at}.responder.agent");
                let agent = self.principal(&responder.agent, &at)?;
                if matches!(
                    self.index.addresses.get(responder.agent.as_str()),
                    Some(AddressTarget::Person(_))
                ) {
                    self.refuse(RefusalCode::Invalid, at, "a responder is an agent");
                    return None;
                }
                Some(Resolved {
                    key: Key::Responder(agent.clone()),
                    target: BindingTarget::Responder {
                        agent,
                        reply: responder.reply,
                        steps: responder.steps.clone().unwrap_or_default(),
                    },
                    requirements: Vec::new(),
                    resource_requirements: Vec::new(),
                })
            }
            BindingForm::Template(template) => {
                use crate::application::{
                    learning::MANAGED_PASS_MESSAGE, workflow::templates::LEARNING_REVIEW,
                };
                if template.name.as_str() == LEARNING_REVIEW {
                    self.refuse(
                        RefusalCode::ManagedLearningPass,
                        format!("{at}.template.name"),
                        MANAGED_PASS_MESSAGE,
                    );
                    return None;
                }
                let Some(shipped) = self.catalogue.template(&template.name) else {
                    self.refuse(
                        RefusalCode::UnknownReference,
                        format!("{at}.template.name"),
                        format!("no shipped template is named `{}`", template.name),
                    );
                    return None;
                };
                Some(Resolved {
                    key: Key::Template(template.name.clone()),
                    target: BindingTarget::Template {
                        name: template.name.clone(),
                        revision: shipped.revision().get(),
                    },
                    requirements: shipped.requirements().to_vec(),
                    resource_requirements: shipped.resource_requirements().to_vec(),
                })
            }
            BindingForm::Procedure(procedure) => self.resolve_procedure(procedure, at),
        }
    }

    /// A `procedure` binding: the version a carried procedure is left at, else the published
    /// version of a live one.
    fn resolve_procedure(
        &mut self,
        procedure: &ProcedureBindingSpec,
        at: &str,
    ) -> Option<Resolved> {
        if self
            .inputs
            .managed_learning_procedures
            .contains(&procedure.id)
        {
            self.refuse(
                RefusalCode::ManagedLearningPass,
                format!("{at}.procedure.id"),
                crate::application::learning::MANAGED_PASS_MESSAGE,
            );
            return None;
        }
        // A procedure the document carries binds the version this apply leaves it at.
        if let Some(carried) = self.carried_procedure(procedure.id) {
            return Some(Resolved {
                key: Key::Procedure(procedure.id),
                target: BindingTarget::Procedure {
                    id: procedure.id,
                    version: carried.version,
                },
                requirements: carried.requirements.clone(),
                resource_requirements: carried.resource_requirements.clone(),
            });
        }
        let at = format!("{at}.procedure.id");
        let found = self
            .inputs
            .procedures
            .iter()
            .find(|candidate| candidate.id == procedure.id);
        let refusal = match found {
            None => Some((RefusalCode::UnknownReference, "no procedure has this id")),
            Some(found) if found.archived => {
                Some((RefusalCode::Conflict, "this procedure is archived"))
            }
            Some(found) if found.agent_owned => {
                Some((RefusalCode::Invalid, "this is an agent's own workflow"))
            }
            Some(found) if found.published.is_none() => Some((
                RefusalCode::Invalid,
                "this procedure has no published version",
            )),
            Some(_) => None,
        };
        if let Some((code, message)) = refusal {
            self.refuse(code, at, message);
            return None;
        }
        let published = found.and_then(|found| found.published.as_ref())?;
        Some(Resolved {
            key: Key::Procedure(procedure.id),
            target: BindingTarget::Procedure {
                id: procedure.id,
                version: ProcedureVersion::Published(published.version),
            },
            requirements: published.requirements.clone(),
            resource_requirements: published.resource_requirements.clone(),
        })
    }

    /// A stated `run_as`: a person who manages the desk's unit (`check_run_as`, r2.3).
    fn run_as(&mut self, slug: &PrincipalSlug, unit: &UnitRef, at: &str) -> Option<PrincipalId> {
        let principal = match self.index.addresses.get(slug.as_str()) {
            Some(AddressTarget::Person(principal)) => *principal,
            Some(_) => {
                self.refuse(RefusalCode::Invalid, at, "a binding runs as a person");
                return None;
            }
            None => {
                self.refuse(
                    RefusalCode::UnknownReference,
                    at,
                    format!("no person has the address `{slug}`"),
                );
                return None;
            }
        };
        let managed = self
            .inputs
            .managers
            .iter()
            .find(|manager| manager.principal == principal)
            .is_some_and(|manager| {
                manager.owner_or_admin
                    || self.chain_of(unit).iter().any(|unit| match unit {
                        UnitRef::Existing(id) => manager.units.contains(&DepartmentId::new(*id)),
                        UnitRef::New(_) => false,
                    })
            });
        if !managed {
            self.refuse(
                RefusalCode::Invalid,
                at,
                "a binding runs as a person who manages the desk's unit",
            );
            return None;
        }
        Some(principal)
    }

    fn publishes_procedure(&self, resolved: &Resolved) -> bool {
        matches!(
            resolved.target,
            BindingTarget::Procedure {
                version: ProcedureVersion::Carried,
                ..
            }
        )
    }

    fn create_binding(
        &mut self,
        spec: &BindingSpec,
        desk: &Desk<'_>,
        resolved: Resolved,
        run_as: Option<PrincipalId>,
        at: &str,
    ) -> bool {
        let agent_published = self.agent_origin && self.publishes_procedure(&resolved);
        let active = if agent_published {
            if spec.active == Some(true) {
                self.refuse(
                    RefusalCode::AgentActivation,
                    format!("{at}.active"),
                    "an agent's plan does not turn on a procedure it adds or changes; a person \
                     turns the binding on after the apply",
                );
                return false;
            }
            false
        } else {
            spec.active.unwrap_or(true)
        };
        let empty = BTreeMap::new();
        let stated = spec.resources.as_ref().unwrap_or(&empty);
        let Some(resources) =
            self.validate_stated_resources(stated, &resolved.resource_requirements, desk.unit, at)
        else {
            return false;
        };
        let (params, trigger) = match spec.form() {
            // A responder's parameters are its reply mode's, which apply derives as desk
            // provisioning does: the plan names no person for them (F3).
            BindingForm::Responder(_) => (
                Value::Object(Map::new()),
                Some(MessageTrigger::Direct.into()),
            ),
            BindingForm::Template(template) => (
                stated_params(template.parameters.as_ref()),
                Some(template.trigger.unwrap_or(MessageTrigger::Direct.into())),
            ),
            BindingForm::Procedure(procedure) => (
                stated_params(procedure.parameters.as_ref()),
                Some(procedure.trigger.unwrap_or(MessageTrigger::Direct.into())),
            ),
        };
        self.check_roles_later(desk.unit, resolved.requirements, at);
        let authority = binding_authority(desk.unit, run_as);
        self.push(
            Phase::Binding,
            Operation::CreateBinding {
                desk: desk.reference.clone(),
                target: resolved.target,
                params,
                resources,
                trigger,
                run_as,
                active,
            },
            authority,
        );
        self.new_bindings += 1;
        true
    }

    fn update_binding(
        &mut self,
        spec: &BindingSpec,
        desk: &Desk<'_>,
        resolved: Resolved,
        run_as: Option<PrincipalId>,
        live: &PlanBinding,
        at: &str,
    ) {
        let agent_published = self.agent_origin && self.publishes_procedure(&resolved);
        if agent_published && !live.active && spec.active == Some(true) {
            self.refuse(
                RefusalCode::AgentActivation,
                format!("{at}.active"),
                "an agent's plan does not turn on a procedure it adds or changes; a person turns \
                 the binding on after the apply",
            );
            return;
        }
        let Some(mut changes) = self.form_changes(spec, &resolved, live, at) else {
            return;
        };
        if let Some(stated) = &spec.resources {
            let Some(to) = self.validate_stated_resources(
                stated,
                &resolved.resource_requirements,
                desk.unit,
                at,
            ) else {
                return;
            };
            let from = live_binding_resources(&live.resources);
            if from != to {
                changes.resources = Some(Change { from, to });
            }
        } else if !live_resources_satisfy(&live.resources, &resolved.resource_requirements) {
            self.refuse(
                RefusalCode::BindingResources,
                format!("{at}.resources"),
                "this workflow's resource slots do not match the live binding; state `resources`",
            );
            return;
        }
        let chosen = run_as.filter(|principal| *principal != live.run_as);
        if let Some(principal) = chosen {
            if spec.resources.is_none() && !live.resources.is_empty() {
                self.refuse(
                    RefusalCode::BindingResources,
                    format!("{at}.run_as"),
                    "this binding holds resources the new run-as may not reach; change it in \
                     the product",
                );
                return;
            }
            changes.run_as = Some(Change {
                from: live.run_as,
                to: principal,
            });
        }
        let activating = spec.active == Some(true) && !live.active;
        if changes.version.is_some() || activating {
            self.check_roles_later(desk.unit, resolved.requirements, at);
        }
        let live_switch = agent_published
            && live.active
            && spec.active != Some(false)
            && changes.version.is_some();
        if live_switch
            && let Some(channel) = self
                .inputs
                .channels
                .iter()
                .find(|record| record.channel.id == live.desk)
        {
            self.live_desk_switches.push(LiveDeskSwitch {
                binding: live.id,
                desk: live.desk,
                desk_slug: channel.channel.slug.clone(),
                procedure: live.definition,
                from_version: live.version,
                from_version_number: live.version_number,
            });
        }
        if !changes.is_empty() {
            self.push(
                Phase::Binding,
                Operation::UpdateBinding {
                    binding: live.id,
                    changes,
                },
                binding_authority(desk.unit, chosen),
            );
        }
        if let Some(active) = spec.active.filter(|active| *active != live.active) {
            self.push(
                Phase::Binding,
                Operation::SetBindingActive {
                    binding: live.id,
                    active,
                },
                Authority::Unit(desk.unit.clone()),
            );
        }
    }

    /// Validate stated `BindingSpec.resources` against `requirements` and the desk's unit reach.
    fn validate_stated_resources(
        &mut self,
        stated: &BTreeMap<ResourceName, ConnectionRef>,
        requirements: &[ResourceRequirement],
        desk_unit: &UnitRef,
        at: &str,
    ) -> Option<BTreeMap<ResourceName, ResolvedBindingResource>> {
        let mut ok = true;
        use crate::application::workflow::binding::{SlotMismatch, slot_mismatches};
        for mismatch in slot_mismatches(requirements, stated.keys()) {
            match mismatch {
                SlotMismatch::Undeclared(slot) => self.refuse(
                    RefusalCode::Invalid,
                    format!("{at}.resources.{slot}"),
                    format!("this workflow does not declare a resource slot `{slot}`"),
                ),
                SlotMismatch::Missing(slot) => self.refuse(
                    RefusalCode::BindingResources,
                    format!("{at}.resources.{slot}"),
                    format!("this workflow requires resource slot `{slot}`"),
                ),
            }
            ok = false;
        }
        let chain = self.chain_of(desk_unit);
        let in_reach = |unit: DepartmentId| {
            chain
                .iter()
                .any(|entry| matches!(entry, UnitRef::Existing(id) if *id == unit.as_uuid()))
        };
        let mut resolved = BTreeMap::new();
        for req in requirements {
            let kind = req.kind.as_str();
            if kind != "http" && kind != "mcp" {
                self.refuse(
                    RefusalCode::BindingResources,
                    at,
                    format!(
                        "this workflow needs a `{kind}` resource slot `{}` a document cannot state; bind it in the product",
                        req.slot
                    ),
                );
                ok = false;
                continue;
            }
            let slot_path = format!("{at}.resources.{}", req.slot);
            let Some(reference) = stated.get(&req.slot) else {
                continue;
            };
            if reference.kind_str() != kind {
                self.refuse(
                    RefusalCode::Invalid,
                    slot_path,
                    format!(
                        "resource slot `{}` requires a `{kind}` connection, not `{}`",
                        req.slot,
                        reference.kind_str()
                    ),
                );
                ok = false;
                continue;
            }
            match reference {
                ConnectionRef::Http(slug) => {
                    let Some(connection) = self
                        .inputs
                        .http_connections
                        .iter()
                        .find(|connection| &connection.slug == slug)
                    else {
                        self.refuse(
                            RefusalCode::UnknownReference,
                            slot_path,
                            format!("no enabled HTTP connection has slug `{slug}`"),
                        );
                        ok = false;
                        continue;
                    };
                    if !connection.ready {
                        self.refuse(
                            RefusalCode::Invalid,
                            slot_path,
                            format!("HTTP connection `{slug}` is not ready"),
                        );
                        ok = false;
                        continue;
                    }
                    if !in_reach(connection.unit) {
                        self.refuse(
                            RefusalCode::Invalid,
                            slot_path,
                            format!("HTTP connection `{slug}` is outside the desk's unit reach"),
                        );
                        ok = false;
                        continue;
                    }
                    resolved.insert(
                        req.slot.clone(),
                        ResolvedBindingResource::Http {
                            id: RuntimeResourceId::new(connection.id),
                            slug: connection.slug.clone(),
                        },
                    );
                }
                ConnectionRef::Mcp(slug) => {
                    let Some(connection) = self
                        .inputs
                        .mcp_connections
                        .iter()
                        .find(|connection| &connection.slug == slug)
                    else {
                        self.refuse(
                            RefusalCode::UnknownReference,
                            slot_path,
                            format!("no enabled MCP connection has slug `{slug}`"),
                        );
                        ok = false;
                        continue;
                    };
                    if !connection.ready {
                        self.refuse(
                            RefusalCode::Invalid,
                            slot_path,
                            format!("MCP connection `{slug}` is not ready"),
                        );
                        ok = false;
                        continue;
                    }
                    if !in_reach(connection.unit) {
                        self.refuse(
                            RefusalCode::Invalid,
                            slot_path,
                            format!("MCP connection `{slug}` is outside the desk's unit reach"),
                        );
                        ok = false;
                        continue;
                    }
                    resolved.insert(
                        req.slot.clone(),
                        ResolvedBindingResource::Mcp {
                            id: RuntimeResourceId::new(connection.id),
                            slug: connection.slug.clone(),
                        },
                    );
                }
            }
        }
        ok.then_some(resolved)
    }

    /// What the stated form changes of the live binding's configuration; `None` when the live
    /// binding cannot be compared (refused).
    fn form_changes(
        &mut self,
        spec: &BindingSpec,
        resolved: &Resolved,
        live: &PlanBinding,
        at: &str,
    ) -> Option<BindingChanges> {
        let mut changes = BindingChanges::default();
        match (spec.form(), &live.form) {
            (BindingForm::Responder(_), LiveBindingForm::EditedResponder { .. }) => {
                self.refuse(
                    RefusalCode::Conflict,
                    at,
                    "this responder was edited in the product; change it there",
                );
                return None;
            }
            (
                BindingForm::Responder(responder),
                LiveBindingForm::Responder { reply, steps, .. },
            ) => {
                let stated = responder.steps.clone().unwrap_or_default();
                if responder.reply != *reply || stated != *steps {
                    changes.responder = Some(Change {
                        from: ResponderShape {
                            reply: *reply,
                            steps: steps.clone(),
                        },
                        to: ResponderShape {
                            reply: responder.reply,
                            steps: stated,
                        },
                    });
                }
            }
            (BindingForm::Template(template), _) => {
                changes.params = changed_params(template.parameters.as_ref(), live);
                changes.trigger = changed_trigger(template.trigger, live);
            }
            (BindingForm::Procedure(procedure), _) => {
                changes.params = changed_params(procedure.parameters.as_ref(), live);
                changes.trigger = changed_trigger(procedure.trigger, live);
                let bound = ProcedureVersion::Published(live.version);
                if let BindingTarget::Procedure { version, .. } = &resolved.target
                    && *version != bound
                {
                    changes.version = Some(Change {
                        from: bound,
                        to: *version,
                    });
                }
            }
            _ => {}
        }
        Some(changes)
    }

    fn check_roles_later(&mut self, unit: &UnitRef, requirements: Vec<RoleRequirement>, at: &str) {
        if requirements.is_empty() {
            return;
        }
        self.role_checks.push(RoleCheck {
            unit: unit.clone(),
            requirements,
            path: at.to_owned(),
        });
    }

    /// README decision 7, gate r2.4: each checked binding's roles resolve, as admission resolves
    /// them, through the desk unit's chain with the holders the document leaves it.
    pub(super) fn check_roles(&mut self) {
        let checks = std::mem::take(&mut self.role_checks);
        for check in checks {
            let chain = self.holder_chain(&check.unit);
            for requirement in &check.requirements {
                if let Err(kind) = resolve_role(&chain, requirement.role, requirement.need) {
                    self.refuse(
                        RefusalCode::RoleUnfilled,
                        check.path.clone(),
                        format!(
                            "step `{}` needs the {} of the desk's unit chain: {kind:?}",
                            requirement.step.as_str(),
                            requirement.role.as_str()
                        ),
                    );
                }
            }
        }
    }

    /// `unit` and its ancestors, each with its live holders as this plan's role steps leave them.
    fn holder_chain(&self, unit: &UnitRef) -> Vec<RoleDepartment> {
        self.chain_of(unit)
            .iter()
            .enumerate()
            .map(|(position, unit)| {
                let department = match unit {
                    UnitRef::Existing(id) => DepartmentId::new(*id),
                    // A unit this plan creates has no id yet; any distinct one serves the
                    // resolution, which keys departments only to keep the chain acyclic.
                    UnitRef::New(_) => DepartmentId::new(Uuid::from_u128(position as u128 + 1)),
                };
                RoleDepartment {
                    department,
                    holders: self.holders_after(unit),
                }
            })
            .collect()
    }

    fn holders_after(&self, unit: &UnitRef) -> Vec<RoleHolder> {
        let mut holders: Vec<(PrincipalRef, DepartmentRole, bool)> = match unit {
            UnitRef::Existing(id) => self
                .inputs
                .holders
                .iter()
                .filter(|holder| holder.unit.as_uuid() == *id)
                .map(|holder| {
                    (
                        PrincipalRef::Existing(holder.principal),
                        holder.role,
                        holder.decider,
                    )
                })
                .collect(),
            UnitRef::New(_) => Vec::new(),
        };
        for step in self.phases.iter().flatten() {
            match &step.operation {
                // A lead that exists before the plan comes with the unit's creation, not a
                // role step (`NewUnit::lead`).
                Operation::CreateUnit(created)
                    if *unit == UnitRef::New(created.slug.clone()) && created.lead.is_some() =>
                {
                    if let Some(lead) = created.lead {
                        holders.push((PrincipalRef::Existing(lead), DepartmentRole::Lead, false));
                    }
                }
                Operation::AssignRole {
                    unit: assigned,
                    role,
                    principal,
                    decider,
                    ..
                } if assigned == unit => {
                    // The owner replaces a lead and demotes a decider it replaces.
                    if *role == DepartmentRole::Lead {
                        holders.retain(|(_, held, _)| *held != DepartmentRole::Lead);
                    }
                    if *role == DepartmentRole::Sponsor && *decider {
                        for holder in holders.iter_mut() {
                            if holder.1 == DepartmentRole::Sponsor {
                                holder.2 = false;
                            }
                        }
                    }
                    holders
                        .retain(|(held, held_role, _)| !(held == principal && held_role == role));
                    holders.push((principal.clone(), *role, *decider));
                }
                Operation::ClearRole {
                    unit: cleared,
                    role,
                    principal,
                } if cleared == unit => holders.retain(|(held, held_role, _)| {
                    !(held == &PrincipalRef::Existing(*principal) && held_role == role)
                }),
                _ => {}
            }
        }
        holders
            .into_iter()
            .enumerate()
            .map(|(position, (principal, role, decider))| RoleHolder {
                role,
                kind: self.kind_of(&principal),
                principal: match principal {
                    PrincipalRef::Existing(id) => id,
                    // An agent this plan creates: a distinct placeholder of the right kind.
                    PrincipalRef::NewAgent(_) => {
                        PrincipalId::new(Uuid::from_u128(u128::MAX - position as u128))
                    }
                },
                decider,
            })
            .collect()
    }

    fn kind_of(&self, principal: &PrincipalRef) -> PrincipalKind {
        match principal {
            PrincipalRef::NewAgent(_) => PrincipalKind::Agent,
            PrincipalRef::Existing(id) => {
                let held = self
                    .inputs
                    .holders
                    .iter()
                    .find(|holder| holder.principal == *id)
                    .map(|holder| holder.kind);
                held.or_else(|| {
                    self.index
                        .addresses
                        .values()
                        .find_map(|target| match target {
                            AddressTarget::Person(person) if person == id => {
                                Some(PrincipalKind::Person)
                            }
                            AddressTarget::Agent(agent) if agent == id => {
                                Some(PrincipalKind::Agent)
                            }
                            _ => None,
                        })
                })
                .unwrap_or(PrincipalKind::Person)
            }
        }
    }
}

fn live_binding_resources(
    resources: &BTreeMap<ResourceName, LiveBindingResource>,
) -> BTreeMap<ResourceName, ResolvedBindingResource> {
    resources
        .iter()
        .map(|(slot, resource)| {
            let mapped = match resource {
                LiveBindingResource::Http { id, slug } => ResolvedBindingResource::Http {
                    id: RuntimeResourceId::new(*id),
                    slug: slug.clone(),
                },
                LiveBindingResource::Mcp { id, slug } => ResolvedBindingResource::Mcp {
                    id: RuntimeResourceId::new(*id),
                    slug: slug.clone(),
                },
                LiveBindingResource::Opaque { id } => ResolvedBindingResource::Opaque {
                    id: RuntimeResourceId::new(*id),
                },
            };
            (slot.clone(), mapped)
        })
        .collect()
}

fn live_resources_satisfy(
    live: &BTreeMap<ResourceName, LiveBindingResource>,
    requirements: &[ResourceRequirement],
) -> bool {
    if crate::application::workflow::binding::slot_mismatches(requirements, live.keys())
        .next()
        .is_some()
    {
        return false;
    }
    requirements.iter().all(|req| match live.get(&req.slot) {
        Some(LiveBindingResource::Http { .. }) => req.kind.as_str() == "http",
        Some(LiveBindingResource::Mcp { .. }) => req.kind.as_str() == "mcp",
        Some(LiveBindingResource::Opaque { .. }) => true,
        None => req.optional,
    })
}

fn binding_authority(unit: &UnitRef, run_as: Option<PrincipalId>) -> Authority {
    match run_as {
        Some(principal) => Authority::All(vec![
            Authority::Unit(unit.clone()),
            Authority::RunAs(principal),
        ]),
        None => Authority::Unit(unit.clone()),
    }
}

fn stated_params(parameters: Option<&Map<String, Value>>) -> Value {
    Value::Object(parameters.cloned().unwrap_or_default())
}

fn changed_params(
    parameters: Option<&Map<String, Value>>,
    live: &PlanBinding,
) -> Option<Change<Value>> {
    let stated = Value::Object(parameters?.clone());
    (stated != live.params).then(|| Change {
        from: live.params.clone(),
        to: stated,
    })
}

fn changed_trigger(
    trigger: Option<crate::application::blueprint::document::TriggerSpec>,
    live: &PlanBinding,
) -> Option<Change<Option<crate::application::blueprint::document::TriggerSpec>>> {
    let stated = trigger?;
    let current = live.trigger.map(Into::into);
    (Some(stated) != current).then_some(Change {
        from: current,
        to: Some(stated),
    })
}
