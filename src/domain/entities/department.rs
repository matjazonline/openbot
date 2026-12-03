//! A department groups desks and principals inside one company, nests under a parent department,
//! and assigns roles to principals (01-departments).
//!
//! Membership grants nothing by itself: it is a fact other rules read. A role holder need not be a
//! member — a department's lead is usually not one of its workers.

use std::{fmt, str::FromStr};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::entities::{
    creation::CreationProvenance,
    transport::{PrincipalId, uuid_id},
    value_objects::DepartmentSlug,
};

uuid_id!(DepartmentId);

/// The deepest a department tree may nest: a root department is level 1. The schema's
/// `department_shape_problem` enforces the same number.
pub const MAX_DEPARTMENT_DEPTH: usize = 8;

/// The most a charter may hold, in bytes, as `departments_charter_size` checks.
pub const MAX_DEPARTMENT_CHARTER_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Department {
    pub id: DepartmentId,
    pub company_id: Uuid,
    pub name: String,
    /// Also the address of the department's own desk, so it follows channel slug rules.
    pub slug: DepartmentSlug,
    pub description: Option<String>,
    /// What the department is for, shown to its members and leads so they share one framing.
    pub charter: Option<String>,
    pub parent_id: Option<DepartmentId>,
    pub is_root: bool,
    pub escalation: Option<super::workflow_escalation::EscalationPolicy>,
    /// Set while the unit is archived (Plan08 02A): it admits no work and accepts no
    /// configuration, and everything it held stays readable.
    pub archived: Option<UnitArchive>,
    /// Standing work or a goal (Plan08 03A). Only a goal may carry a target date.
    pub kind: DepartmentKind,
    pub target_date: Option<NaiveDate>,
    pub icon: DepartmentIcon,
    pub created_by: CreationProvenance,
    pub created_at: DateTime<Utc>,
}

impl Department {
    pub fn is_archived(&self) -> bool {
        self.archived.is_some()
    }

    /// The name as a label of existing work: an archived unit says so.
    pub fn label(&self) -> String {
        match self.is_archived() {
            true => format!("{} (archived)", self.name),
            false => self.name.clone(),
        }
    }
}

/// Whether a read that lists units includes archived ones (Plan08 02A.5). Every such read takes
/// one, so no caller gets archived units by omission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchivedUnits {
    Exclude,
    Include,
}

impl ArchivedUnits {
    /// The SQL flag for `($n OR unit.archived_at IS NULL)`.
    pub fn included(self) -> bool {
        self == Self::Include
    }
}

/// When and by whom a unit was archived. A unit archived with its parent carries the parent's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitArchive {
    pub at: DateTime<Utc>,
    pub by: CreationProvenance,
}

/// What a unit is for (Plan08 03A): standing work, or a goal that ends. A goal is otherwise a
/// department; what it adds is a target date and the trail of runs done on its behalf.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepartmentKind {
    #[default]
    Standing,
    Goal,
}

impl DepartmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standing => "standing",
            Self::Goal => "goal",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "standing" => Some(Self::Standing),
            "goal" => Some(Self::Goal),
            _ => None,
        }
    }
}

/// The picture a department is shown with: a fixed choice the UI maps to its own icon, so a
/// department's identity is never inferred from its name and no markup is stored. The schema's
/// `departments_icon_known` checks the same set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepartmentIcon {
    /// The root's at creation.
    Building,
    /// Every other department's at creation.
    #[default]
    Team,
    Chart,
    Headset,
    Coins,
    Gear,
}

impl DepartmentIcon {
    pub const ALL: [Self; 6] = [
        Self::Building,
        Self::Team,
        Self::Chart,
        Self::Headset,
        Self::Coins,
        Self::Gear,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Building => "building",
            Self::Team => "team",
            Self::Chart => "chart",
            Self::Headset => "headset",
            Self::Coins => "coins",
            Self::Gear => "gear",
        }
    }

    /// What a picker shows for the choice.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Building => "Building",
            Self::Team => "Team",
            Self::Chart => "Chart",
            Self::Headset => "Headset",
            Self::Coins => "Coins",
            Self::Gear => "Gear",
        }
    }
}

impl FromStr for DepartmentIcon {
    type Err = InvalidDepartmentIcon;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|icon| icon.as_str() == value)
            .ok_or_else(|| InvalidDepartmentIcon(value.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidDepartmentIcon(String);

impl fmt::Display for InvalidDepartmentIcon {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "unknown department icon '{}'", self.0)
    }
}

impl std::error::Error for InvalidDepartmentIcon {}

