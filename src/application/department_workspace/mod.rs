//! The Departments workspace's reads (plan `ui-department`, decision UI-DEP-WS2-D1): one scope per
//! request, derived from current state by [`DepartmentWorkspace::scope`], from which every
//! structural and operational projection is built. Writes stay with the department use cases; the
//! HTTP layer only parses requests and renders these values.
//!
//! Structure follows `GET /departments` ([`DepartmentUseCases::visible_departments`]). Operational
//! numbers cover only the desks the reader could already inspect a run on
//! ([`InspectionContext`]), so they are of work the reader could open one run at a time.
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration as StdDuration, Instant},
};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        attention::{AttentionUseCases, InspectionContext},
        ports::department::{
            DepartmentPersistence, DepartmentSummary, MAX_DEPARTMENT_SUMMARIES, RosterPosition,
        },
        workflow::{
            board::RunBoardScope,
            reads::{PageRequest, RunFilter, RunLineage, RunStateName, RunSummary, WorkflowReads},
            run_views::RunViews,
        },
    },
    domain::workflow::CompanyId,
    entities::{
        address::AddressTarget,
        attention::AttentionPage,
        department::{
            ArchivedUnits, Department, DepartmentDesk, DepartmentId, DepartmentPrincipal,
        },
        transport::PrincipalId,
        user::Viewer,
    },
    use_cases::department::{DepartmentCapabilities, DepartmentUseCases, department_not_found},
};

pub mod request;
pub use request::*;
mod building;
pub use building::*;
mod cursor;
pub use cursor::*;
mod detail;
pub use detail::*;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

/// The most department cards one listing returns; a larger tree continues by cursor.
pub const MAP_NODE_LIMIT: usize = 100;
/// Inspector and Overview previews (plan 01 §4).
pub const ATTENTION_PREVIEW: usize = 3;
pub const WORK_PREVIEW: usize = 3;
pub const MEMBER_PREVIEW: usize = 5;
pub const DESK_PREVIEW: usize = 5;
/// The longest department search accepted, in characters.
pub const MAX_SEARCH_CHARS: usize = 200;
/// A snapshot slower than this is logged with its phases, as the run board's reads are
/// (`RUN_BOARD_QUERY_WARN_THRESHOLD`).
pub const SNAPSHOT_WARN_THRESHOLD: StdDuration = StdDuration::from_millis(500);

/// A department's indicators. They overlap (a waiting run can own an attention item) and are never
/// summed into one total.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkMetrics {
    pub running: u64,
    pub waiting: u64,
    pub queued: u64,
    /// Top-level runs that succeeded in the window.
    pub done: u64,
    /// Attention items, by source identity.
    pub attention: u64,
}

impl WorkMetrics {
    fn add(&mut self, other: &Self) {
        self.running += other.running;
        self.waiting += other.waiting;
        self.queued += other.queued;
        self.done += other.done;
        self.attention += other.attention;
    }
}

/// One department as a map card, directory row or inspector header shows it.
#[derive(Debug, Clone)]
pub struct DepartmentCard {
    pub department: Department,
    pub summary: DepartmentSummary,
    pub lead: Option<DepartmentPrincipal>,
    /// `None` when the reader inspects none of its desks (and it has some, or they do not manage
    /// it): the card shows the restricted state, not zeroes.
    pub metrics: Option<WorkMetrics>,
    /// Depth below its group's top, for indentation.
    pub depth: usize,
    /// Its parent exists but the reader may not see it; the parent is never named.
    pub parent_unavailable: bool,
}

/// One page of something a cursor continues.
#[derive(Debug, Clone)]
pub struct WorkspacePage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

/// The listing behind the map and the directory.
#[derive(Debug, Clone)]
pub struct WorkspaceListing {
    pub cards: WorkspacePage<DepartmentCard>,
    /// Every visible department matched by search, before paging.
    pub matched: usize,
    /// The company summary over every inspectable desk; `None` when the reader inspects none.
    /// It is not narrowed by search or paging.
    pub total: Option<WorkMetrics>,
    /// The reader inspects fewer desks than the visible departments own, so `total` covers part
    /// of their work (desk grants or management narrow it).
    pub narrowed: bool,
    pub selected: Option<DepartmentCard>,
}

