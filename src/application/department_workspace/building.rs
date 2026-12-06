//! Pure building layout and bounded, authorized floor projection (`plan/building-3d/01`).
//!
//! Layout is computed purely from the viewer's visible departments (including archived units so
//! archiving moves nothing, excluding hidden units so nothing leaves a gap). Projection reads one
//! floor and the building summary in a fixed number of batch queries through [`BuildingReads`];
//! building-wide counts are aggregated in SQL, one row per floor plus one (`plan/building-3d/05C`).
//! [`DepartmentWorkspace::building_floor_work`] re-reads only one floor's open work for the live
//! stream, and [`structure_key`] says which part of a projection is structure rather than work.
use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::*;
use crate::{
    application::ports::building::{
        BuildingDeskSeatRow, BuildingFloorDetails, BuildingOfficeDeskRow, BuildingOfficeLeadRow,
        BuildingOfficePersonRow, BuildingOfficePropsRow, BuildingOpenWork,
        BuildingStructuralCounts, DepartmentPlacement, DeskPlacement, OpenWorkCount,
        OpenWorkCounts, StructuralCount,
    },
    entities::{
        department::{DepartmentIcon, DepartmentKind},
        participant::PrincipalKind,
        thread_activity::ThreadActivity,
    },
};

pub use crate::application::ports::building::OFFICES_PER_FLOOR;
/// Offices on one side of the hallway.
pub const OFFICES_PER_SIDE: usize = OFFICES_PER_FLOOR / 2;
/// Maximum desks drawn per office; additional desks are reported in `extra_desks`.
pub const OFFICE_DESK_LIMIT: usize = 6;
/// Maximum agent seats drawn per desk; additional seats are reported in `extra_seats`.
pub const DESK_SEAT_LIMIT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloorKind {
    Lobby,
    Offices,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HallwaySide {
    Lobby,
    North,
    South,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlantVariant {
    Ficus,
    Fern,
    Monstera,
    Palm,
}

impl PlantVariant {
    const ALL: [Self; 4] = [Self::Ficus, Self::Fern, Self::Monstera, Self::Palm];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtworkVariant {
    Landscape,
    Geometric,
    Botanical,
    Abstract,
}

impl ArtworkVariant {
    const ALL: [Self; 4] = [
        Self::Landscape,
        Self::Geometric,
        Self::Botanical,
        Self::Abstract,
    ];
}

/// Deterministic decoration chosen solely from `(department_id, slot)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeDecoration {
    pub plant: PlantVariant,
    pub artwork: ArtworkVariant,
}

/// One department's pure index position in the building.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutSlot {
    pub department_id: DepartmentId,
    pub top_level_id: DepartmentId,
    pub top_level_name: String,
    pub floor: usize,
    pub side: HallwaySide,
    pub slot: usize,
    pub decoration: OfficeDecoration,
}

/// One floor in the pure layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutFloor {
    pub index: usize,
    pub kind: FloorKind,
    pub name: String,
    pub top_level_names: Vec<String>,
    pub offices: Vec<LayoutSlot>,
}

/// The complete pure layout of a viewer's visible departments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildingLayout {
    pub floors: Vec<LayoutFloor>,
}

impl BuildingLayout {
    /// Which floor `department` occupies, if it is in this layout.
    pub fn floor_of(&self, department: DepartmentId) -> Option<usize> {
        self.floors.iter().find_map(|floor| {
            floor
                .offices
                .iter()
                .any(|slot| slot.department_id == department)
                .then_some(floor.index)
        })
    }

    /// Resolve which floor to open: an explicit selected department's floor takes precedence so
    /// selecting a department on another floor opens that floor; otherwise `requested_floor`
    /// clamped to the building's height; otherwise the first office floor (or lobby if none).
    pub fn resolve_floor(
        &self,
        requested_floor: Option<usize>,
        selected: Option<DepartmentId>,
    ) -> usize {
        if let Some(floor) = selected.and_then(|id| self.floor_of(id)) {
            return floor;
        }
        let max_floor = self.floors.len().saturating_sub(1);
        match requested_floor {
            Some(floor) => floor.min(max_floor),
            None => usize::from(self.floors.len() > 1),
        }
    }

