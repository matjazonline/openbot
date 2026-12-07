//! Units: where the document's root goes (02A.2), identity and moves (02A.3–5), fields, budgets,
//! archive and restore (r2.4), and membership (02B.2, 02B.5, r3.1).
use std::collections::HashSet;

use super::{AgentJob, Phase, Planner, text};
use crate::application::blueprint::document::{BudgetPeriod, EscalationSpec, TargetDate, UnitSpec};
use crate::application::blueprint::operation::{
    Authority, Change, NewUnit, Operation, PrincipalRef, RefusalCode, Skipped, UnitChanges, UnitRef,
};
use crate::application::ports::blueprint::{AddressTarget, BudgetRecord, PlanUnit, RequestRecord};
use crate::entities::department::Department;

/// The unit a document unit sits under, as the plan leaves it.
#[derive(Debug, Clone)]
pub(super) struct Parent {
    pub unit: UnitRef,
    /// Archived live and not restored by this document.
    pub archived: bool,
}

impl<'a> Planner<'a> {
    /// 02A.2: the document's root is the target, a direct child of it, or a new child of it.
    pub(super) fn root(&mut self, spec: &'a UnitSpec) {
        let target = self.index.target;
        let path = "unit";
        // r2.4: an archived target is refused unless the document's root restores it.
        if target.is_archived() && !(spec.slug == target.slug && spec.archived == Some(false)) {
            self.refuse(
                RefusalCode::UnitArchived,
                path,
                "the target unit is archived: restore it first",
            );
            return;
        }
        let under_target = Parent {
            unit: UnitRef::Existing(target.id.as_uuid()),
            archived: target.is_archived(),
        };
        if spec.slug == target.slug {
            let parent = self.index.target_parent.map(|parent| Parent {
                unit: UnitRef::Existing(parent.id.as_uuid()),
                archived: parent.is_archived(),
            });
            match self.index.units.get(spec.slug.as_str()) {
                Some(live) => self.existing_unit(spec, live, parent, path),
                None => self.refuse(
                    RefusalCode::Invalid,
                    path,
                    "the target unit was not read; plan again",
                ),
            }
            return;
        }
        match self.index.units.get(spec.slug.as_str()) {
            Some(live) if live.department.parent_id == Some(target.id) => {
                self.existing_unit(spec, live, Some(under_target), path);
            }
            Some(_) => self.refuse(
                RefusalCode::Conflict,
                format!("{path}.slug"),
                format!(
                    "the unit `{}` exists elsewhere; the document's root must be the target, a \
                     direct child of it, or a slug no address uses",
                    spec.slug
                ),
            ),
            None if self.index.addresses.contains_key(spec.slug.as_str()) => self.refuse(
                RefusalCode::Conflict,
                format!("{path}.slug"),
                format!(
                    "`{}` is already the address of a person, agent, desk or room",
                    spec.slug
                ),
            ),
            None => self.new_unit(spec, under_target, path),
        }
    }