/// A member row: the principal and whether it holds `lead` here.
pub type MemberRow = (DepartmentPrincipal, bool);

/// A desk the department owns, and whether the reader may open it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceDesk {
    pub desk: DepartmentDesk,
    pub readable: bool,
}

/// A run as the department's pages show it: its workflow's title as the run list names it
/// (`None` for a workflow since deleted), its desk, and the agents on its open steps now.
#[derive(Debug, Clone)]
pub struct WorkRow {
    pub summary: RunSummary,
    pub title: Option<String>,
    pub desk: Option<String>,
    pub agents: Vec<String>,
}

/// The selected department's inspector / Overview content.
#[derive(Debug, Clone)]
pub struct DepartmentSnapshot {
    pub card: DepartmentCard,
    pub members: WorkspacePage<MemberRow>,
    pub desks: WorkspacePage<WorkspaceDesk>,
    /// `None` when the reader inspects none of its desks or manages none of it.
    pub attention: Option<AttentionPage>,
    /// Open top-level runs on its inspectable desks, newest first; `None` as for `metrics`.
    pub work: Option<Vec<WorkRow>>,
}

/// Everything a workspace request may read, built only by [`DepartmentWorkspace::scope`].
#[derive(Debug, Clone)]
pub struct WorkspaceScope {
    viewer: Viewer,
    inspection: InspectionContext,
    visible: Vec<Department>,
    /// Visible departments including archived ones, for the Building view (`plan/building-3d/01A.4`).
    building_visible: Vec<Department>,
    /// The inspectable desks of visible departments, each with its department. An archived unit's
    /// desks can stay inspectable, but it has no card, so its work is counted nowhere here.
    inspectable: HashMap<Uuid, DepartmentId>,
    as_of: DateTime<Utc>,
    cutoff: DateTime<Utc>,
    window: CompletionWindow,
}

impl WorkspaceScope {
    pub fn company(&self) -> Uuid {
        self.inspection.read().access.company.id
    }

    pub fn access(&self) -> &crate::entities::company::CompanyAccess {
        &self.inspection.read().access
    }

    pub fn principal(&self) -> PrincipalId {
        self.inspection.read().principal_id
    }

    pub fn as_of(&self) -> DateTime<Utc> {
        self.as_of
    }

    /// Where the completion window starts: UTC midnight for Today, otherwise a rolling window.
    pub fn cutoff(&self) -> DateTime<Utc> {
        self.cutoff
    }

    pub fn window(&self) -> CompletionWindow {
        self.window
    }

    /// The departments the reader may see.
    pub fn visible(&self) -> &[Department] {
        &self.visible
    }

    /// Every department the reader may see, including archived units (for the Building view).
    pub fn building_visible(&self) -> &[Department] {
        &self.building_visible
    }

    /// A visible department; any other is not found.
    pub fn department(&self, id: DepartmentId) -> AppResult<&Department> {
        self.visible
            .iter()
            .find(|department| department.id == id)
            .ok_or_else(department_not_found)
    }

    /// A visible department in the Building view (active or archived); any other is not found.
    pub fn building_department(&self, id: DepartmentId) -> AppResult<&Department> {
        self.building_visible
            .iter()
            .find(|department| department.id == id)
            .ok_or_else(department_not_found)
    }

    pub fn root(&self) -> Option<&Department> {
        self.visible.iter().find(|department| department.is_root)
    }

    pub fn capabilities(&self) -> DepartmentCapabilities<'_> {
        DepartmentCapabilities {
            managed: self.inspection.managed(),
            membership: self.access().membership,
        }
    }

    /// Whether the reader inspects any desk of a visible department: whether the company summary
    /// has numbers.
    pub fn operational(&self) -> bool {
        !self.inspectable.is_empty()
    }

    /// Whether the reader inspects any of `department`'s desks.
    pub fn inspects(&self, department: DepartmentId) -> bool {
        self.inspectable.values().any(|owner| *owner == department)
    }

    fn inspectable_department(&self, desk: Uuid) -> Option<DepartmentId> {
        self.inspectable.get(&desk).copied()
    }

    fn inspectable_desks(&self, department: DepartmentId) -> Vec<Uuid> {
        self.inspectable
            .iter()
            .filter(|(_, owner)| **owner == department)
            .map(|(desk, _)| *desk)
            .collect()
    }

    fn readable(&self, desk: Uuid) -> bool {
        self.inspection.read().visible_channel_ids.contains(&desk)
    }

    pub(crate) fn is_inspectable_desk(&self, desk: Uuid) -> bool {
        self.inspectable.contains_key(&desk)
    }

    /// Every inspectable desk of a visible department, with that department.
    pub(crate) fn inspectable_all(&self) -> &HashMap<Uuid, DepartmentId> {
        &self.inspectable
    }
}