/// A role a principal holds in a department. Owner and admin are confined to the company root.
/// Lead and owner have at most one holder; reviewer, sponsor and admin may have several. Sponsor
/// selects one deciding holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepartmentRole {
    Lead,
    Reviewer,
    Sponsor,
    Owner,
    Admin,
}

impl DepartmentRole {
    pub const ALL: [Self; 5] = [
        Self::Lead,
        Self::Reviewer,
        Self::Sponsor,
        Self::Owner,
        Self::Admin,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Reviewer => "reviewer",
            Self::Sponsor => "sponsor",
            Self::Owner => "owner",
            Self::Admin => "admin",
        }
    }

    /// Whether a department holds at most one principal in this role. Assigning a single-holder
    /// role replaces its current holder rather than adding a second.
    pub const fn is_single_holder(self) -> bool {
        match self {
            Self::Lead | Self::Owner => true,
            Self::Reviewer | Self::Sponsor | Self::Admin => false,
        }
    }
}

impl fmt::Display for DepartmentRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidDepartmentRole(String);

impl fmt::Display for InvalidDepartmentRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "unknown department role '{}'", self.0)
    }
}

impl std::error::Error for InvalidDepartmentRole {}

impl FromStr for DepartmentRole {
    type Err = InvalidDepartmentRole;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "lead" => Ok(Self::Lead),
            "reviewer" => Ok(Self::Reviewer),
            "sponsor" => Ok(Self::Sponsor),
            "owner" => Ok(Self::Owner),
            "admin" => Ok(Self::Admin),
            _ => Err(InvalidDepartmentRole(value.to_string())),
        }
    }
}

/// One role and the principal holding it, as a department's role list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepartmentRoleHolder {
    pub role: DepartmentRole,
    pub principal_id: PrincipalId,
    pub decider: bool,
}

/// A frozen role holder's authority. Information never grants execution or settlement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleCapacity {
    Decides,
    Informed,
}

impl RoleCapacity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Decides => "decides",
            Self::Informed => "informed",
        }
    }
}

/// A bounded admission refusal. It deliberately carries no holder identities or labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleRefusalKind {
    NoHolder,
    NoDecider,
    WrongKind,
    Ambiguous,
    DepthBound,
    TooMany,
    Unavailable,
    MissingDepartment,
}

impl RoleRefusalKind {
    /// Every kind, for readers that must word each code (the room timeline's reason table).
    pub const ALL: [Self; 8] = [
        Self::NoHolder,
        Self::NoDecider,
        Self::WrongKind,
        Self::Ambiguous,
        Self::DepthBound,
        Self::TooMany,
        Self::Unavailable,
        Self::MissingDepartment,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::NoHolder => "workflow.role_no_holder",
            Self::NoDecider => "workflow.role_no_decider",
            Self::WrongKind => "workflow.role_wrong_kind",
            Self::Ambiguous => "workflow.role_ambiguous",
            Self::DepthBound => "workflow.role_depth_bound",
            Self::TooMany => "workflow.role_too_many",
            Self::Unavailable => "workflow.role_unavailable",
            Self::MissingDepartment => "workflow.role_needs_department",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleAdmissionRefusal {
    format: RoleRefusalFormat,
    pub step: crate::domain::workflow::StepId,
    pub role: DepartmentRole,
    pub kind: RoleRefusalKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum RoleRefusalFormat {
    #[serde(rename = "workflow-role-refusal-v1")]
    V1,
}

impl RoleAdmissionRefusal {
    pub fn new(
        step: crate::domain::workflow::StepId,
        role: DepartmentRole,
        kind: RoleRefusalKind,
    ) -> Self {
        Self {
            format: RoleRefusalFormat::V1,
            step,
            role,
            kind,
        }
    }
}

impl fmt::Display for RoleAdmissionRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: step {} requires role {}",
            self.kind.code(),
            self.step,
            self.role
        )
    }
}

/// One role a principal holds, as that principal's role list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldDepartmentRole {
    pub department_id: DepartmentId,
    pub role: DepartmentRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepartmentMember {
    pub principal_id: PrincipalId,
    pub created_at: DateTime<Utc>,
}

/// A department a principal belongs to or holds a role in, with the roles it holds there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeldDepartment {
    pub id: DepartmentId,
    pub name: String,
    pub slug: String,
    pub roles: Vec<DepartmentRole>,
}

/// The most people and agents the department forms offer as members or leads; a longer list is
/// cut and says so.
pub const MAX_DEPARTMENT_PRINCIPAL_CHOICES: usize = 500;