    fn existing_unit(
        &mut self,
        spec: &'a UnitSpec,
        live: &'a PlanUnit,
        parent: Option<Parent>,
        path: &str,
    ) {
        let department = &live.department;
        let unit = UnitRef::Existing(department.id.as_uuid());
        let structural = parent.as_ref().map_or(Authority::Root, |parent| {
            Authority::Unit(parent.unit.clone())
        });
        if department.is_archived() {
            if spec.archived != Some(false) {
                self.skipped.push(Skipped {
                    path: path.to_owned(),
                    reason: "unit.archived",
                });
                return;
            }
            if parent.as_ref().is_some_and(|parent| parent.archived) {
                self.refuse(
                    RefusalCode::UnitArchived,
                    format!("{path}.archived"),
                    "the parent unit is archived: restore it first",
                );
                return;
            }
            self.push(
                Phase::Restore,
                Operation::RestoreUnit {
                    unit: department.id.as_uuid(),
                },
                structural.clone(),
            );
        }
        let archive = spec.archived == Some(true) && !department.is_archived();
        if archive && department.is_root {
            self.refuse(
                RefusalCode::Invalid,
                format!("{path}.archived"),
                "the company root cannot be archived",
            );
        }
        let changes = unit_changes(spec, department);
        if !changes.is_empty() {
            self.push(
                Phase::UnitSettings,
                Operation::UpdateUnit {
                    unit: department.id.as_uuid(),
                    changes,
                },
                // The owner checks the parent's manager, the root's for the root (gate r2.1).
                structural.clone(),
            );
        }
        let budget_authority = if department.is_root {
            Authority::CompanyAdmin
        } else {
            structural.clone()
        };
        self.budgets(spec, &unit, budget_authority, &live.budgets);
        self.requests(spec, &unit, &live.requests, path);
        let roles = if department.is_root {
            Authority::Owner
        } else {
            structural.clone()
        };
        self.contents(spec, &unit, Some(live), roles, path);
        if archive && !department.is_root {
            self.push(
                Phase::Archive,
                Operation::ArchiveUnit {
                    unit: department.id.as_uuid(),
                },
                structural,
            );
        }
    }

    fn new_unit(&mut self, spec: &'a UnitSpec, parent: Parent, path: &str) {
        if parent.archived {
            self.refuse(
                RefusalCode::UnitArchived,
                path,
                "the parent unit is archived: restore it first",
            );
            return;
        }
        if spec.archived == Some(true) {
            self.refuse(
                RefusalCode::Invalid,
                format!("{path}.archived"),
                "a unit the document creates cannot be archived",
            );
        }
        let Some(name) = spec.name.clone().filter(|name| !name.is_empty()) else {
            self.refuse(
                RefusalCode::Invalid,
                format!("{path}.name"),
                "a new unit states its name",
            );
            return;
        };
        // Its own desk takes the unit's slug unless `desk` states one (which parse has claimed).
        if spec.desk.is_none() && self.index.claimed.contains(spec.slug.as_str()) {
            self.refuse(
                RefusalCode::Conflict,
                format!("{path}.slug"),
                format!(
                    "the new unit's own desk takes the address `{}`; state that desk under `desk`",
                    spec.slug
                ),
            );
        }
        let unit = UnitRef::New(spec.slug.clone());
        let mut chain = vec![unit.clone()];
        chain.extend(self.chain_of(&parent.unit));
        self.new_chains.insert(spec.slug.clone(), chain);
        // The product's create-with-lead takes a lead that exists before the plan; one the plan
        // creates is a later `AssignRole` (D1.6).
        let lead = spec
            .roles
            .as_ref()
            .and_then(|roles| roles.lead.as_ref())
            .and_then(|holder| holder.0.as_ref())
            .and_then(|slug| match self.index.addresses.get(slug.as_str()) {
                Some(AddressTarget::Person(principal) | AddressTarget::Agent(principal)) => {
                    Some(*principal)
                }
                _ => None,
            });
        if let Some(lead) = lead {
            self.place(
                &PrincipalRef::Existing(lead),
                &unit,
                Some(crate::entities::department::DepartmentRole::Lead),
            );
        }
        self.push(
            Phase::CreateUnit,
            Operation::CreateUnit(NewUnit {
                slug: spec.slug.clone(),
                parent: parent.unit.clone(),
                name,
                description: spec.description.as_deref().and_then(text),
                charter: spec.charter.as_deref().and_then(text),
                escalation: match spec.escalation {
                    Some(EscalationSpec::Policy(policy)) => Some(policy),
                    Some(EscalationSpec::Inherit) | None => None,
                },
                kind: spec.kind.unwrap_or_default(),
                target_date: match spec.target_date {
                    Some(TargetDate::Date(date)) => Some(date),
                    Some(TargetDate::None) | None => None,
                },
                lead,
            }),
            // An existing agent as lead also needs its manager (gate D1.9, 11A-P02-B1-R1-F4).
            match lead {
                Some(lead) => self.placing(
                    &PrincipalRef::Existing(lead),
                    Authority::Unit(parent.unit.clone()),
                ),
                None => Authority::Unit(parent.unit.clone()),
            },
        );
        self.budgets(spec, &unit, Authority::Unit(parent.unit.clone()), &[]);
        self.requests(spec, &unit, &[], path);
        self.contents(spec, &unit, None, Authority::Unit(parent.unit), path);
    }