/// The run counts and attention counts of one read, per department.
type DepartmentMetrics = HashMap<DepartmentId, WorkMetrics>;

pub struct DepartmentWorkspace {
    departments: Arc<DepartmentUseCases>,
    roster: Arc<dyn DepartmentPersistence>,
    attention: Arc<AttentionUseCases>,
    runs: Arc<dyn WorkflowReads>,
    titles: Arc<dyn RunViews>,
    budgets: Arc<crate::use_cases::company::CompanyUseCases>,
    building: Arc<dyn crate::application::ports::building::BuildingReads>,
}

impl DepartmentWorkspace {
    pub fn new(
        departments: Arc<DepartmentUseCases>,
        roster: Arc<dyn DepartmentPersistence>,
        attention: Arc<AttentionUseCases>,
        runs: Arc<dyn WorkflowReads>,
        titles: Arc<dyn RunViews>,
        budgets: Arc<crate::use_cases::company::CompanyUseCases>,
        building: Arc<dyn crate::application::ports::building::BuildingReads>,
    ) -> Self {
        Self {
            departments,
            roster,
            attention,
            runs,
            titles,
            budgets,
            building,
        }
    }

    /// The reader's scope in one company, from current state: company access, visible active
    /// departments (archiving a unit archives its subtree, so no active unit has an archived
    /// parent), managed departments, readable and inspectable desks. Someone who is nothing to the
    /// company is told it does not exist; a lookup failure is an error.
    pub async fn scope(
        &self,
        viewer: &Viewer,
        company: Uuid,
        window: CompletionWindow,
    ) -> AppResult<WorkspaceScope> {
        let inspection = self.attention.inspection(viewer, company).await?;
        let building_visible = self
            .departments
            .visible_departments(viewer.user_id, company, ArchivedUnits::Include)
            .await?;
        let visible: Vec<Department> = building_visible
            .iter()
            .filter(|department| !department.is_archived())
            .cloned()
            .collect();
        let visible_ids: HashSet<DepartmentId> =
            visible.iter().map(|department| department.id).collect();
        let inspectable = inspection
            .inspectable()
            .iter()
            .copied()
            .filter(|(_, owner)| visible_ids.contains(owner))
            .collect();
        let as_of = Utc::now();
        Ok(WorkspaceScope {
            viewer: viewer.clone(),
            inspection,
            visible,
            building_visible,
            inspectable,
            as_of,
            cutoff: window.cutoff(as_of),
            window,
        })
    }

