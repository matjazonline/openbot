//! One server-sent event stream for the Building view (`plan/building-3d/03A`, `05A`).
//!
//! Events are hints: a wake only means "read again", under the viewer's current authority. The
//! stream keeps a mirror of the document the browser holds and sends what differs from it:
//!
//! - a wake reads only the open floor's work, and sends a `desk` event per drawn desk that differs
//!   (more than [`FLOOR_RESYNC_AFTER`] become one `floor` event);
//! - the first frame, a lag or `Resync`, a changed access key and the periodic recheck read the
//!   whole projection, and send `floor` when its structure or counts changed beyond what `desk`
//!   events carry.
//!
//! A notification payload is never forwarded.
use super::live_updates::{Pass, RefreshScheduler, RefreshTiming, Wake, building_floor_wake_ups};
use crate::{
    adapters::http::{app_state::AppState, auth::AuthError},
    app_error::{AppError, AppResult},
    application::department_workspace::{
        BuildingProjection, CompletionWindow, DepartmentWorkspace, DeskWork, FloorAccessKey,
        OfficeDesk, WorkspaceScope, floor_access_key, structure_key,
    },
    domain::monitoring::MonitoringService,
    entities::user::Viewer,
    infra::events::MailboxEvents,
};
use axum::{
    extract::{FromRequestParts, Query},
    http::request::Parts,
    response::{
        Sse,
        sse::{Event, KeepAlive},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    convert::Infallible,
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::time::Instant;
use tokio_stream::Stream;
use uuid::Uuid;

pub const BUILDING_DESK_EVENT: &str = "desk";
pub const BUILDING_FLOOR_EVENT: &str = "floor";
/// More drawn desks than this differing in one pass are sent as one `floor` event.
pub const FLOOR_RESYNC_AFTER: usize = 20;
/// Wakes gather for 250 ms, reads start at least 250 ms apart, and a full read runs every 30 s
/// without any wake (`plan/building-3d/05A.2`, `05A.5`).
pub(super) const BUILDING_REFRESH: RefreshTiming = RefreshTiming {
    debounce: Duration::from_millis(250),
    spacing: Duration::from_millis(250),
    recheck: Duration::from_secs(30),
};
const REFRESH_METRIC: &str = "building_stream_refresh_duration_seconds";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BuildingEventsQuery {
    pub company_id: Uuid,
    pub floor: usize,
}

pub(super) struct BuildingStreamState {
    workspace: Arc<DepartmentWorkspace>,
    monitoring: Arc<dyn MonitoringService>,
    events: MailboxEvents,
    viewer: Viewer,
}

impl FromRequestParts<AppState> for BuildingStreamState {
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self {
            workspace: state.department_workspace.clone(),
            monitoring: state.monitoring.clone(),
            events: state.events.clone(),
            viewer: Viewer::from_request_parts(parts, state).await?,
        })
    }
}

/// Payload emitted for a `desk` SSE event: one changed inspectable desk on the open floor, and the
/// floor's counts after the change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct BuildingDeskEvent {
    pub floor: usize,
    pub desk_id: Uuid,
    pub work: DeskWork,
    pub active_agents: Vec<Uuid>,
    pub origin_desks: Vec<Uuid>,
    pub floor_open_work: Option<u64>,
    pub floor_working_agents: Option<u64>,
}

/// What the browser holds: the last `floor` event with every later `desk` event applied, and the
/// access key of the read that produced it (`plan/building-3d/05` D1.1).
struct Mirror {
    projection: BuildingProjection,
    access: FloorAccessKey,
}

impl Mirror {
    fn new(scope: &WorkspaceScope, projection: BuildingProjection) -> Self {
        let access = floor_access_key(scope, projection.floor.index, &drawn_desks(&projection));
        Self { projection, access }
    }

    /// The drawn desks whose run changes wake the stream: those the reader inspects.
    fn woken_by(&self) -> HashSet<Uuid> {
        self.projection
            .floor
            .units
            .iter()
            .flat_map(|unit| unit.desks.iter())
            .filter(|desk| desk.work.is_some())
            .map(|desk| desk.id)
            .collect()
    }

    /// Apply `desks` and the floor counts exactly as the browser's `applyDeskEvent` does.
    fn patch(&mut self, desks: &[OfficeDesk], open_work: Option<u64>, working_agents: Option<u64>) {
        let projection = &mut self.projection;
        for changed in desks {
            if let Some(desk) = projection
                .floor
                .units
                .iter_mut()
                .flat_map(|unit| unit.desks.iter_mut())
                .find(|desk| desk.id == changed.id)
            {
                *desk = changed.clone();
            }
        }
        projection.floor.open_work = open_work;
        projection.floor.working_agents = working_agents;
        let open = projection.floor.index;
        if let Some(summary) = projection
            .building
            .floors
            .iter_mut()
            .find(|summary| summary.index == open)
        {
            summary.open_work = open_work;
            summary.working_agents = working_agents;
        }
    }
}

fn drawn_desks(projection: &BuildingProjection) -> Vec<Uuid> {
    projection
        .floor
        .units
        .iter()
        .flat_map(|unit| unit.desks.iter().map(|desk| desk.id))
        .collect()
}