    /// Everything a unit holds, in the order the walk records it; the phases order the plan.
    fn contents(
        &mut self,
        spec: &'a UnitSpec,
        unit: &UnitRef,
        live: Option<&'a PlanUnit>,
        role_authority: Authority,
        path: &str,
    ) {
        let written: Vec<PrincipalRef> = spec
            .agents
            .iter()
            .filter_map(|agent| {
                self.written_agent(agent, unit, &format!("{path}.agents[{}]", agent.slug))
            })
            .collect();
        self.members(spec, unit, live, &written, path);
        self.roles(spec, unit, live, role_authority, path);
        for skill in &spec.skills {
            self.skill(skill, unit, &format!("{path}.skills[{}]", skill.slug));
        }
        for op in &spec.http_operations {
            self.http_operation(
                op,
                unit,
                &format!(
                    "{path}.http_operations[{}:{}]",
                    op.connection, op.operation_slug
                ),
            );
        }
        for procedure in &spec.procedures {
            self.procedure(
                procedure,
                unit,
                &format!("{path}.procedures[{}]", procedure.id),
            );
        }
        self.own_desk(spec, unit, live, path);
        for (index, desk) in spec.desks.iter().enumerate() {
            let key = desk
                .slug
                .as_ref()
                .map_or_else(|| index.to_string(), ToString::to_string);
            let own = live.and_then(|live| live.own_desk);
            self.desk(desk, unit, own, &format!("{path}.desks[{key}]"));
        }
        for room in &spec.rooms {
            self.room(room, unit, &format!("{path}.rooms[{}]", room.slug));
        }
        for child in &spec.units {
            let at = format!("{path}.units[{}]", child.slug);
            let parent = Parent {
                unit: unit.clone(),
                archived: false,
            };
            match (self.index.units.get(child.slug.as_str()), unit) {
                (Some(existing), UnitRef::Existing(id))
                    if existing.department.parent_id.map(|parent| parent.as_uuid())
                        == Some(*id) =>
                {
                    self.existing_unit(child, existing, Some(parent), &at);
                }
                // D1.3: inside the target or not, a unit under another parent would be a move.
                (Some(_), _) => {
                    self.refuse(
                        RefusalCode::MoveUnsupported,
                        format!("{at}.slug"),
                        format!(
                            "the unit `{}` exists under another parent; moves stay in the product",
                            child.slug
                        ),
                    );
                }
                (None, _) if self.index.addresses.contains_key(child.slug.as_str()) => self.refuse(
                    RefusalCode::Conflict,
                    format!("{at}.slug"),
                    format!(
                        "`{}` is already the address of a person, agent, desk or room",
                        child.slug
                    ),
                ),
                (None, _) => self.new_unit(child, parent, &at),
            }
        }
    }