    /// The map's or directory's cards, the company summary and the selected department's card.
    pub async fn listing(
        &self,
        scope: &WorkspaceScope,
        request: &WorkspaceRequest,
    ) -> AppResult<WorkspaceListing> {
        if request.q.chars().count() > MAX_SEARCH_CHARS {
            return Err(AppError::BadRequest(format!(
                "Department search is limited to {MAX_SEARCH_CHARS} characters."
            )));
        }
        for id in request.selected.iter().chain(request.branch.iter()) {
            scope.department(*id)?;
        }
        let started = Instant::now();
        // Every visible department's summary: the cards read theirs, and whether the summary has
        // numbers and whether it is narrowed need all of them.
        let visible: Vec<DepartmentId> = scope.visible().iter().map(|d| d.id).collect();
        let summaries = self.summaries(scope, &visible).await?;
        let summarizing = started.elapsed();
        let summarized = has_numbers(scope, &summaries);
        if request.sort == DepartmentSort::Attention && !summarized {
            return Err(AppError::BadRequest(
                "Sorting by attention needs desks you can inspect.".into(),
            ));
        }
        let metrics = self.metrics(scope).await?;
        let counted = started.elapsed() - summarizing;
        let owned: u64 = summaries.values().map(|(summary, _)| summary.desks).sum();
        let narrowed = (scope.inspectable.len() as u64) < owned;
        let total = summarized.then(|| {
            let mut total = WorkMetrics::default();
            for value in metrics.values() {
                total.add(value);
            }
            total
        });
        let ordered = tree_order(scope, request, &metrics);
        let key = scope.cursor_scope(&format!(
            "departments:{}:{}:{}:{}",
            request.view.as_str(),
            request.sort.as_str(),
            request.q,
            request.branch.map_or(String::new(), |id| id.to_string())
        ));
        let start = match request.page.position(&key)? {
            None => 0,
            Some(CursorPosition::Department { id }) => {
                ordered
                    .iter()
                    .position(|(_, department, _)| department.id.as_uuid() == *id)
                    .ok_or_else(invalid_cursor)?
                    + 1
            }
            Some(_) => return Err(invalid_cursor()),
        };
        let limit = request.page.limit().min(MAP_NODE_LIMIT);
        let shown: Vec<_> = ordered.iter().skip(start).take(limit).copied().collect();
        let next_cursor = (ordered.len() > start + shown.len())
            .then(|| {
                shown.last().map(|(_, department, _)| {
                    WorkspaceCursor::encode(
                        &key,
                        CursorPosition::Department {
                            id: department.id.as_uuid(),
                        },
                    )
                })
            })
            .flatten();
        // With no selection, the first department in tree order: the root.
        let selected = request.selected.or_else(|| {
            tree_order(scope, &WorkspaceRequest::default(), &metrics)
                .first()
                .map(|(_, department, _)| department.id)
        });
        let card = |(depth, department, parent_unavailable): (usize, &Department, bool)| {
            build_card(
                scope,
                department,
                depth,
                parent_unavailable,
                &summaries,
                &metrics,
            )
        };
        let items = shown.into_iter().map(card).collect::<AppResult<Vec<_>>>()?;
        let selected = selected
            .map(|id| {
                scope.department(id).and_then(|department| {
                    card((0, department, parent_unavailable(scope, department)))
                })
            })
            .transpose()?;
        warn_if_slow(scope, "listing", counted, summarizing);
        Ok(WorkspaceListing {
            cards: WorkspacePage { items, next_cursor },
            matched: ordered.len(),
            total,
            narrowed,
            selected,
        })
    }

    /// The selected department's inspector / Overview: its card and bounded previews.
    pub async fn snapshot(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
    ) -> AppResult<DepartmentSnapshot> {
        let selected = scope.department(department)?;
        self.snapshot_of(scope, selected).await
    }

    /// The inspector body for a department the caller has resolved. An archived unit
    /// (`plan/building-3d/01A.4`) has no card on the map, so it is read without metrics,
    /// attention or work.
    async fn snapshot_of(
        &self,
        scope: &WorkspaceScope,
        selected: &Department,
    ) -> AppResult<DepartmentSnapshot> {
        let department = selected.id;
        let started = Instant::now();
        let archived = selected.is_archived();
        let metrics = match archived {
            false => self.metrics(scope).await?,
            true => DepartmentMetrics::new(),
        };
        let counted = started.elapsed();
        let summaries = self.summaries(scope, &[department]).await?;
        let card = match archived {
            false => build_card(
                scope,
                selected,
                0,
                parent_unavailable(scope, selected),
                &summaries,
                &metrics,
            )?,
            true => archived_card(scope, selected, &summaries),
        };
        let members = self
            .member_page(scope, department, &PageInput::first(MEMBER_PREVIEW))
            .await?;
        let desks = self
            .desk_page(scope, department, &PageInput::first(DESK_PREVIEW))
            .await?;
        // The card's rule: a manager of a department that owns no desks sees its honest, empty
        // work rather than the restricted state.
        let operational = card.metrics.is_some();
        let attention = match operational {
            true => Some(
                self.attention_page(scope, department, None, ATTENTION_PREVIEW)
                    .await?,
            ),
            false => None,
        };
        let work = match operational {
            true => Some(self.work_preview(scope, department).await?),
            false => None,
        };
        warn_if_slow(scope, "snapshot", counted, started.elapsed() - counted);
        Ok(DepartmentSnapshot {
            card,
            members,
            desks,
            attention,
            work,
        })
    }

    /// A page of the department's members, by name.
    pub async fn members(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        page: &PageInput,
    ) -> AppResult<WorkspacePage<MemberRow>> {
        scope.department(department)?;
        self.member_page(scope, department, page).await
    }

