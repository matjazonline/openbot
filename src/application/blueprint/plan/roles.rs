//! Roles as their owner performs them (gate r2.3, r3.2, refinement 1): a lead change is one
//! assignment that replaces the holder; a new decider is assigned first (the owner demotes the
//! old one), informed additions follow, and removals come last with a decider last, so no
//! removal ever needs a successor. A sponsor set with holders and no decider is refused.
use super::{Phase, Planner};
use crate::application::blueprint::document::{Holder, SponsorsSpec, UnitSpec};
use crate::application::blueprint::operation::{
    Authority, Operation, PrincipalRef, RefusalCode, UnitRef,
};
use crate::application::ports::blueprint::{PlanUnit, RoleRecord};
use crate::entities::department::DepartmentRole;
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::PrincipalSlug;

/// The unit whose roles are planned, its live holders (read because `roles` is stated) and the
/// target its owner checks for them (03C: the parent's; the root's own for the root).
struct Roles<'s> {
    unit: &'s UnitRef,
    held: &'s [RoleRecord],
    authority: &'s Authority,
    at: String,
}

/// The sponsor set the document leaves the unit with (r3.2, refinement 1).
struct SponsorSet {
    decider: Option<PrincipalRef>,
    informed: Vec<PrincipalRef>,
}

impl<'a> Planner<'a> {
    pub(super) fn roles(
        &mut self,
        spec: &UnitSpec,
        unit: &UnitRef,
        live: Option<&PlanUnit>,
        authority: Authority,
        path: &str,
    ) {
        let Some(roles) = &spec.roles else {
            return;
        };
        let scope = Roles {
            unit,
            held: live
                .and_then(|live| live.roles.as_deref())
                .unwrap_or_default(),
            authority: &authority,
            at: format!("{path}.roles"),
        };
        if let Some(Holder(lead)) = &roles.lead {
            self.lead(lead.as_ref(), live.is_none(), &scope);
        }
        if let Some(reviewers) = &roles.reviewers {
            self.reviewers(reviewers, &scope);
        }
        if let Some(sponsors) = &roles.sponsors {
            self.sponsors(sponsors, &scope);
        }
    }

    fn lead(&mut self, lead: Option<&PrincipalSlug>, created: bool, scope: &Roles<'_>) {
        let live = holders(scope.held, DepartmentRole::Lead, None)
            .first()
            .copied();
        let Some(slug) = lead else {
            if let Some(live) = live {
                self.clear(DepartmentRole::Lead, live, scope);
            }
            return;
        };
        let Some(principal) = self.principal(slug, &format!("{}.lead", scope.at)) else {
            return;
        };
        match &principal {
            PrincipalRef::Existing(id) if Some(*id) == live => {}
            // The create-with-lead already carries it (units.rs).
            PrincipalRef::Existing(_) if created => {}
            _ => {
                self.assign(DepartmentRole::Lead, &principal, false, live, scope);
                if let Some(old) = live {
                    self.unplace(old, scope.unit, Some(DepartmentRole::Lead));
                }
            }
        }
    }

    fn reviewers(&mut self, reviewers: &[PrincipalSlug], scope: &Roles<'_>) {
        let stated = self.principals(reviewers, &format!("{}.reviewers", scope.at));
        let live = holders(scope.held, DepartmentRole::Reviewer, None);
        for principal in &stated {
            if !is_live(principal, &live) {
                self.assign(DepartmentRole::Reviewer, principal, false, None, scope);
            }
        }
        for principal in live {
            if self.removable(principal) && !stated.contains(&PrincipalRef::Existing(principal)) {
                self.clear(DepartmentRole::Reviewer, principal, scope);
            }
        }
    }