    fn http_operation(
        &mut self,
        spec: &'a super::super::document::HttpConnectionOperationSpec,
        unit: &UnitRef,
        path: &str,
    ) {
        use super::super::operation::{HttpConnectionTarget, Operation};
        let target = if let Some(existing) = self.index.all_http.get(spec.connection.as_str()) {
            if !existing.enabled {
                self.refuse(
                    RefusalCode::Conflict,
                    format!("{path}.connection"),
                    format!(
                        "HTTP connection `{}` is disabled and cannot receive Blueprint operations",
                        spec.connection
                    ),
                );
                return;
            }
            if *unit != UnitRef::Existing(existing.unit.as_uuid()) {
                self.refuse(
                    RefusalCode::Conflict,
                    format!("{path}.connection"),
                    format!(
                        "HTTP connection `{}` is owned by another unit and cannot be modified from this unit",
                        spec.connection
                    ),
                );
                return;
            }
            if existing.origin != spec.origin {
                self.refuse(
                    RefusalCode::Conflict,
                    format!("{path}.origin"),
                    format!(
                        "HTTP connection `{}` is pinned to `{}`, not `{}`",
                        spec.connection, existing.origin, spec.origin
                    ),
                );
                return;
            }
            if let Some(live) = self
                .index
                .http_operations
                .get(&(spec.connection.as_str(), spec.operation_slug.as_str()))
                && live.spec == *spec
            {
                return;
            }
            HttpConnectionTarget::Existing(existing.id)
        } else {
            if let Some((planned_unit, planned_origin)) =
                self.ensured_http_connections.get(spec.connection.as_str())
            {
                if planned_unit != unit {
                    self.refuse(
                        RefusalCode::Conflict,
                        format!("{path}.connection"),
                        format!(
                            "HTTP connection `{}` cannot be claimed by multiple units in one Blueprint",
                            spec.connection
                        ),
                    );
                    return;
                }
                if *planned_origin != spec.origin.as_str() {
                    self.refuse(
                        RefusalCode::Conflict,
                        format!("{path}.origin"),
                        format!(
                            "HTTP connection `{}` states conflicting origins `{}` and `{}`",
                            spec.connection, planned_origin, spec.origin
                        ),
                    );
                    return;
                }
            } else {
                self.ensured_http_connections.insert(
                    spec.connection.as_str(),
                    (unit.clone(), spec.origin.as_str()),
                );
                self.push(
                    Phase::HttpOperations,
                    Operation::EnsureUnboundHttpConnection {
                        unit: unit.clone(),
                        slug: spec.connection.clone(),
                        origin: spec.origin.clone(),
                    },
                    Authority::Unit(unit.clone()),
                );
            }
            HttpConnectionTarget::New(spec.connection.clone())
        };
        self.push(
            Phase::HttpOperations,
            Operation::UpsertHttpConnectionOperation {
                unit: unit.clone(),
                connection: target,
                spec: spec.clone(),
            },
            Authority::Unit(unit.clone()),
        );
    }

    /// An agent written under `unit`: queued for resolution; its principal for membership.
    fn written_agent(
        &mut self,
        spec: &'a crate::application::blueprint::document::AgentSpec,
        unit: &UnitRef,
        path: &str,
    ) -> Option<PrincipalRef> {
        let existing = match self.index.addresses.get(spec.slug.as_str()) {
            None => None,
            Some(AddressTarget::Agent(principal)) => {
                let Some(agent) = self.index.agents.get(principal).copied() else {
                    self.refuse(
                        RefusalCode::Invalid,
                        path,
                        "the agent was not read; plan again",
                    );
                    return None;
                };
                // Its spec edits it, so its home is in the target (plan 11 02A.3).
                if !agent
                    .home()
                    .is_some_and(|home| self.index.inside_target(home))
                {
                    self.refuse(
                        RefusalCode::OutsideTarget,
                        format!("{path}.slug"),
                        format!("the agent `{}` lives outside the target", spec.slug),
                    );
                    return None;
                }
                Some(agent)
            }
            Some(_) => {
                self.refuse(
                    RefusalCode::Conflict,
                    format!("{path}.slug"),
                    format!("`{}` is the address of a person, desk or room", spec.slug),
                );
                return None;
            }
        };
        let principal = existing.map_or_else(
            || PrincipalRef::NewAgent(spec.slug.clone()),
            |agent| PrincipalRef::Existing(agent.record.principal),
        );
        self.jobs.push(AgentJob {
            spec,
            unit: unit.clone(),
            path: path.to_owned(),
            existing,
        });
        Some(principal)
    }