    async fn member_page(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        page: &PageInput,
    ) -> AppResult<WorkspacePage<MemberRow>> {
        let key = scope.cursor_scope(&format!("members:{department}"));
        let after = roster_position(page, &key)?;
        let rows = self
            .roster
            .member_page(
                CompanyId::new(scope.company()),
                department,
                after.as_ref(),
                page.limit() + 1,
            )
            .await?;
        Ok(paged(rows, page.limit(), &key, |(principal, _)| {
            CursorPosition::Roster(RosterPosition {
                own: false,
                name: principal.name.clone(),
                id: principal.principal_id.as_uuid(),
            })
        }))
    }

    /// A page of the desks the department owns, its own desk first; each says whether the reader
    /// may open it.
    pub async fn desks(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        page: &PageInput,
    ) -> AppResult<WorkspacePage<WorkspaceDesk>> {
        scope.department(department)?;
        self.desk_page(scope, department, page).await
    }

    async fn desk_page(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        page: &PageInput,
    ) -> AppResult<WorkspacePage<WorkspaceDesk>> {
        let key = scope.cursor_scope(&format!("desks:{department}"));
        let after = roster_position(page, &key)?;
        let rows = self
            .roster
            .desk_page(
                CompanyId::new(scope.company()),
                department,
                after.as_ref(),
                page.limit() + 1,
            )
            .await?
            .into_iter()
            .map(|desk| WorkspaceDesk {
                readable: scope.readable(desk.id),
                desk,
            })
            .collect();
        Ok(paged(rows, page.limit(), &key, |row| {
            CursorPosition::Roster(RosterPosition {
                own: row.desk.own,
                name: row.desk.slug.clone(),
                id: row.desk.id,
            })
        }))
    }

    /// A page of the department's team attention items, through the manager entry that fixes its
    /// scope. A department the reader does not manage is not found; a managed one whose desks the
    /// reader does not inspect has an empty page.
    pub async fn attention_page(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        cursor: Option<&str>,
        limit: usize,
    ) -> AppResult<AttentionPage> {
        scope.department(department)?;
        if !(1..=PageInput::MAX_LIMIT).contains(&limit) {
            return Err(AppError::BadRequest(format!(
                "Use 1–{} attention items.",
                PageInput::MAX_LIMIT
            )));
        }
        let key = scope.cursor_scope(&format!("attention:{department}"));
        let cursor = match cursor
            .map(WorkspaceCursor::parse)
            .transpose()?
            .as_ref()
            .map(|token| token.position(&key))
            .transpose()?
        {
            None => None,
            Some(CursorPosition::Attention { cursor }) => Some(
                cursor
                    .parse::<crate::entities::attention::AttentionCursor>()
                    .map_err(|_| invalid_cursor())?,
            ),
            Some(_) => return Err(invalid_cursor()),
        };
        let mut page = self
            .attention
            .managed_team_work(
                &scope.viewer,
                scope.company(),
                Some(department),
                cursor.as_ref(),
                limit,
            )
            .await?;
        page.next_cursor = page
            .next_cursor
            .map(|cursor| WorkspaceCursor::encode(&key, CursorPosition::Attention { cursor }));
        Ok(page)
    }

    /// Up to [`WORK_PREVIEW`] open top-level runs on the department's inspectable desks, most
    /// recently created first, read newest first and limited in SQL.
    async fn work_preview(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
    ) -> AppResult<Vec<WorkRow>> {
        let filter = RunFilter {
            lineage: RunLineage::TopLevel,
            department: Some(department),
            channels: Some(scope.inspectable_desks(department)),
            open: true,
            ..RunFilter::default()
        };
        let page = PageRequest::new(None, Some(WORK_PREVIEW as i64))?;
        let company = CompanyId::new(scope.company());
        let runs = self.runs.list_runs(company, &filter, page).await?.items;
        self.work_rows(scope, department, runs).await
    }