/// A person or agent of the company as the department pages name it: an agent by its name and
/// handle, a person by their username and email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepartmentPrincipal {
    pub principal_id: PrincipalId,
    pub kind: crate::entities::participant::PrincipalKind,
    pub name: String,
    pub detail: String,
    /// The person's or agent's picture; `None` shows their initial.
    pub avatar: Option<crate::entities::value_objects::AvatarUrl>,
}

/// A desk or room a department owns, at its primary address slug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepartmentDesk {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    /// Whether it is a desk or a room: the department page lists the two apart (09R-P05-D1).
    pub kind: crate::entities::channel::ChannelKind,
    /// The department's own desk, the one its `department:{id}` record names. A slug edit does
    /// not move it, so its address is this slug, not the department's.
    pub own: bool,
}

/// How many entries of a department's administration history its pane shows (Plan06 02B.2).
pub const DEPARTMENT_HISTORY_ENTRIES: usize = 10;

/// What happened in one entry of a department's administration history (Plan06 02B): a person's
/// management write, or the system retiring a role holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepartmentAdministrationAction {
    Created,
    Updated,
    Moved,
    Deleted,
    Archived,
    Restored,
    MemberAdded,
    MemberRemoved,
    RoleAssigned,
    RoleCleared,
    /// The system removed a role holder whose principal lost its standing.
    Demoted,
    /// The system removed a role holder whose principal was deleted.
    Retired,
    /// Plan 09: one of the department's rooms, named by [`DepartmentAdministrationEntry::room`].
    RoomCreated,
    RoomUpdated,
    RoomDeleted,
    RoomMemberAdded,
    RoomMemberRemoved,
    /// Plan 11 D1.2: a request rule naming [`DepartmentAdministrationEntry::request_unit`].
    RequestRuleSet,
    RequestRuleRemoved,
}

impl DepartmentAdministrationAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "created the department",
            Self::Updated => "edited the department",
            Self::Moved => "moved the department",
            Self::Deleted => "deleted the department",
            Self::Archived => "archived the department",
            Self::Restored => "restored the department",
            Self::MemberAdded => "added a member",
            Self::MemberRemoved => "removed a member",
            Self::RoleAssigned => "assigned a role",
            Self::RoleCleared => "cleared a role",
            Self::Demoted => "removed a role holder who lost their standing",
            Self::Retired => "removed a deleted role holder",
            Self::RoomCreated => "created a room",
            Self::RoomUpdated => "edited a room",
            Self::RoomDeleted => "deleted a room",
            Self::RoomMemberAdded => "added a room member",
            Self::RoomMemberRemoved => "removed a room member",
            Self::RequestRuleSet => "set a request rule for",
            Self::RequestRuleRemoved => "removed the request rule for",
        }
    }
}

impl FromStr for DepartmentAdministrationAction {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(match value {
            "department_created" => Self::Created,
            "department_updated" => Self::Updated,
            "department_moved" => Self::Moved,
            "department_deleted" => Self::Deleted,
            "department_archived" => Self::Archived,
            "department_restored" => Self::Restored,
            "member_added" => Self::MemberAdded,
            "member_removed" => Self::MemberRemoved,
            "role_assigned" => Self::RoleAssigned,
            "role_cleared" => Self::RoleCleared,
            "demoted" => Self::Demoted,
            "deleted" => Self::Retired,
            "room_created" => Self::RoomCreated,
            "room_updated" => Self::RoomUpdated,
            "room_deleted" => Self::RoomDeleted,
            "room_member_added" => Self::RoomMemberAdded,
            "room_member_removed" => Self::RoomMemberRemoved,
            "request_rule_set" => Self::RequestRuleSet,
            "request_rule_removed" => Self::RequestRuleRemoved,
            other => return Err(format!("unknown department administration event '{other}'")),
        })
    }
}

/// One entry of a department's administration history, with the labels it was written with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepartmentAdministrationEntry {
    pub action: DepartmentAdministrationAction,
    /// Who acted, as labelled then; `None` for the system.
    pub actor: Option<String>,
    /// `owner`, `admin` or `lead:<department id>`: the role that admitted the write.
    pub acting_role: Option<String>,
    /// The member or role holder the entry is about, as labelled then.
    pub subject: Option<String>,
    pub role: Option<DepartmentRole>,
    /// The room a room entry is about, as named then (a long name ends in "…").
    pub room: Option<String>,
    /// The asking unit a request rule entry is about, as named then (a long name ends in "…").
    pub request_unit: Option<String>,
    /// The level a set request rule allows.
    pub request_level: Option<crate::entities::access_level::AccessLevel>,
    pub created_at: DateTime<Utc>,
}