    /// 02B.2/02B.5: a stated list replaces the live one, with the agents written here added to
    /// it; unstated, the written agents still become members.
    fn members(
        &mut self,
        spec: &UnitSpec,
        unit: &UnitRef,
        live: Option<&PlanUnit>,
        written: &[PrincipalRef],
        path: &str,
    ) {
        let at = format!("{path}.members");
        let is_root = live.is_some_and(|live| live.department.is_root);
        let stated = match &spec.members {
            Some(_) if is_root => {
                self.refuse(
                    RefusalCode::RootMembership,
                    at.clone(),
                    "the root's members are the company's people; state agents under it instead",
                );
                None
            }
            Some(members) => Some(self.principals(members, &at)),
            None => None,
        };
        let live_members: HashSet<_> = live
            .and_then(|live| live.members.as_ref())
            .into_iter()
            .flatten()
            .copied()
            .collect();
        let mut desired: Vec<PrincipalRef> = stated.clone().unwrap_or_default();
        for principal in written {
            if !desired.contains(principal) {
                desired.push(principal.clone());
            }
        }
        let read = stated.is_some().then_some(&live_members);
        for principal in &desired {
            if self.is_agent(principal) {
                self.homes
                    .entry(principal.clone())
                    .or_default()
                    .push((unit.clone(), at.clone()));
            }
            if !self.already_member(principal, unit, written, read) {
                // An agent homed elsewhere moves here (plan 11 02A.1).
                let authority = self.placing(principal, Authority::Unit(unit.clone()));
                self.push(
                    Phase::Place,
                    Operation::AddMember {
                        unit: unit.clone(),
                        principal: principal.clone(),
                    },
                    authority,
                );
                self.place(principal, unit, None);
            }
        }
        if stated.is_some() {
            let mut removed: Vec<_> = live_members
                .into_iter()
                .filter(|member| {
                    self.removable(*member) && !desired.contains(&PrincipalRef::Existing(*member))
                })
                .collect();
            removed.sort();
            // An agent leaves its home only by a move, which the unit it moves to states.
            let (agents, removed): (Vec<_>, Vec<_>) = removed
                .into_iter()
                .partition(|member| self.is_agent(&PrincipalRef::Existing(*member)));
            self.left_homes
                .extend(agents.into_iter().map(|agent| (agent, at.clone())));
            for principal in removed {
                self.push(
                    Phase::Unplace,
                    Operation::RemoveMember {
                        unit: unit.clone(),
                        principal,
                    },
                    Authority::Unit(unit.clone()),
                );
                self.unplace(principal, unit, None);
            }
        }
    }

    /// Whether `principal` is a member of `unit` before this plan adds it: from the members read
    /// when the list is stated, else from the agent's placements (r3.1); an agent created here is
    /// placed by its create.
    fn already_member(
        &self,
        principal: &PrincipalRef,
        unit: &UnitRef,
        written: &[PrincipalRef],
        read: Option<&HashSet<crate::entities::transport::PrincipalId>>,
    ) -> bool {
        match (principal, read) {
            (PrincipalRef::NewAgent(_), _) => written.contains(principal),
            (PrincipalRef::Existing(id), Some(members)) => members.contains(id),
            (PrincipalRef::Existing(id), None) => self.index.agents.get(id).is_some_and(|agent| {
                agent.placements.iter().any(|placement| {
                    placement.role.is_none() && UnitRef::Existing(placement.unit.as_uuid()) == *unit
                })
            }),
        }
    }

    /// A stated budget list replaces the live one, period by period.
    fn budgets(
        &mut self,
        spec: &UnitSpec,
        unit: &UnitRef,
        authority: Authority,
        live: &[BudgetRecord],
    ) {
        let Some(stated) = &spec.budgets else {
            return;
        };
        for period in [BudgetPeriod::Day, BudgetPeriod::Month, BudgetPeriod::Total] {
            let from = live
                .iter()
                .find(|budget| budget.period == period)
                .map(|budget| budget.cap_micros);
            let to = stated
                .iter()
                .find(|budget| budget.period == period)
                .map(|budget| budget.cap_micros);
            if from != to {
                self.push(
                    Phase::UnitSettings,
                    Operation::SetBudget {
                        unit: unit.clone(),
                        period,
                        from,
                        to,
                    },
                    authority.clone(),
                );
            }
        }
    }
}