    pub fn floor(&self, index: usize) -> Option<&LayoutFloor> {
        self.floors.get(index)
    }

    /// Every office's department with the floor it sits on.
    fn placements(&self) -> Vec<DepartmentPlacement> {
        self.floors
            .iter()
            .flat_map(|floor| {
                floor.offices.iter().map(move |slot| DepartmentPlacement {
                    department_id: slot.department_id,
                    floor: floor.index,
                })
            })
            .collect()
    }
}

/// Deterministic FNV-1a 64-bit hash with SplitMix64 finalizer over department id, slot and salt.
fn decoration_hash(department_id: DepartmentId, slot: usize, salt: u8) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in department_id.as_uuid().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for byte in (slot as u64).to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash ^= u64::from(salt);
    hash = hash.wrapping_mul(0x100000001b3);
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0xbf58476d1ce4e5b9);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(0x94d049bb133111eb);
    hash ^ (hash >> 31)
}

/// Choose an office's plant and artwork purely from its department id and slot index.
pub fn office_decoration(department_id: DepartmentId, slot: usize) -> OfficeDecoration {
    let plant_idx = (decoration_hash(department_id, slot, 1) as usize) % PlantVariant::ALL.len();
    let artwork_idx =
        (decoration_hash(department_id, slot, 2) as usize) % ArtworkVariant::ALL.len();
    OfficeDecoration {
        plant: PlantVariant::ALL[plant_idx],
        artwork: ArtworkVariant::ALL[artwork_idx],
    }
}

fn by_creation(a: &Department, b: &Department) -> std::cmp::Ordering {
    (a.created_at, a.id.as_uuid()).cmp(&(b.created_at, b.id.as_uuid()))
}

/// Turn a viewer's visible departments into floor, hallway-side and slot indices.
///
/// Pure: reads no database and takes no clock. Siblings are ordered by `(created_at, id)` so
/// renames never move an office. The root department sits on ground floor `0` (lobby); every other
/// visible department fills floors `1..` in depth-first tree order at `OFFICES_PER_FLOOR` per
/// floor. Hidden departments are absent from `visible` and leave no gap.
pub fn building_layout(visible: &[Department]) -> BuildingLayout {
    let root = visible.iter().find(|department| department.is_root);
    let visible_ids: HashSet<DepartmentId> = visible.iter().map(|d| d.id).collect();
    let non_root: Vec<&Department> = visible.iter().filter(|d| !d.is_root).collect();
    let mut children: HashMap<DepartmentId, Vec<&Department>> = HashMap::new();
    let mut top_levels: Vec<&Department> = Vec::new();
    for department in non_root {
        let parent_is_non_root = department
            .parent_id
            .filter(|parent| Some(*parent) != root.map(|r| r.id) && visible_ids.contains(parent));
        match parent_is_non_root {
            Some(parent) => children.entry(parent).or_default().push(department),
            None => top_levels.push(department),
        }
    }
    top_levels.sort_by(|a, b| by_creation(a, b));
    for siblings in children.values_mut() {
        siblings.sort_by(|a, b| by_creation(a, b));
    }

    let mut walked: Vec<(&Department, DepartmentId, String)> = Vec::new();
    let mut visited: HashSet<DepartmentId> = HashSet::new();
    for top in top_levels {
        walk_subtree(top, top.id, &top.name, &children, &mut visited, &mut walked);
    }

    let mut floors = Vec::new();
    let lobby_offices = root
        .map(|department| {
            vec![LayoutSlot {
                department_id: department.id,
                top_level_id: department.id,
                top_level_name: department.name.clone(),
                floor: 0,
                side: HallwaySide::Lobby,
                slot: 0,
                decoration: office_decoration(department.id, 0),
            }]
        })
        .unwrap_or_default();
    let lobby_name = root
        .map(|department| department.name.clone())
        .unwrap_or_else(|| "Lobby".into());
    floors.push(LayoutFloor {
        index: 0,
        kind: FloorKind::Lobby,
        name: lobby_name.clone(),
        top_level_names: root.map(|_| vec![lobby_name]).unwrap_or_default(),
        offices: lobby_offices,
    });

    for (chunk_idx, chunk) in walked.chunks(OFFICES_PER_FLOOR).enumerate() {
        let floor_index = chunk_idx + 1;
        let mut top_level_names = Vec::new();
        let mut seen_tops = HashSet::new();
        let mut offices = Vec::with_capacity(chunk.len());
        for (idx, (department, top_id, top_name)) in chunk.iter().enumerate() {
            if seen_tops.insert(*top_id) {
                top_level_names.push(top_name.clone());
            }
            let side = if idx < OFFICES_PER_SIDE {
                HallwaySide::North
            } else {
                HallwaySide::South
            };
            let slot = idx % OFFICES_PER_SIDE;
            offices.push(LayoutSlot {
                department_id: department.id,
                top_level_id: *top_id,
                top_level_name: top_name.clone(),
                floor: floor_index,
                side,
                slot,
                decoration: office_decoration(department.id, slot),
            });
        }
        floors.push(LayoutFloor {
            index: floor_index,
            kind: FloorKind::Offices,
            name: top_level_names.join(", "),
            top_level_names,
            offices,
        });
    }

    BuildingLayout { floors }
}