/// What one pass sends.
enum Sent {
    Unchanged,
    Desks(Vec<BuildingDeskEvent>),
    Floor,
}

impl Sent {
    fn outcome(&self) -> &'static str {
        match self {
            Sent::Unchanged => "unchanged",
            Sent::Desks(_) => "desk",
            Sent::Floor => "floor",
        }
    }
}

#[derive(Clone, Copy)]
enum Read {
    Work,
    Full,
}

impl Read {
    fn label(self) -> &'static str {
        match self {
            Read::Work => "work",
            Read::Full => "full",
        }
    }
}

/// Why a pass ends the stream.
enum Ended {
    /// The viewer is no longer on the company's team.
    Revoked,
    /// A read failed; the browser reconnects.
    Failed(Read, AppError),
}

fn desk_events(
    floor: usize,
    desks: &[OfficeDesk],
    open_work: Option<u64>,
    working_agents: Option<u64>,
) -> Vec<BuildingDeskEvent> {
    desks
        .iter()
        .filter_map(|desk| {
            let work = desk.work.clone()?;
            Some(BuildingDeskEvent {
                floor,
                desk_id: desk.id,
                origin_desks: work.origin_desks.clone(),
                work,
                active_agents: desk
                    .seats
                    .iter()
                    .filter(|seat| seat.active == Some(true))
                    .map(|seat| seat.agent_id)
                    .collect(),
                floor_open_work: open_work,
                floor_working_agents: working_agents,
            })
        })
        .collect()
}

/// Compare a full read with the mirror (`plan/building-3d/05` D1.2) and make the mirror equal to
/// it. `floor` when the structure differs, when more than [`FLOOR_RESYNC_AFTER`] drawn desks
/// differ, or when `desk` events could not carry the whole difference; otherwise one `desk` event
/// per differing desk.
fn compare(mirror: &mut Mirror, scope: &WorkspaceScope, next: BuildingProjection) -> Sent {
    let sent = if structure_key(&mirror.projection) != structure_key(&next) {
        Sent::Floor
    } else {
        let mut patched = Mirror {
            projection: mirror.projection.clone(),
            access: mirror.access.clone(),
        };
        let changed: Vec<OfficeDesk> = next
            .floor
            .units
            .iter()
            .flat_map(|unit| unit.desks.iter())
            .zip(
                mirror
                    .projection
                    .floor
                    .units
                    .iter()
                    .flat_map(|unit| unit.desks.iter()),
            )
            .filter(|(new, old)| new != old)
            .map(|(new, _)| new.clone())
            .collect();
        if !changed.is_empty() {
            patched.patch(&changed, next.floor.open_work, next.floor.working_agents);
        }
        if changed.len() > FLOOR_RESYNC_AFTER
            || changed.iter().any(|desk| desk.work.is_none())
            || patched.projection != next
        {
            Sent::Floor
        } else if changed.is_empty() {
            Sent::Unchanged
        } else {
            Sent::Desks(desk_events(
                next.floor.index,
                &changed,
                next.floor.open_work,
                next.floor.working_agents,
            ))
        }
    };
    *mirror = Mirror::new(scope, next);
    sent
}