    /// Run counts from the run board's grouped read and attention counts from the manager entry,
    /// each kept only for inspectable desks and attributed to the desk's department now.
    async fn metrics(&self, scope: &WorkspaceScope) -> AppResult<DepartmentMetrics> {
        let mut metrics = DepartmentMetrics::new();
        if !scope.operational() {
            return Ok(metrics);
        }
        let counts = self
            .runs
            .run_board_counts(
                CompanyId::new(scope.company()),
                &RunBoardScope::default(),
                scope.cutoff,
            )
            .await?;
        for count in counts {
            let Some(AddressTarget::Desk(desk)) = count.target else {
                continue;
            };
            let Some(department) = scope.inspectable_department(desk) else {
                continue;
            };
            let entry = metrics.entry(department).or_default();
            match count.state {
                RunStateName::Running => entry.running += count.runs,
                RunStateName::Waiting => entry.waiting += count.runs,
                RunStateName::Queued => entry.queued += count.runs,
                RunStateName::Succeeded => entry.done += count.runs,
                RunStateName::Failed | RunStateName::Cancelled => {}
            }
        }
        for (desk, items) in self
            .attention
            .managed_team_work_counts(&scope.viewer, scope.company())
            .await?
        {
            if let Some(department) = scope.inspectable_department(desk) {
                metrics.entry(department).or_default().attention += items;
            }
        }
        Ok(metrics)
    }

    /// Summaries and lead principals of `ids`, which are visible.
    async fn summaries(
        &self,
        scope: &WorkspaceScope,
        ids: &[DepartmentId],
    ) -> AppResult<HashMap<DepartmentId, (DepartmentSummary, Option<DepartmentPrincipal>)>> {
        let company = CompanyId::new(scope.company());
        let mut found = HashMap::new();
        for chunk in ids.chunks(MAX_DEPARTMENT_SUMMARIES) {
            let summaries = self.roster.summaries(company, chunk).await?;
            let leads: Vec<PrincipalId> = summaries
                .iter()
                .filter_map(|summary| summary.lead)
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let principals = self.roster.principals_by_id(company, &leads).await?;
            for summary in summaries {
                let lead = summary.lead.and_then(|lead| {
                    principals
                        .iter()
                        .find(|principal| principal.principal_id == lead)
                        .cloned()
                });
                found.insert(summary.id, (summary, lead));
            }
        }
        Ok(found)
    }
}

fn build_card(
    scope: &WorkspaceScope,
    department: &Department,
    depth: usize,
    parent_unavailable: bool,
    summaries: &HashMap<DepartmentId, (DepartmentSummary, Option<DepartmentPrincipal>)>,
    metrics: &DepartmentMetrics,
) -> AppResult<DepartmentCard> {
    let (summary, lead) = summaries.get(&department.id).cloned().ok_or_else(|| {
        AppError::Internal(format!("Department {} has no summary row", department.id))
    })?;
    Ok(DepartmentCard {
        department: department.clone(),
        summary,
        lead,
        // A manager of a department that owns no desks sees its honest zero; anyone else needs a
        // desk of it they may inspect, or the slot is restricted rather than a misleading zero.
        metrics: (scope.inspects(department.id)
            || (summary.desks == 0 && scope.capabilities().manages(department.id)))
        .then(|| metrics.get(&department.id).copied().unwrap_or_default()),
        depth,
        parent_unavailable,
    })
}

/// Whether the company summary has numbers, by the cards' rule over every visible department: the
/// reader inspects one of its desks, or manages it and it owns none.
fn has_numbers(
    scope: &WorkspaceScope,
    summaries: &HashMap<DepartmentId, (DepartmentSummary, Option<DepartmentPrincipal>)>,
) -> bool {
    scope.operational()
        || summaries
            .values()
            .any(|(summary, _)| summary.desks == 0 && scope.capabilities().manages(summary.id))
}

/// An archived unit's card: its structure only, never numbers.
fn archived_card(
    scope: &WorkspaceScope,
    department: &Department,
    summaries: &HashMap<DepartmentId, (DepartmentSummary, Option<DepartmentPrincipal>)>,
) -> DepartmentCard {
    let (summary, lead) = summaries.get(&department.id).cloned().unwrap_or((
        DepartmentSummary {
            id: department.id,
            people: 0,
            agents: 0,
            desks: 0,
            lead: None,
        },
        None,
    ));
    DepartmentCard {
        department: department.clone(),
        summary,
        lead,
        metrics: None,
        depth: 0,
        parent_unavailable: parent_unavailable(scope, department),
    }
}