/// Which department owns each desk, for the surfaces that group by department (01-departments
/// 04B.4, 04C). Names are company-visible: everyone may see which department a desk belongs to;
/// who is in a department stays with the Departments tab.
#[derive(Debug, Clone, Default)]
pub struct DeskDepartments {
    pub departments: Vec<Department>,
    /// Desk id to its owning department.
    pub owners: std::collections::HashMap<Uuid, DepartmentId>,
}

impl DeskDepartments {
    pub fn department(&self, id: DepartmentId) -> Option<&Department> {
        self.departments
            .iter()
            .find(|department| department.id == id)
    }

    /// The departments a filter offers: archived ones are left out unless `selected`, so a
    /// filter already set on one keeps its option.
    pub fn choices(&self, selected: Option<DepartmentId>) -> Vec<Department> {
        self.departments
            .iter()
            .filter(|department| !department.is_archived() || Some(department.id) == selected)
            .cloned()
            .collect()
    }

    /// The department that owns `desk`, if any.
    pub fn of_desk(&self, desk: Option<Uuid>) -> Option<&Department> {
        desk.and_then(|desk| self.owners.get(&desk))
            .and_then(|id| self.department(*id))
    }

    /// `items` under their desk's department, departments in tree order (a root before its
    /// children), then those without one under "No department". When no item has a department
    /// there is one group without a heading, so a company that does not use departments sees its
    /// list as before. Order within a group is the input order.
    pub fn group<'t, T>(
        &self,
        items: &'t [T],
        desk: impl Fn(&T) -> Option<Uuid>,
    ) -> Vec<(Option<String>, Vec<&'t T>)> {
        let mut groups: Vec<(Option<String>, Vec<&'t T>)> = department_tree(&self.departments)
            .into_iter()
            .map(|(_, department)| {
                let owned = items
                    .iter()
                    .filter(|item| {
                        self.of_desk(desk(item)).map(|owner| owner.id) == Some(department.id)
                    })
                    .collect::<Vec<_>>();
                (Some(department.label()), owned)
            })
            .filter(|(_, owned)| !owned.is_empty())
            .collect();
        let rest: Vec<&T> = items
            .iter()
            .filter(|item| self.of_desk(desk(item)).is_none())
            .collect();
        if groups.is_empty() {
            return vec![(None, rest)];
        }
        if !rest.is_empty() {
            groups.push((Some("No department".to_owned()), rest));
        }
        groups
    }
}

/// The departments in tree order with their depth (a root is 0): each department, then its
/// children, siblings by name and then id. A department whose parent is not in `departments`
/// (a member sees only their own) is placed as a root, so nothing is dropped.
pub fn department_tree(departments: &[Department]) -> Vec<(usize, &Department)> {
    let present: std::collections::HashSet<DepartmentId> =
        departments.iter().map(|department| department.id).collect();
    let mut sorted: Vec<&Department> = departments.iter().collect();
    sorted.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(a.id.as_uuid().cmp(&b.id.as_uuid()))
    });
    let children = |parent: Option<DepartmentId>| -> Vec<&Department> {
        sorted
            .iter()
            .copied()
            .filter(|department| match parent {
                None => department.parent_id.is_none_or(|id| !present.contains(&id)),
                Some(parent) => department.parent_id == Some(parent),
            })
            .collect()
    };
    let mut ordered = Vec::with_capacity(departments.len());
    let mut stack: Vec<(usize, &Department)> = children(None)
        .into_iter()
        .rev()
        .map(|root| (0, root))
        .collect();
    while let Some((depth, department)) = stack.pop() {
        ordered.push((depth, department));
        // The schema keeps the tree acyclic and at most `MAX_DEPARTMENT_DEPTH` deep; the bound
        // only keeps a corrupt row from looping.
        if depth + 1 < MAX_DEPARTMENT_DEPTH * 2 {
            stack.extend(
                children(Some(department.id))
                    .into_iter()
                    .rev()
                    .map(|child| (depth + 1, child)),
            );
        }
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_department_role_round_trips_through_its_stored_string() {
        for role in DepartmentRole::ALL {
            assert_eq!(role.as_str().parse::<DepartmentRole>(), Ok(role));
            assert_eq!(
                serde_json::to_value(role).unwrap(),
                serde_json::Value::String(role.as_str().into())
            );
        }
    }

    #[test]
    fn an_unknown_department_role_is_refused_by_name() {
        let error = "manager".parse::<DepartmentRole>().unwrap_err();
        assert_eq!(error.to_string(), "unknown department role 'manager'");
        assert!("Lead".parse::<DepartmentRole>().is_err(), "case matters");
    }

    #[test]
    fn the_lead_has_a_single_holder() {
        assert!(DepartmentRole::Lead.is_single_holder());
        assert!(!DepartmentRole::Reviewer.is_single_holder());
    }
}