/// The viewer's scope in the company while they are on its team; `None` once they are not, or the
/// company no longer knows them (`plan/building-3d/05` D1.6).
async fn team_scope(
    state: &BuildingStreamState,
    company_id: Uuid,
) -> AppResult<Option<WorkspaceScope>> {
    match state
        .workspace
        .scope(&state.viewer, company_id, CompletionWindow::default())
        .await
    {
        Ok(scope) if scope.access().membership.is_team() => Ok(Some(scope)),
        Ok(_) | Err(AppError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

struct StreamContext {
    state: BuildingStreamState,
    company_id: Uuid,
    floor: usize,
    floor_desks: Arc<RwLock<Option<HashSet<Uuid>>>>,
    timing: RefreshTiming,
}

impl StreamContext {
    async fn full_read(&self, scope: &WorkspaceScope) -> Result<BuildingProjection, Ended> {
        self.state
            .workspace
            .building(scope, Some(self.floor), None)
            .await
            .map_err(|error| Ended::Failed(Read::Full, error))
    }

    /// One pass (`plan/building-3d/05` D1.4): which read runs, and what it sends.
    async fn refresh(&self, mirror: &mut Mirror, pass: Pass) -> Result<(Read, Sent), Ended> {
        let planned = match pass.resync || pass.recheck {
            true => Read::Full,
            false => Read::Work,
        };
        let scope = team_scope(&self.state, self.company_id)
            .await
            .map_err(|error| Ended::Failed(planned, error))?
            .ok_or(Ended::Revoked)?;
        if pass.resync {
            let next = self.full_read(&scope).await?;
            *mirror = Mirror::new(&scope, next);
            return Ok((Read::Full, Sent::Floor));
        }
        if !pass.recheck {
            let work = self
                .state
                .workspace
                .building_floor_work(&scope, self.floor, &drawn_desks(&mirror.projection))
                .await
                .map_err(|error| Ended::Failed(Read::Work, error))?;
            if work.access == mirror.access {
                let changed: Vec<OfficeDesk> = mirror
                    .projection
                    .floor
                    .units
                    .iter()
                    .flat_map(|unit| unit.desks.iter())
                    .filter_map(|desk| {
                        let mut patched = desk.clone();
                        work.apply_to(&mut patched);
                        (&patched != desk).then_some(patched)
                    })
                    .collect();
                if changed.is_empty() {
                    return Ok((Read::Work, Sent::Unchanged));
                }
                if changed.len() <= FLOOR_RESYNC_AFTER
                    && changed.iter().all(|desk| desk.work.is_some())
                {
                    mirror.patch(&changed, work.open_work, work.working_agents);
                    let events = desk_events(
                        mirror.projection.floor.index,
                        &changed,
                        work.open_work,
                        work.working_agents,
                    );
                    return Ok((Read::Work, Sent::Desks(events)));
                }
                let next = self.full_read(&scope).await?;
                *mirror = Mirror::new(&scope, next);
                return Ok((Read::Full, Sent::Floor));
            }
        }
        let next = self.full_read(&scope).await?;
        Ok((Read::Full, compare(mirror, &scope, next)))
    }

    fn wake_for(&self, mirror: &Mirror) {
        let mut guard = self
            .floor_desks
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(mirror.woken_by());
    }

    fn record(&self, started: Instant, read: Read, outcome: &str) {
        self.state.monitoring.record_histogram(
            REFRESH_METRIC,
            started.elapsed().as_secs_f64(),
            &[("outcome", outcome), ("read", read.label())],
        );
    }
}

fn floor_sse_event(id: u64, projection: &BuildingProjection) -> Option<Event> {
    let payload = serde_json::to_string(projection).ok()?;
    Some(
        Event::default()
            .id(id.to_string())
            .event(BUILDING_FLOOR_EVENT)
            .data(payload),
    )
}

fn desk_sse_event(id: u64, event: &BuildingDeskEvent) -> Option<Event> {
    let payload = serde_json::to_string(event).ok()?;
    Some(
        Event::default()
            .id(id.to_string())
            .event(BUILDING_DESK_EVENT)
            .data(payload),
    )
}

pub(super) async fn building_events_stream(
    state: BuildingStreamState,
    query: Query<BuildingEventsQuery>,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    open_stream(state, query, BUILDING_REFRESH).await
}

async fn open_stream(
    state: BuildingStreamState,
    Query(query): Query<BuildingEventsQuery>,
    timing: RefreshTiming,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let company_id = query.company_id;
    // Subscribe BEFORE the initial read so no run transition between snapshot and stream start
    // can be lost (`src/adapters/http/AGENTS.md`). Every connect/reconnect immediately emits a
    // `floor` reconciliation frame so events between page render and subscribe are never missed.
    let floor_desks = Arc::new(RwLock::new(None));
    let wakes = building_floor_wake_ups(
        &state.events,
        "building",
        company_id,
        Arc::clone(&floor_desks),
    );
    let scope = team_scope(&state, company_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Company not found".into()))?;
    let ctx = StreamContext {
        state,
        company_id,
        floor: query.floor,
        floor_desks,
        timing,
    };
    let first = ctx
        .state
        .workspace
        .building(&scope, Some(ctx.floor), None)
        .await?;
    let mirror = Mirror::new(&scope, first);
    ctx.wake_for(&mirror);
    Ok(Sse::new(build_event_stream(ctx, wakes, mirror)).keep_alive(KeepAlive::default()))
}

fn build_event_stream<S>(
    ctx: StreamContext,
    wakes: S,
    mut mirror: Mirror,
) -> impl Stream<Item = Result<Event, Infallible>>
where
    S: Stream<Item = Wake> + Send + 'static,
{
    async_stream::stream! {
        let mut wakes = Box::pin(wakes);
        let mut seq: u64 = 1;
        if let Some(event) = floor_sse_event(seq, &mirror.projection) {
            yield Ok(event);
        }
        let mut scheduler = RefreshScheduler::after_read(ctx.timing);
        while let Some(pass) = scheduler.next(&mut wakes).await {
            let started = Instant::now();
            let refreshed = ctx.refresh(&mut mirror, pass).await;
            scheduler.finished();
            let sent = match refreshed {
                Ok((read, sent)) => {
                    ctx.record(started, read, sent.outcome());
                    sent
                }
                Err(Ended::Revoked) => break,
                Err(Ended::Failed(read, err)) => {
                    ctx.record(started, read, "error");
                    tracing::warn!(company_id = %ctx.company_id, floor = ctx.floor, ?err, "Building stream read failed");
                    break;
                }
            };
            ctx.wake_for(&mirror);
            match sent {
                Sent::Unchanged => {}
                Sent::Floor => {
                    seq += 1;
                    if let Some(event) = floor_sse_event(seq, &mirror.projection) {
                        yield Ok(event);
                    }
                }
                Sent::Desks(events) => {
                    for event in &events {
                        seq += 1;
                        if let Some(event) = desk_sse_event(seq, event) {
                            yield Ok(event);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "building_events_tests.rs"]
mod tests;