fn parent_unavailable(scope: &WorkspaceScope, department: &Department) -> bool {
    department
        .parent_id
        .is_some_and(|parent| scope.department(parent).is_err())
}

fn in_branch(scope: &WorkspaceScope, department: &Department, branch: DepartmentId) -> bool {
    let mut current = Some(department.id);
    for _ in 0..crate::entities::department::MAX_DEPARTMENT_DEPTH {
        if current == Some(branch) {
            return true;
        }
        current = current
            .and_then(|id| scope.department(id).ok())
            .and_then(|department| department.parent_id);
    }
    false
}

/// Visible departments in tree order — the root's tree first, then each department whose parent
/// the reader cannot see, with its own subtree — filtered by search and branch, then sorted.
/// Each entry carries its depth and whether its parent is unavailable.
fn tree_order<'a>(
    scope: &'a WorkspaceScope,
    request: &WorkspaceRequest,
    metrics: &DepartmentMetrics,
) -> Vec<(usize, &'a Department, bool)> {
    let tree = crate::entities::department::department_tree(&scope.visible);
    let (mut rooted, detached): (Vec<_>, Vec<_>) = {
        let mut in_root = false;
        tree.into_iter().partition(|(depth, department)| {
            if *depth == 0 {
                in_root = department.is_root;
            }
            in_root
        })
    };
    rooted.extend(detached);
    let query = request.q.trim().to_lowercase();
    let mut ordered: Vec<_> = rooted
        .into_iter()
        .filter(|(_, department)| {
            (query.is_empty()
                || department.name.to_lowercase().contains(&query)
                || department.slug.as_str().to_lowercase().contains(&query))
                && request
                    .branch
                    .is_none_or(|branch| in_branch(scope, department, branch))
        })
        .map(|(depth, department)| (depth, department, parent_unavailable(scope, department)))
        .collect();
    match request.sort {
        DepartmentSort::Default => {}
        DepartmentSort::Name => ordered.sort_by(|(_, a, _), (_, b, _)| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.as_uuid().cmp(&b.id.as_uuid()))
        }),
        DepartmentSort::Attention => ordered.sort_by_key(|(_, department, _)| {
            (
                std::cmp::Reverse(metrics.get(&department.id).map_or(0, |m| m.attention)),
                department.id.as_uuid(),
            )
        }),
    }
    ordered
}

fn roster_position(page: &PageInput, key: &str) -> AppResult<Option<RosterPosition>> {
    match page.position(key)? {
        None => Ok(None),
        Some(CursorPosition::Roster(position)) => Ok(Some(position.clone())),
        Some(_) => Err(invalid_cursor()),
    }
}

fn paged<T>(
    mut items: Vec<T>,
    limit: usize,
    key: &str,
    position: impl FnOnce(&T) -> CursorPosition,
) -> WorkspacePage<T> {
    let more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = more
        .then(|| {
            items
                .last()
                .map(|item| WorkspaceCursor::encode(key, position(item)))
        })
        .flatten();
    WorkspacePage { items, next_cursor }
}

/// Log a listing, snapshot or detail read past [`SNAPSHOT_WARN_THRESHOLD`], split into the run
/// and attention counts and everything after them (summaries; for a snapshot also the previews,
/// for a detail page its tab).
fn warn_if_slow(
    scope: &WorkspaceScope,
    read: &'static str,
    counts: StdDuration,
    rest: StdDuration,
) {
    if counts + rest <= SNAPSHOT_WARN_THRESHOLD {
        return;
    }
    let ms = |duration: StdDuration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    tracing::warn!(
        read,
        elapsed_ms = ms(counts + rest),
        counts_ms = ms(counts),
        rest_ms = ms(rest),
        company_id = %scope.company(),
        window = scope.window.as_str(),
        departments = scope.visible.len(),
        inspectable_desks = scope.inspectable.len(),
        "Department workspace read is slow"
    );
}

impl CompletionWindow {
    /// Where completions are counted from at `now`: UTC midnight for Today, otherwise a rolling
    /// 7 or 30 days.
    pub fn cutoff(self, now: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Self::Today => now
                .date_naive()
                .and_hms_opt(0, 0, 0)
                .expect("midnight exists")
                .and_utc(),
            Self::Week => now - Duration::days(7),
            Self::Month => now - Duration::days(30),
        }
    }
}