    fn sponsors(&mut self, sponsors: &SponsorsSpec, scope: &Roles<'_>) {
        let live_decider = holders(scope.held, DepartmentRole::Sponsor, Some(true))
            .first()
            .copied();
        let live_informed = holders(scope.held, DepartmentRole::Sponsor, Some(false));
        let Some(set) = self.sponsor_set(sponsors, live_decider, &live_informed, scope) else {
            return;
        };
        let mut sponsors_now = live_informed.clone();
        sponsors_now.extend(live_decider);
        if set.decider != live_decider.map(PrincipalRef::Existing)
            && let Some(decider) = &set.decider
        {
            self.assign(DepartmentRole::Sponsor, decider, true, None, scope);
        }
        for principal in &set.informed {
            if !is_live(principal, &sponsors_now) {
                self.assign(DepartmentRole::Sponsor, principal, false, None, scope);
            }
        }
        let kept = |principal: PrincipalId| {
            let principal = PrincipalRef::Existing(principal);
            set.informed.contains(&principal) || set.decider.as_ref() == Some(&principal)
        };
        for principal in live_informed {
            if self.removable(principal) && !kept(principal) {
                self.clear(DepartmentRole::Sponsor, principal, scope);
            }
        }
        if let Some(old) = live_decider
            && self.removable(old)
            && !kept(old)
        {
            self.clear(DepartmentRole::Sponsor, old, scope);
        }
    }

    /// Each field the stated value, else the live one; `None` when refused.
    fn sponsor_set(
        &mut self,
        sponsors: &SponsorsSpec,
        live_decider: Option<PrincipalId>,
        live_informed: &[PrincipalId],
        scope: &Roles<'_>,
    ) -> Option<SponsorSet> {
        let at = format!("{}.sponsors", scope.at);
        // Every stated name is resolved before an unknown one stops the set (02C.2).
        let mut unknown = false;
        let decider = match &sponsors.decider {
            Some(Holder(None)) => None,
            Some(Holder(Some(slug))) => {
                let decider = self.principal(slug, &format!("{at}.decider"));
                unknown |= decider.is_none();
                decider
            }
            None => live_decider.map(PrincipalRef::Existing),
        };
        let informed: Vec<PrincipalRef> = match &sponsors.informed {
            Some(stated) => {
                let mut resolved = Vec::new();
                for slug in stated {
                    match self.principal(slug, &format!("{at}.informed[{slug}]")) {
                        Some(principal) => resolved.push(principal),
                        None => unknown = true,
                    }
                }
                if unknown {
                    return None;
                }
                if decider
                    .as_ref()
                    .is_some_and(|decider| resolved.contains(decider))
                {
                    self.refuse(
                        RefusalCode::Invalid,
                        format!("{at}.informed"),
                        "the decider is also listed as informed; state a new decider to demote \
                         this one",
                    );
                    return None;
                }
                resolved
            }
            // Refinement 1: unstated, the live informed sponsors less the decider, so naming an
            // informed sponsor as decider promotes it.
            None => live_informed
                .iter()
                .copied()
                .map(PrincipalRef::Existing)
                .filter(|principal| Some(principal) != decider.as_ref())
                .collect(),
        };
        if unknown {
            return None;
        }
        if decider.is_none() && !informed.is_empty() {
            self.refuse(
                RefusalCode::Invalid,
                format!("{at}.decider"),
                "a unit with sponsors has one who decides",
            );
            return None;
        }
        Some(SponsorSet { decider, informed })
    }

    fn assign(
        &mut self,
        role: DepartmentRole,
        principal: &PrincipalRef,
        decider: bool,
        replaces: Option<PrincipalId>,
        scope: &Roles<'_>,
    ) {
        self.push(
            Phase::Place,
            Operation::AssignRole {
                unit: scope.unit.clone(),
                role,
                principal: principal.clone(),
                decider,
                replaces,
            },
            self.placing(principal, scope.authority.clone()),
        );
        self.place(principal, scope.unit, Some(role));
    }

    fn clear(&mut self, role: DepartmentRole, principal: PrincipalId, scope: &Roles<'_>) {
        self.push(
            Phase::Unplace,
            Operation::ClearRole {
                unit: scope.unit.clone(),
                role,
                principal,
            },
            scope.authority.clone(),
        );
        self.unplace(principal, scope.unit, Some(role));
    }
}

/// Holders of `role`, optionally only deciders or only informed, in a stable order.
fn holders(held: &[RoleRecord], role: DepartmentRole, decider: Option<bool>) -> Vec<PrincipalId> {
    let mut holders: Vec<PrincipalId> = held
        .iter()
        .filter(|holder| {
            holder.role == role && decider.is_none_or(|decider| holder.decider == decider)
        })
        .map(|holder| holder.principal)
        .collect();
    holders.sort();
    holders
}

fn is_live(principal: &PrincipalRef, live: &[PrincipalId]) -> bool {
    matches!(principal, PrincipalRef::Existing(id) if live.contains(id))
}