fn walk_subtree<'a>(
    department: &'a Department,
    top_id: DepartmentId,
    top_name: &str,
    children: &HashMap<DepartmentId, Vec<&'a Department>>,
    visited: &mut HashSet<DepartmentId>,
    out: &mut Vec<(&'a Department, DepartmentId, String)>,
) {
    if !visited.insert(department.id) {
        return;
    }
    out.push((department, top_id, top_name.to_owned()));
    if let Some(kids) = children.get(&department.id) {
        for child in kids {
            walk_subtree(child, top_id, top_name, children, visited, out);
        }
    }
}

// ---------------------------------------------------------------------------
// Building & floor projection (JSON data contract — IDs and enums only, no HTML or colours)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildingProjection {
    pub building: BuildingSummary,
    pub floor: FloorProjection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildingSummary {
    pub floor_count: usize,
    pub offices: u64,
    pub agents: u64,
    pub seats: u64,
    pub people: u64,
    pub open_work: Option<u64>,
    pub working_agents: Option<u64>,
    pub floors: Vec<FloorSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloorSummary {
    pub index: usize,
    pub kind: FloorKind,
    pub name: String,
    pub offices: u64,
    pub agents: u64,
    pub seats: u64,
    pub people: u64,
    pub open_work: Option<u64>,
    pub working_agents: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloorProjection {
    pub index: usize,
    pub kind: FloorKind,
    pub name: String,
    pub offices: u64,
    pub agents: u64,
    pub seats: u64,
    pub people: u64,
    pub open_work: Option<u64>,
    pub working_agents: Option<u64>,
    pub units: Vec<OfficeProjection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeProjection {
    pub id: DepartmentId,
    pub name: String,
    pub kind: DepartmentKind,
    pub target_date: Option<NaiveDate>,
    pub icon: DepartmentIcon,
    pub archived: bool,
    pub inspects: bool,
    pub top_level_id: DepartmentId,
    pub side: HallwaySide,
    pub slot: usize,
    pub decoration: OfficeDecoration,
    pub lead: Option<OfficePrincipal>,
    pub props: OfficeProps,
    pub people: Vec<OfficePrincipal>,
    pub desks: Vec<OfficeDesk>,
    pub extra_desks: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficePrincipal {
    pub principal_id: PrincipalId,
    pub kind: PrincipalKind,
    pub name: String,
    pub avatar: Option<String>,
    pub agent_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeProps {
    pub knowledge: bool,
    pub connections: bool,
    pub skills: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeDesk {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub readable: bool,
    pub slot: usize,
    pub seats: Vec<DeskSeat>,
    pub extra_seats: u64,
    /// Present only when the viewer inspects the department and can read this desk.
    pub work: Option<DeskWork>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskSeat {
    pub agent_id: Uuid,
    pub principal_id: PrincipalId,
    pub name: String,
    pub detail: String,
    pub avatar: Option<String>,
    pub slot: usize,
    /// `Some(true)` when an open run on this desk uses a version containing this agent;
    /// `None` when the viewer may not inspect this desk.
    pub active: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskWork {
    pub queued: u64,
    pub working: u64,
    pub awaiting_review: u64,
    pub needs_attention: u64,
    pub waiting: u64,
    pub open_total: u64,
    /// Inspectable desks on the same floor that hold a parent run of an open run on this desk.
    pub origin_desks: Vec<Uuid>,
}

impl DeskWork {
    fn record(&mut self, activity: ThreadActivity, count: u64) {
        let slot = match activity {
            ThreadActivity::Queued => &mut self.queued,
            ThreadActivity::Working => &mut self.working,
            ThreadActivity::AwaitingReview => &mut self.awaiting_review,
            ThreadActivity::NeedsAttention => &mut self.needs_attention,
            ThreadActivity::Waiting => &mut self.waiting,
            // The building shows open work only; the open-run reads never select a failed run
            // (`plan/building-3d/05C.4`).
            ThreadActivity::Failed => return,
        };
        *slot += count;
        self.open_total += count;
    }
}

/// One office's identity and archive state, as the access key compares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficeAccess {
    pub id: DepartmentId,
    pub archived: bool,
}

/// What a reader may know about one open floor, beyond its work: the resolved floor, its offices in
/// layout order, every inspectable desk the floor's departments own (drawn or not), and which of the
/// drawn desks the reader may open. The live stream re-reads only the floor's work while this stays
/// the same, and falls back to the full projection when it changes (`plan/building-3d/05A.3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloorAccessKey {
    pub floor: usize,
    pub offices: Vec<OfficeAccess>,
    pub inspectable_desks: BTreeSet<Uuid>,
    pub readable_drawn_desks: BTreeSet<Uuid>,
}

/// The access key of `floor` (already resolved against the layout) for `scope`.
pub fn floor_access_key(
    scope: &WorkspaceScope,
    floor: usize,
    drawn_desks: &[Uuid],
) -> FloorAccessKey {
    let layout = building_layout(scope.building_visible());
    access_key(scope, &layout, floor, drawn_desks)
}

fn access_key(
    scope: &WorkspaceScope,
    layout: &BuildingLayout,
    floor: usize,
    drawn_desks: &[Uuid],
) -> FloorAccessKey {
    let archived: HashMap<DepartmentId, bool> = scope
        .building_visible()
        .iter()
        .map(|department| (department.id, department.is_archived()))
        .collect();
    let offices: Vec<OfficeAccess> = layout
        .floor(floor)
        .map(|open| {
            open.offices
                .iter()
                .map(|slot| OfficeAccess {
                    id: slot.department_id,
                    archived: archived.get(&slot.department_id).copied().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    let owners: HashSet<DepartmentId> = offices.iter().map(|office| office.id).collect();
    FloorAccessKey {
        floor,
        inspectable_desks: scope
            .inspectable_all()
            .iter()
            .filter(|(_, owner)| owners.contains(*owner))
            .map(|(desk, _)| *desk)
            .collect(),
        readable_drawn_desks: drawn_desks
            .iter()
            .copied()
            .filter(|desk| scope.readable(*desk))
            .collect(),
        offices,
    }
}

/// One floor's open work for the live stream: per-desk work and active seats of every inspectable
/// desk on the floor, and the floor's counts, without any structural or building-wide read.
#[derive(Debug, Clone)]
pub struct FloorWork {
    pub access: FloorAccessKey,
    work: WorkIndex,
    pub open_work: Option<u64>,
    pub working_agents: Option<u64>,
}

impl FloorWork {
    /// Set `desk`'s work and its seats' active state exactly as the full projection would.
    pub fn apply_to(&self, desk: &mut OfficeDesk) {
        self.work
            .apply(self.access.inspectable_desks.contains(&desk.id), desk);
    }
}

/// The structure of a projection: everything but its work. Work is reduced to presence, so a desk
/// the reader inspects keeps `Some` and the rest keep `None`: `desk.work` becomes
/// `Some(DeskWork::default())`, `seat.active` becomes `Some(false)`, and every `open_work` and
/// `working_agents` becomes `Some(0)`. Two projections with equal keys differ only in work
/// (`plan/building-3d/05` D1.2). `building-view.js` `structureKey` is the same reduction; the browser
/// fixture export proves the two serialize byte for byte the same.
pub fn structure_key(projection: &BuildingProjection) -> BuildingProjection {
    fn presence(count: &mut Option<u64>) {
        if count.is_some() {
            *count = Some(0);
        }
    }
    let mut key = projection.clone();
    presence(&mut key.building.open_work);
    presence(&mut key.building.working_agents);
    for floor in &mut key.building.floors {
        presence(&mut floor.open_work);
        presence(&mut floor.working_agents);
    }
    presence(&mut key.floor.open_work);
    presence(&mut key.floor.working_agents);
    for unit in &mut key.floor.units {
        for desk in &mut unit.desks {
            if desk.work.is_some() {
                desk.work = Some(DeskWork::default());
            }
            for seat in &mut desk.seats {
                if seat.active.is_some() {
                    seat.active = Some(false);
                }
            }
        }
    }
    key
}

impl DepartmentWorkspace {
    /// Read the building summary and one open floor's projection for `scope`.
    pub async fn building(
        &self,
        scope: &WorkspaceScope,
        requested_floor: Option<usize>,
        selected: Option<DepartmentId>,
    ) -> AppResult<BuildingProjection> {
        if let Some(id) = selected {
            scope.building_department(id)?;
        }
        let layout = building_layout(scope.building_visible());
        let floor_index = layout.resolve_floor(requested_floor, selected);
        let open_layout = layout.floor(floor_index).ok_or_else(|| {
            AppError::Internal("Building layout always contains at least a lobby floor".into())
        })?;
        let company = CompanyId::new(scope.company());
        let structural = self
            .building
            .building_structural_totals(company, &layout.placements())
            .await?;
        let floor_dept_ids: Vec<DepartmentId> = open_layout
            .offices
            .iter()
            .map(|slot| slot.department_id)
            .collect();
        let details = self
            .building
            .building_floor_details(
                company,
                &floor_dept_ids,
                OFFICE_DESK_LIMIT,
                DESK_SEAT_LIMIT,
                MEMBER_PREVIEW,
            )
            .await?;
        let desks = inspectable_placements(scope, &layout);
        let open_work = self
            .building
            .building_open_work_by_floor(company, &desks)
            .await?;
        let floor_desks: Vec<Uuid> = desks
            .iter()
            .filter(|placement| placement.floor == floor_index)
            .map(|placement| placement.desk_id)
            .collect();
        let floor_work = self
            .building
            .building_open_work(company, &floor_desks)
            .await?;

        Ok(assemble_building(
            scope,
            &layout,
            floor_index,
            BuildingCounts {
                structural,
                open_work,
                inspected_floors: desks.iter().map(|placement| placement.floor).collect(),
            },
            details,
            index_open_work(floor_work),
        ))
    }

    /// One floor's open work for the live stream (`plan/building-3d/05A.3`): the floor is resolved
    /// as [`Self::building`] resolves it, and only its inspectable desks are read, through the same
    /// per-desk and per-floor statements the full projection uses, so both report the same numbers.
    pub async fn building_floor_work(
        &self,
        scope: &WorkspaceScope,
        requested_floor: usize,
        drawn_desks: &[Uuid],
    ) -> AppResult<FloorWork> {
        let layout = building_layout(scope.building_visible());
        let floor_index = layout.resolve_floor(Some(requested_floor), None);
        let access = access_key(scope, &layout, floor_index, drawn_desks);
        let company = CompanyId::new(scope.company());
        let floor_desks: Vec<Uuid> = access.inspectable_desks.iter().copied().collect();
        let work = self
            .building
            .building_open_work(company, &floor_desks)
            .await?;
        let placements: Vec<DeskPlacement> = floor_desks
            .iter()
            .map(|desk_id| DeskPlacement {
                desk_id: *desk_id,
                floor: floor_index,
            })
            .collect();
        let counts = self
            .building
            .building_open_work_by_floor(company, &placements)
            .await?;
        let count = floor_open_work(&counts, floor_index);
        let inspects = !floor_desks.is_empty();
        Ok(FloorWork {
            access,
            work: index_open_work(work),
            open_work: inspects.then_some(count.open_runs),
            working_agents: inspects.then_some(count.working_agents),
        })
    }

    /// Snapshot for the Building view's inspector: works for archived visible departments too
    /// (read-only structure with `metrics: None`, `attention: None`, `work: None`).
    pub async fn building_snapshot(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
    ) -> AppResult<DepartmentSnapshot> {
        let selected = scope.building_department(department)?;
        self.snapshot_of(scope, selected).await
    }
}

/// Every inspectable desk with the floor of the department that owns it.
fn inspectable_placements(scope: &WorkspaceScope, layout: &BuildingLayout) -> Vec<DeskPlacement> {
    let floors: HashMap<DepartmentId, usize> = layout
        .placements()
        .into_iter()
        .map(|placement| (placement.department_id, placement.floor))
        .collect();
    scope
        .inspectable_all()
        .iter()
        .filter_map(|(desk, owner)| {
            floors.get(owner).map(|floor| DeskPlacement {
                desk_id: *desk,
                floor: *floor,
            })
        })
        .collect()
}

fn floor_open_work(counts: &OpenWorkCounts, floor: usize) -> OpenWorkCount {
    counts
        .floors
        .iter()
        .find(|row| row.floor == floor)
        .map(|row| row.count)
        .unwrap_or_default()
}

#[derive(Debug, Clone, Default)]
struct WorkIndex {
    by_desk: HashMap<Uuid, DeskWork>,
    active_seats: HashSet<(Uuid, Uuid)>,
}

impl WorkIndex {
    /// The one place a desk's work and its seats' active state are set: `None` unless the reader
    /// inspects the desk.
    fn apply(&self, inspectable: bool, desk: &mut OfficeDesk) {
        desk.work = inspectable.then(|| self.by_desk.get(&desk.id).cloned().unwrap_or_default());
        for seat in &mut desk.seats {
            seat.active =
                inspectable.then(|| self.active_seats.contains(&(desk.id, seat.agent_id)));
        }
    }
}

fn index_open_work(work: BuildingOpenWork) -> WorkIndex {
    let mut by_desk: HashMap<Uuid, DeskWork> = HashMap::new();
    for row in work.run_counts {
        if let Some(activity) = ThreadActivity::from_run(&row.state, row.waiting_reason.as_deref())
        {
            by_desk
                .entry(row.desk_id)
                .or_default()
                .record(activity, row.runs);
        }
    }
    for origin in work.errand_origins {
        if origin.origin_desk_id != origin.desk_id {
            let entry = by_desk.entry(origin.desk_id).or_default();
            if !entry.origin_desks.contains(&origin.origin_desk_id) {
                entry.origin_desks.push(origin.origin_desk_id);
            }
        }
    }
    for entry in by_desk.values_mut() {
        entry.origin_desks.sort_unstable();
    }
    WorkIndex {
        by_desk,
        active_seats: work
            .active_seats
            .into_iter()
            .map(|row| (row.desk_id, row.agent_id))
            .collect(),
    }
}

/// The building-wide counts of one read: structural counts and open work per floor from SQL, and
/// the floors on which the reader inspects at least one desk.
struct BuildingCounts {
    structural: BuildingStructuralCounts,
    open_work: OpenWorkCounts,
    inspected_floors: HashSet<usize>,
}

fn assemble_building(
    scope: &WorkspaceScope,
    layout: &BuildingLayout,
    floor_index: usize,
    counts: BuildingCounts,
    details: BuildingFloorDetails,
    work_index: WorkIndex,
) -> BuildingProjection {
    let dept_by_id: HashMap<DepartmentId, &Department> =
        scope.building_visible().iter().map(|d| (d.id, d)).collect();
    let building = build_building_summary(scope, layout, &counts);
    let open_summary = building.floors[floor_index].clone();
    let units = build_floor_units(
        scope,
        &layout.floors[floor_index],
        &dept_by_id,
        details,
        &work_index,
    );
    let floor = FloorProjection {
        index: open_summary.index,
        kind: open_summary.kind,
        name: open_summary.name,
        offices: open_summary.offices,
        agents: open_summary.agents,
        seats: open_summary.seats,
        people: open_summary.people,
        open_work: open_summary.open_work,
        working_agents: open_summary.working_agents,
        units,
    };
    BuildingProjection { building, floor }
}

fn build_building_summary(
    scope: &WorkspaceScope,
    layout: &BuildingLayout,
    counts: &BuildingCounts,
) -> BuildingSummary {
    let structural: HashMap<usize, StructuralCount> = counts
        .structural
        .floors
        .iter()
        .map(|row| (row.floor, row.count))
        .collect();
    let floors: Vec<FloorSummary> = layout
        .floors
        .iter()
        .map(|fl| {
            let count = structural.get(&fl.index).copied().unwrap_or_default();
            let inspects = counts.inspected_floors.contains(&fl.index);
            let work = floor_open_work(&counts.open_work, fl.index);
            FloorSummary {
                index: fl.index,
                kind: fl.kind,
                name: fl.name.clone(),
                offices: fl.offices.len() as u64,
                agents: count.agents,
                seats: count.seats,
                people: count.people,
                open_work: inspects.then_some(work.open_runs),
                working_agents: inspects.then_some(work.working_agents),
            }
        })
        .collect();

    let total_offices: u64 = layout.floors.iter().map(|fl| fl.offices.len() as u64).sum();
    let operational = scope.operational();
    let building = counts.structural.building;
    BuildingSummary {
        floor_count: layout.floors.len(),
        offices: total_offices,
        agents: building.agents,
        seats: building.seats,
        people: building.people,
        open_work: operational.then_some(counts.open_work.building.open_runs),
        working_agents: operational.then_some(counts.open_work.building.working_agents),
        floors,
    }
}

fn build_floor_units(
    scope: &WorkspaceScope,
    floor: &LayoutFloor,
    dept_by_id: &HashMap<DepartmentId, &Department>,
    details: BuildingFloorDetails,
    work_index: &WorkIndex,
) -> Vec<OfficeProjection> {
    let mut desks_by_dept: HashMap<DepartmentId, Vec<BuildingOfficeDeskRow>> = HashMap::new();
    for desk in details.desks {
        desks_by_dept
            .entry(desk.department_id)
            .or_default()
            .push(desk);
    }
    let mut seats_by_desk: HashMap<Uuid, Vec<BuildingDeskSeatRow>> = HashMap::new();
    for seat in details.seats {
        seats_by_desk.entry(seat.desk_id).or_default().push(seat);
    }
    let leads_by_dept: HashMap<DepartmentId, BuildingOfficeLeadRow> = details
        .leads
        .into_iter()
        .map(|row| (row.department_id, row))
        .collect();
    let mut people_by_dept: HashMap<DepartmentId, Vec<BuildingOfficePersonRow>> = HashMap::new();
    for person in details.people {
        people_by_dept
            .entry(person.department_id)
            .or_default()
            .push(person);
    }
    let props_by_dept: HashMap<DepartmentId, BuildingOfficePropsRow> = details
        .props
        .into_iter()
        .map(|row| (row.department_id, row))
        .collect();

    floor
        .offices
        .iter()
        .filter_map(|slot| {
            let department = *dept_by_id.get(&slot.department_id)?;
            let dept_desks = desks_by_dept
                .remove(&slot.department_id)
                .unwrap_or_default();
            let total_desks = dept_desks.first().map_or(0, |row| row.total_desks);
            let extra_desks = total_desks.saturating_sub(dept_desks.len() as u64);
            let desks = dept_desks
                .into_iter()
                .enumerate()
                .map(|(desk_slot, desk)| {
                    let seat_rows = seats_by_desk.remove(&desk.desk_id).unwrap_or_default();
                    build_office_desk(scope, desk, desk_slot, seat_rows, work_index)
                })
                .collect();
            let lead = leads_by_dept
                .get(&slot.department_id)
                .map(|row| OfficePrincipal {
                    principal_id: row.principal.principal_id,
                    kind: row.principal.kind,
                    name: row.principal.name.clone(),
                    avatar: row.principal.avatar.as_ref().map(|a| a.to_string()),
                    agent_id: row.agent_id,
                });
            let people = people_by_dept
                .remove(&slot.department_id)
                .unwrap_or_default()
                .into_iter()
                .map(|row| OfficePrincipal {
                    principal_id: row.principal.principal_id,
                    kind: row.principal.kind,
                    name: row.principal.name,
                    avatar: row.principal.avatar.map(|a| a.to_string()),
                    agent_id: None,
                })
                .collect();
            let props =
                props_by_dept
                    .get(&slot.department_id)
                    .map_or_else(OfficeProps::default, |row| OfficeProps {
                        knowledge: row.knowledge,
                        connections: row.connections,
                        skills: row.skills,
                    });
            Some(OfficeProjection {
                id: department.id,
                name: department.name.clone(),
                kind: department.kind,
                target_date: department.target_date,
                icon: department.icon,
                archived: department.is_archived(),
                inspects: !department.is_archived() && scope.inspects(department.id),
                top_level_id: slot.top_level_id,
                side: slot.side,
                slot: slot.slot,
                decoration: slot.decoration,
                lead,
                props,
                people,
                desks,
                extra_desks,
            })
        })
        .collect()
}

fn build_office_desk(
    scope: &WorkspaceScope,
    desk: BuildingOfficeDeskRow,
    slot: usize,
    seat_rows: Vec<BuildingDeskSeatRow>,
    work_index: &WorkIndex,
) -> OfficeDesk {
    let total_seats = seat_rows.first().map_or(0, |row| row.total_seats);
    let extra_seats = total_seats.saturating_sub(seat_rows.len() as u64);
    let seats = seat_rows
        .into_iter()
        .enumerate()
        .map(|(seat_slot, seat)| DeskSeat {
            agent_id: seat.agent_id,
            principal_id: seat.principal_id,
            name: seat.name,
            detail: seat.detail,
            avatar: seat.avatar.map(|a| a.to_string()),
            slot: seat_slot,
            active: None,
        })
        .collect();
    let mut office_desk = OfficeDesk {
        id: desk.desk_id,
        name: desk.name,
        slug: desk.slug,
        readable: scope.readable(desk.desk_id),
        slot,
        seats,
        extra_seats,
        work: None,
    };
    work_index.apply(scope.is_inspectable_desk(office_desk.id), &mut office_desk);
    office_desk
}

#[cfg(test)]
#[path = "building_tests.rs"]
pub(crate) mod building_tests;
