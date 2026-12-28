//! Bounded batch reads for the Departments workspace Building view (`plan/building-3d/01`).
use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    domain::workflow::CompanyId,
    entities::{
        department::{DepartmentId, DepartmentPrincipal},
        transport::PrincipalId,
        value_objects::AvatarUrl,
    },
};

/// Offices per non-lobby floor, four on each side of the hallway. It also bounds one floor's detail
/// read, so the layout and the read share this single value (`plan/building-3d/05C.6`).
pub const OFFICES_PER_FLOOR: usize = 8;

/// Where one visible department sits: the floor index the pure layout gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepartmentPlacement {
    pub department_id: DepartmentId,
    pub floor: usize,
}

/// Where one inspectable desk sits: the floor of the department that owns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeskPlacement {
    pub desk_id: Uuid,
    pub floor: usize,
}

/// Distinct agents, seats (distinct desk-and-agent pairs) and distinct people.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StructuralCount {
    pub agents: u64,
    pub seats: u64,
    pub people: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloorStructuralCount {
    pub floor: usize,
    pub count: StructuralCount,
}

/// Structural counts per floor and for the whole building, counted in SQL.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildingStructuralCounts {
    pub floors: Vec<FloorStructuralCount>,
    pub building: StructuralCount,
}

/// Open runs and the distinct agents of their workflow versions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenWorkCount {
    pub open_runs: u64,
    pub working_agents: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloorOpenWork {
    pub floor: usize,
    pub count: OpenWorkCount,
}

/// Open work per floor and for the whole building over the desks a reader inspects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenWorkCounts {
    pub floors: Vec<FloorOpenWork>,
    pub building: OpenWorkCount,
}

/// One bounded desk row for an office on the open floor, plus the department's total desk count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingOfficeDeskRow {
    pub department_id: DepartmentId,
    pub desk_id: Uuid,
    pub name: String,
    pub slug: String,
    pub total_desks: u64,
}

/// One bounded agent seat row on a shown desk, plus the desk's total distinct seat count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingDeskSeatRow {
    pub desk_id: Uuid,
    pub agent_id: Uuid,
    pub principal_id: PrincipalId,
    pub name: String,
    pub detail: String,
    pub avatar: Option<AvatarUrl>,
    pub total_seats: u64,
}

/// The lead principal of an office on the open floor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingOfficeLeadRow {
    pub department_id: DepartmentId,
    pub principal: DepartmentPrincipal,
    pub agent_id: Option<Uuid>,
}

/// One bounded person member standing in an office on the open floor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingOfficePersonRow {
    pub department_id: DepartmentId,
    pub principal: DepartmentPrincipal,
}

/// Which unit-owned resources an office holds, driving its physical props.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingOfficePropsRow {
    pub department_id: DepartmentId,
    pub knowledge: bool,
    pub connections: bool,
    pub skills: bool,
}

/// All structural details for the open floor's offices, loaded in a fixed number of batch queries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildingFloorDetails {
    pub desks: Vec<BuildingOfficeDeskRow>,
    pub seats: Vec<BuildingDeskSeatRow>,
    pub leads: Vec<BuildingOfficeLeadRow>,
    pub people: Vec<BuildingOfficePersonRow>,
    pub props: Vec<BuildingOfficePropsRow>,
}

/// Count of open runs on an inspectable desk grouped by `(state, waiting_reason)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingOpenRunCountRow {
    pub desk_id: Uuid,
    pub state: String,
    pub waiting_reason: Option<String>,
    pub runs: u64,
}

/// An agent whose workflow version has at least one open run on an inspectable desk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingActiveSeatRow {
    pub desk_id: Uuid,
    pub agent_id: Uuid,
}

/// An open run on `desk_id` whose parent run is on `origin_desk_id` (both inspectable on the floor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingErrandOriginRow {
    pub desk_id: Uuid,
    pub origin_desk_id: Uuid,
}

/// Open-work state across the viewer's inspectable desks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildingOpenWork {
    pub run_counts: Vec<BuildingOpenRunCountRow>,
    pub active_seats: Vec<BuildingActiveSeatRow>,
    pub errand_origins: Vec<BuildingErrandOriginRow>,
}

/// Internally consistent work snapshot for one open floor plus summary floor/building counts
/// (`plan/improve-3d` Item 7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildingWorkSnapshot {
    pub floor_work: BuildingOpenWork,
    pub counts: OpenWorkCounts,
}

#[async_trait]
pub trait BuildingReads: Send + Sync {
    /// Seats, agents and people per floor and for the building, one row per floor plus one.
    async fn building_structural_totals(
        &self,
        company: CompanyId,
        placements: &[DepartmentPlacement],
    ) -> AppResult<BuildingStructuralCounts>;

    /// Everything drawn in at most [`OFFICES_PER_FLOOR`] offices of one floor.
    async fn building_floor_details(
        &self,
        company: CompanyId,
        departments: &[DepartmentId],
        desk_limit: usize,
        seat_limit: usize,
        people_limit: usize,
    ) -> AppResult<BuildingFloorDetails>;

    /// Read one internally consistent work snapshot: per-desk open work, active seats, and
    /// same-floor errand origins for `open_floor_desks`, alongside per-floor and building counts
    /// over `summary_placements`, from a single database snapshot.
    async fn building_work_snapshot(
        &self,
        company: CompanyId,
        open_floor_desks: &[Uuid],
        summary_placements: &[DeskPlacement],
    ) -> AppResult<BuildingWorkSnapshot>;
}