impl<'a> Planner<'a> {
    /// A stated request list replaces the live one, rule by rule, after every unit is created
    /// (plan 11 D1.8). `from` is an existing unit or one the document creates; a rule is bounded
    /// by the planning person's level, the owner excepted.
    fn requests(&mut self, spec: &UnitSpec, unit: &UnitRef, live: &[RequestRecord], path: &str) {
        let Some(stated) = &spec.requests else {
            return;
        };
        let mut kept = Vec::new();
        for (index, request) in stated.iter().enumerate() {
            let at = format!("{path}.requests[{index}].from");
            let slug = request.from.as_str();
            // An archived unit takes no new or changed rule unless the document restores it; an
            // unchanged one stays as it is.
            let (asking, archived) = match self.index.request_units.get(slug) {
                Some(existing) => {
                    let restored = self
                        .index
                        .stated_units
                        .get(slug)
                        .is_some_and(|spec| spec.archived == Some(false));
                    (
                        UnitRef::Existing(existing.id.as_uuid()),
                        existing.archived && !restored,
                    )
                }
                None if self.index.stated_units.contains_key(slug) => {
                    (UnitRef::New(request.from.clone()), false)
                }
                None => {
                    self.refuse(
                        RefusalCode::UnknownReference,
                        at,
                        format!("no unit `{slug}` exists or is created by this document"),
                    );
                    continue;
                }
            };
            kept.push(asking.clone());
            let from = live
                .iter()
                .find(|rule| UnitRef::Existing(rule.from.as_uuid()) == asking)
                .map(|rule| rule.max_level);
            if from != Some(request.max_level) {
                if archived {
                    self.refuse(
                        RefusalCode::UnitArchived,
                        at,
                        format!("the unit `{slug}` is archived: restore it first"),
                    );
                    continue;
                }
                self.push(
                    Phase::UnitSettings,
                    Operation::SetRequestRule {
                        unit: unit.clone(),
                        asking,
                        asking_slug: request.from.clone(),
                        from,
                        to: Some(request.max_level),
                    },
                    Authority::All(vec![
                        Authority::Unit(unit.clone()),
                        Authority::Level(request.max_level),
                    ]),
                );
            }
        }
        for rule in live {
            let asking = UnitRef::Existing(rule.from.as_uuid());
            if !kept.contains(&asking) {
                self.push(
                    Phase::UnitSettings,
                    Operation::SetRequestRule {
                        unit: unit.clone(),
                        asking,
                        asking_slug: rule.from_slug.clone(),
                        from: Some(rule.max_level),
                        to: None,
                    },
                    Authority::Unit(unit.clone()),
                );
            }
        }
    }
}

/// The stated unit fields that differ from the live ones.
fn unit_changes(spec: &UnitSpec, department: &Department) -> UnitChanges {
    UnitChanges {
        name: spec
            .name
            .as_ref()
            .and_then(|name| Change::of(department.name.clone(), name.clone())),
        description: spec
            .description
            .as_deref()
            .and_then(|value| Change::of(department.description.clone(), text(value))),
        charter: spec
            .charter
            .as_deref()
            .and_then(|value| Change::of(department.charter.clone(), text(value))),
        escalation: spec.escalation.as_ref().and_then(|escalation| {
            let to = match escalation {
                EscalationSpec::Inherit => None,
                EscalationSpec::Policy(policy) => Some(*policy),
            };
            Change::of(department.escalation, to)
        }),
        kind: spec.kind.and_then(|kind| Change::of(department.kind, kind)),
        target_date: spec.target_date.and_then(|date| {
            let to = match date {
                TargetDate::None => None,
                TargetDate::Date(date) => Some(date),
            };
            Change::of(department.target_date, to)
        }),
    }
}
