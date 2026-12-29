//! Postgres implementation of [`BuildingReads`] (`plan/building-3d/01`).
//!
//! Every floor read uses a fixed number of bounded batch statements — never one per office or per
//! desk — and building-wide counts are aggregated in SQL, one row per floor plus one
//! (`plan/building-3d/05C`). The open-run statements are exported as constants so
//! `dump_run_list_query_shapes` hands `scripts/tests/run-list-query-plan.py` the exact shipped text.
use std::str::FromStr;

use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    application::ports::building::{
        BuildingActiveSeatRow, BuildingDeskSeatRow, BuildingErrandOriginRow, BuildingFloorDetails,
        BuildingOfficeDeskRow, BuildingOfficeLeadRow, BuildingOfficePersonRow,
        BuildingOfficePropsRow, BuildingOpenRunCountRow, BuildingOpenWork, BuildingReads,
        BuildingStructuralCounts, BuildingWorkSnapshot, DepartmentPlacement, DeskPlacement,
        FloorOpenWork, FloorStructuralCount, OFFICES_PER_FLOOR, OpenWorkCount, OpenWorkCounts,
        StructuralCount,
    },
    domain::workflow::CompanyId,
    entities::{
        department::{DepartmentId, DepartmentPrincipal},
        participant::PrincipalKind,
        transport::PrincipalId,
        value_objects::AvatarUrl,
    },
};

/// Open runs per inspectable desk grouped by `(state, waiting_reason)`.
/// Served by `workflow_runs_open_by_channel`.
pub(crate) const BUILDING_OPEN_RUN_COUNTS_SQL: &str = "\
SELECT run.channel_id, run.state, run.waiting_reason, COUNT(*)::bigint AS runs \
FROM workflow_runs AS run \
WHERE run.company_id = $1 \
  AND run.state IN ('queued', 'running', 'waiting') \
  AND run.channel_id = ANY($2) \
GROUP BY run.channel_id, run.state, run.waiting_reason";

/// Distinct `(desk_id, agent_id)` pairs whose workflow version has at least one open run on an
/// inspectable desk. Deduplicates `(channel_id, version_id)` under `workflow_runs_open_by_channel`
/// before joining `workflow_versions` by primary key.
pub(crate) const BUILDING_ACTIVE_SEATS_SQL: &str = "\
WITH active_versions AS ( \
    SELECT DISTINCT run.channel_id, run.version_id \
    FROM workflow_runs AS run \
    WHERE run.company_id = $1 \
      AND run.state IN ('queued', 'running', 'waiting') \
      AND run.channel_id = ANY($2) \
) \
SELECT DISTINCT active_version.channel_id, agent_id \
FROM active_versions AS active_version \
JOIN workflow_versions AS version \
  ON version.company_id = $1 \
 AND version.id = active_version.version_id \
CROSS JOIN LATERAL unnest(version.agent_ids) AS agent_id";

/// Open runs on the open floor's inspectable desks whose parent run lives on another inspectable
/// desk of the same floor (for batch 3 hallway errands).
pub(crate) const BUILDING_ERRAND_ORIGINS_SQL: &str = "\
SELECT DISTINCT run.channel_id, parent.channel_id AS origin_channel_id \
FROM workflow_runs AS run \
JOIN workflow_runs AS parent \
  ON parent.company_id = run.company_id \
 AND parent.id = run.parent_run_id \
WHERE run.company_id = $1 \
  AND run.state IN ('queued', 'running', 'waiting') \
  AND run.channel_id = ANY($2) \
  AND run.parent_run_id IS NOT NULL \
  AND parent.channel_id = ANY($3)";

/// Open runs and working agents per floor and for the building, over the viewer's inspectable
/// desks placed on floors. Runs and agents are two independent aggregates, so a version with several
/// agents never multiplies a run and a version without agents never drops one. Served by
/// `workflow_runs_open_by_channel`.
pub(crate) const BUILDING_OPEN_WORK_BY_FLOOR_SQL: &str = "\
WITH placement AS ( \
    SELECT placed.desk_id, placed.floor \
    FROM unnest($2::uuid[], $3::bigint[]) AS placed(desk_id, floor) \
), open_run AS ( \
    SELECT placement.floor, run.version_id \
    FROM workflow_runs AS run \
    JOIN placement ON placement.desk_id = run.channel_id \
    WHERE run.company_id = $1 \
      AND run.state IN ('queued', 'running', 'waiting') \
      AND run.channel_id = ANY($2) \
), runs AS ( \
    SELECT open_run.floor, GROUPING(open_run.floor) = 1 AS total, COUNT(*)::bigint AS open_runs \
    FROM open_run \
    GROUP BY GROUPING SETS ((open_run.floor), ()) \
), agents AS ( \
    SELECT active.floor, GROUPING(active.floor) = 1 AS total, \
           COUNT(DISTINCT version_agent_id)::bigint AS working_agents \
    FROM (SELECT DISTINCT open_run.floor, open_run.version_id FROM open_run) AS active \
    JOIN workflow_versions AS version \
      ON version.company_id = $1 \
     AND version.id = active.version_id \
    CROSS JOIN LATERAL unnest(version.agent_ids) AS version_agent_id \
    GROUP BY GROUPING SETS ((active.floor), ()) \
) \
SELECT COALESCE(runs.floor, agents.floor) AS floor, COALESCE(runs.total, agents.total) AS total, \
       COALESCE(runs.open_runs, 0)::bigint AS open_runs, \
       COALESCE(agents.working_agents, 0)::bigint AS working_agents \
FROM runs \
FULL JOIN agents \
  ON agents.total = runs.total \
 AND agents.floor IS NOT DISTINCT FROM runs.floor";

/// One definition of an active seat (`plan/building-3d/05C.3`): an agent in the workflow version of
/// an active desk binding's current revision, with its agent principal. The drawn seats and the
/// seat counts both read it, so they cannot disagree. Callers append a desk filter.
macro_rules! active_seat_rows {
    () => {
        "SELECT desk.department_id, desk.id AS desk_id, agent.id AS agent_id, \
                principal.id AS principal_id, agent.name, agent.slug::text AS detail, \
                agent.avatar_url, agent.created_at \
         FROM channels AS desk \
         JOIN workflow_bindings AS binding \
           ON binding.company_id = desk.company_id \
          AND binding.channel_id = desk.id \
          AND binding.active \
          AND binding.thread_id IS NULL \
         JOIN workflow_binding_revisions AS binding_revision \
           ON binding_revision.company_id = binding.company_id \
          AND binding_revision.binding_id = binding.id \
          AND binding_revision.revision = binding.configuration_revision \
         JOIN workflow_versions AS version \
           ON version.company_id = binding_revision.company_id \
          AND version.id = binding_revision.version_id \
         CROSS JOIN LATERAL unnest(version.agent_ids) AS version_agent_id \
         JOIN agents AS agent \
           ON agent.company_id = desk.company_id \
          AND agent.id = version_agent_id \
         JOIN principals AS principal \
           ON principal.company_id = agent.company_id \
          AND principal.agent_id = agent.id \
          AND principal.kind = 'agent' \
          AND NOT principal.selected_users_only \
         WHERE desk.company_id = $1 \
           AND desk.kind = 'desk'"
    };
}

/// Distinct agents and seats per floor and for the building.
const BUILDING_SEAT_COUNTS_SQL: &str = concat!(
    "WITH placement AS ( \
         SELECT placed.department_id, placed.floor \
         FROM unnest($2::uuid[], $3::bigint[]) AS placed(department_id, floor) \
     ), seat AS ( \
         SELECT DISTINCT placement.floor, active.desk_id, active.agent_id \
         FROM (",
    active_seat_rows!(),
    " AND desk.department_id = ANY($2)) AS active \
         JOIN placement ON placement.department_id = active.department_id \
     ) \
     SELECT seat.floor, GROUPING(seat.floor) = 1 AS total, \
            COUNT(DISTINCT seat.agent_id)::bigint AS agents, COUNT(*)::bigint AS seats \
     FROM seat \
     GROUP BY GROUPING SETS ((seat.floor), ())"
);

/// Distinct person members per floor and for the building.
const BUILDING_PEOPLE_COUNTS_SQL: &str = "\
WITH placement AS ( \
    SELECT placed.department_id, placed.floor \
    FROM unnest($2::uuid[], $3::bigint[]) AS placed(department_id, floor) \
) \
SELECT placement.floor, GROUPING(placement.floor) = 1 AS total, \
       COUNT(DISTINCT member.principal_id)::bigint AS people \
FROM department_members AS member \
JOIN principals AS principal \
  ON principal.company_id = member.company_id \
 AND principal.id = member.principal_id \
 AND principal.kind = 'person' \
JOIN placement ON placement.department_id = member.department_id \
WHERE member.company_id = $1 \
  AND member.department_id = ANY($2) \
GROUP BY GROUPING SETS ((placement.floor), ())";

/// The drawn seats of the shown desks: at most `$3` per desk, oldest agent first, with the desk's
/// total distinct seat count.
const BUILDING_FLOOR_SEATS_SQL: &str = concat!(
    "WITH distinct_seats AS ( \
         SELECT DISTINCT active.desk_id, active.agent_id, active.principal_id, active.name, \
                active.detail, active.avatar_url, active.created_at \
         FROM (",
    active_seat_rows!(),
    " AND desk.id = ANY($2)) AS active \
     ), ranked AS ( \
         SELECT desk_id, agent_id, principal_id, name, detail, avatar_url, \
                ROW_NUMBER() OVER (PARTITION BY desk_id ORDER BY created_at, agent_id) AS row_num, \
                COUNT(*) OVER (PARTITION BY desk_id) AS total_seats \
         FROM distinct_seats \
     ) \
     SELECT desk_id, agent_id, principal_id, name, detail, avatar_url, total_seats \
     FROM ranked \
     WHERE row_num <= $3 \
     ORDER BY desk_id, row_num"
);

fn non_negative_count(value: i64) -> AppResult<u64> {
    u64::try_from(value).map_err(|_| AppError::Internal("Building count cannot be negative".into()))
}

fn parse_avatar(raw: Option<String>) -> Option<AvatarUrl> {
    raw.and_then(|url| AvatarUrl::parse(&url).ok().flatten())
}

fn parse_principal_kind(raw: &str) -> AppResult<PrincipalKind> {
    PrincipalKind::from_str(raw).map_err(|error| AppError::Internal(error.to_string()))
}

fn floor_index(value: Option<i64>) -> AppResult<usize> {
    value
        .and_then(|floor| usize::try_from(floor).ok())
        .ok_or_else(|| AppError::Internal("Building floor row carries no floor index".into()))
}

fn floor_array(floors: impl Iterator<Item = usize>) -> AppResult<Vec<i64>> {
    floors
        .map(|floor| {
            i64::try_from(floor)
                .map_err(|_| AppError::Internal("Building floor index is out of range".into()))
        })
        .collect()
}

/// One `GROUPING SETS` row of [`BUILDING_SEAT_COUNTS_SQL`]: a floor's counts, or the building's
/// when `total` (then `floor` is `NULL`).
#[derive(sqlx::FromRow)]
struct SeatCountRow {
    floor: Option<i64>,
    total: bool,
    agents: i64,
    seats: i64,
}

/// One `GROUPING SETS` row of [`BUILDING_PEOPLE_COUNTS_SQL`].
#[derive(sqlx::FromRow)]
struct PeopleCountRow {
    floor: Option<i64>,
    total: bool,
    people: i64,
}

/// One `GROUPING SETS` row of [`BUILDING_OPEN_WORK_BY_FLOOR_SQL`].
#[derive(sqlx::FromRow)]
struct OpenWorkCountRow {
    floor: Option<i64>,
    total: bool,
    open_runs: i64,
    working_agents: i64,
}

#[async_trait]
impl BuildingReads for PostgresPersistence {
    async fn building_structural_totals(
        &self,
        company: CompanyId,
        placements: &[DepartmentPlacement],
    ) -> AppResult<BuildingStructuralCounts> {
        if placements.is_empty() {
            return Ok(BuildingStructuralCounts::default());
        }
        let ids: Vec<Uuid> = placements
            .iter()
            .map(|placement| placement.department_id.as_uuid())
            .collect();
        let floors = floor_array(placements.iter().map(|placement| placement.floor))?;
        let seat_rows: Vec<SeatCountRow> = sqlx::query_as(BUILDING_SEAT_COUNTS_SQL)
            .bind(company.as_uuid())
            .bind(&ids)
            .bind(&floors)
            .fetch_all(&self.pool)
            .await?;
        let people_rows: Vec<PeopleCountRow> = sqlx::query_as(BUILDING_PEOPLE_COUNTS_SQL)
            .bind(company.as_uuid())
            .bind(&ids)
            .bind(&floors)
            .fetch_all(&self.pool)
            .await?;

        let mut counts = BuildingStructuralCounts::default();
        let mut by_floor: std::collections::BTreeMap<usize, StructuralCount> =
            std::collections::BTreeMap::new();
        for row in seat_rows {
            let count = if row.total {
                &mut counts.building
            } else {
                by_floor.entry(floor_index(row.floor)?).or_default()
            };
            count.agents = non_negative_count(row.agents)?;
            count.seats = non_negative_count(row.seats)?;
        }
        for row in people_rows {
            let count = if row.total {
                &mut counts.building
            } else {
                by_floor.entry(floor_index(row.floor)?).or_default()
            };
            count.people = non_negative_count(row.people)?;
        }
        counts.floors = by_floor
            .into_iter()
            .map(|(floor, count)| FloorStructuralCount { floor, count })
            .collect();
        Ok(counts)
    }

    async fn building_floor_details(
        &self,
        company: CompanyId,
        departments: &[DepartmentId],
        desk_limit: usize,
        seat_limit: usize,
        people_limit: usize,
    ) -> AppResult<BuildingFloorDetails> {
        if departments.len() > OFFICES_PER_FLOOR {
            return Err(AppError::Internal(format!(
                "A floor read asked for {} offices; a floor holds at most {OFFICES_PER_FLOOR}",
                departments.len()
            )));
        }
        if departments.is_empty() {
            return Ok(BuildingFloorDetails::default());
        }
        let ids: Vec<Uuid> = departments.iter().map(|id| id.as_uuid()).collect();
        let desks = self.floor_desks(company, &ids, desk_limit).await?;
        let shown_desk_ids: Vec<Uuid> = desks.iter().map(|desk| desk.desk_id).collect();
        let seats = self
            .floor_seats(company, &shown_desk_ids, seat_limit)
            .await?;
        let leads = self.floor_leads(company, &ids).await?;
        let people = self.floor_people(company, &ids, people_limit).await?;
        let props = self.floor_props(company, &ids).await?;
        Ok(BuildingFloorDetails {
            desks,
            seats,
            leads,
            people,
            props,
        })
    }

    async fn building_work_snapshot(
        &self,
        company: CompanyId,
        open_floor_desks: &[Uuid],
        summary_placements: &[DeskPlacement],
    ) -> AppResult<BuildingWorkSnapshot> {
        self.building_work_snapshot_inner(company, open_floor_desks, summary_placements, || async {
        })
        .await
    }
}

impl PostgresPersistence {
    /// Execute the Building work queries inside a single short `REPEATABLE READ READ ONLY`
    /// PostgreSQL transaction so run counts, active seats, errand origins, and floor totals all
    /// observe one committed database snapshot (`plan/improve-3d` Item 7).
    pub(crate) async fn building_work_snapshot_inner<F, Fut>(
        &self,
        company: CompanyId,
        open_floor_desks: &[Uuid],
        summary_placements: &[DeskPlacement],
        between_counts_and_seats: F,
    ) -> AppResult<BuildingWorkSnapshot>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        if open_floor_desks.is_empty() && summary_placements.is_empty() {
            return Ok(BuildingWorkSnapshot::default());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;

        let floor_work = if open_floor_desks.is_empty() {
            BuildingOpenWork::default()
        } else {
            let count_rows: Vec<(Uuid, String, Option<String>, i64)> =
                sqlx::query_as(BUILDING_OPEN_RUN_COUNTS_SQL)
                    .bind(company.as_uuid())
                    .bind(open_floor_desks)
                    .fetch_all(&mut *tx)
                    .await?;
            between_counts_and_seats().await;
            let active_rows: Vec<(Uuid, Uuid)> = sqlx::query_as(BUILDING_ACTIVE_SEATS_SQL)
                .bind(company.as_uuid())
                .bind(open_floor_desks)
                .fetch_all(&mut *tx)
                .await?;
            let origin_rows: Vec<(Uuid, Uuid)> = sqlx::query_as(BUILDING_ERRAND_ORIGINS_SQL)
                .bind(company.as_uuid())
                .bind(open_floor_desks)
                .bind(open_floor_desks)
                .fetch_all(&mut *tx)
                .await?;
            let run_counts = count_rows
                .into_iter()
                .map(|(desk_id, state, waiting_reason, runs)| {
                    Ok(BuildingOpenRunCountRow {
                        desk_id,
                        state,
                        waiting_reason,
                        runs: non_negative_count(runs)?,
                    })
                })
                .collect::<AppResult<Vec<_>>>()?;
            let active_seats = active_rows
                .into_iter()
                .map(|(desk_id, agent_id)| BuildingActiveSeatRow { desk_id, agent_id })
                .collect();
            let errand_origins = origin_rows
                .into_iter()
                .map(|(desk_id, origin_desk_id)| BuildingErrandOriginRow {
                    desk_id,
                    origin_desk_id,
                })
                .collect();
            BuildingOpenWork {
                run_counts,
                active_seats,
                errand_origins,
            }
        };

        let counts = if summary_placements.is_empty() {
            OpenWorkCounts::default()
        } else {
            let desks: Vec<Uuid> = summary_placements
                .iter()
                .map(|placement| placement.desk_id)
                .collect();
            let floors = floor_array(summary_placements.iter().map(|placement| placement.floor))?;
            let rows: Vec<OpenWorkCountRow> = sqlx::query_as(BUILDING_OPEN_WORK_BY_FLOOR_SQL)
                .bind(company.as_uuid())
                .bind(&desks)
                .bind(&floors)
                .fetch_all(&mut *tx)
                .await?;
            let mut counts = OpenWorkCounts::default();
            for row in rows {
                let count = OpenWorkCount {
                    open_runs: non_negative_count(row.open_runs)?,
                    working_agents: non_negative_count(row.working_agents)?,
                };
                if row.total {
                    counts.building = count;
                } else {
                    counts.floors.push(FloorOpenWork {
                        floor: floor_index(row.floor)?,
                        count,
                    });
                }
            }
            counts.floors.sort_by_key(|row| row.floor);
            counts
        };

        tx.commit().await?;
        Ok(BuildingWorkSnapshot { floor_work, counts })
    }
    async fn floor_desks(
        &self,
        company: CompanyId,
        dept_ids: &[Uuid],
        desk_limit: usize,
    ) -> AppResult<Vec<BuildingOfficeDeskRow>> {
        let rows: Vec<(Uuid, Uuid, String, String, i64)> = sqlx::query_as(
            "WITH ranked AS ( \
                 SELECT desk.department_id, desk.id, desk.name, desk_address.slug::text AS slug, \
                        ROW_NUMBER() OVER (PARTITION BY desk.department_id ORDER BY desk.created_at, desk.id) AS row_num, \
                        COUNT(*) OVER (PARTITION BY desk.department_id) AS total_desks \
                 FROM channels AS desk \
                 JOIN addresses AS desk_address \
                   ON desk_address.company_id = desk.company_id \
                  AND desk_address.channel_id = desk.id \
                  AND desk_address.is_primary \
                 WHERE desk.company_id = $1 \
                   AND desk.department_id = ANY($2) \
                   AND desk.kind = 'desk' \
             ) \
             SELECT department_id, id, name, slug, total_desks \
             FROM ranked \
             WHERE row_num <= $3 \
             ORDER BY department_id, row_num",
        )
        .bind(company.as_uuid())
        .bind(dept_ids)
        .bind(i64::try_from(desk_limit).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(department_id, desk_id, name, slug, total_desks)| {
                Ok(BuildingOfficeDeskRow {
                    department_id: DepartmentId::new(department_id),
                    desk_id,
                    name,
                    slug,
                    total_desks: non_negative_count(total_desks)?,
                })
            })
            .collect()
    }

    async fn floor_seats(
        &self,
        company: CompanyId,
        desk_ids: &[Uuid],
        seat_limit: usize,
    ) -> AppResult<Vec<BuildingDeskSeatRow>> {
        #[derive(sqlx::FromRow)]
        struct SeatRow {
            desk_id: Uuid,
            agent_id: Uuid,
            principal_id: Uuid,
            name: String,
            detail: String,
            avatar_url: Option<String>,
            total_seats: i64,
        }
        if desk_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<SeatRow> = sqlx::query_as(BUILDING_FLOOR_SEATS_SQL)
            .bind(company.as_uuid())
            .bind(desk_ids)
            .bind(i64::try_from(seat_limit).unwrap_or(i64::MAX))
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(BuildingDeskSeatRow {
                    desk_id: row.desk_id,
                    agent_id: row.agent_id,
                    principal_id: PrincipalId::new(row.principal_id),
                    name: row.name,
                    detail: row.detail,
                    avatar: parse_avatar(row.avatar_url),
                    total_seats: non_negative_count(row.total_seats)?,
                })
            })
            .collect()
    }

    async fn floor_leads(
        &self,
        company: CompanyId,
        dept_ids: &[Uuid],
    ) -> AppResult<Vec<BuildingOfficeLeadRow>> {
        #[derive(sqlx::FromRow)]
        struct LeadRow {
            department_id: Uuid,
            principal_id: Uuid,
            kind: String,
            name: String,
            detail: String,
            avatar: Option<String>,
            agent_id: Option<Uuid>,
        }
        let rows: Vec<LeadRow> = sqlx::query_as(
            "SELECT holder.department_id, principal.id AS principal_id, principal.kind, \
                    COALESCE(agent.name, account.username::text, principal.display_label) AS name, \
                    COALESCE(agent.slug::text, '') AS detail, \
                    COALESCE(agent.avatar_url, account.avatar_url) AS avatar, \
                    principal.agent_id \
             FROM department_roles AS holder \
             JOIN principals AS principal \
               ON principal.company_id = holder.company_id \
              AND principal.id = holder.principal_id \
             LEFT JOIN agents AS agent \
               ON agent.company_id = principal.company_id \
              AND agent.id = principal.agent_id \
             LEFT JOIN users AS account \
               ON account.id = principal.user_id \
             WHERE holder.company_id = $1 \
               AND NOT principal.selected_users_only \
               AND holder.department_id = ANY($2) \
               AND holder.role = 'lead'",
        )
        .bind(company.as_uuid())
        .bind(dept_ids)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(BuildingOfficeLeadRow {
                    department_id: DepartmentId::new(row.department_id),
                    principal: DepartmentPrincipal {
                        principal_id: PrincipalId::new(row.principal_id),
                        kind: parse_principal_kind(&row.kind)?,
                        name: row.name,
                        detail: row.detail,
                        avatar: parse_avatar(row.avatar),
                    },
                    agent_id: row.agent_id,
                })
            })
            .collect()
    }

    async fn floor_people(
        &self,
        company: CompanyId,
        dept_ids: &[Uuid],
        people_limit: usize,
    ) -> AppResult<Vec<BuildingOfficePersonRow>> {
        let rows: Vec<(Uuid, Uuid, String, Option<String>)> = sqlx::query_as(
            "WITH ranked AS ( \
                 SELECT member.department_id, principal.id, \
                        COALESCE(account.username::text, principal.display_label) AS name, \
                        account.avatar_url AS avatar, \
                        ROW_NUMBER() OVER (PARTITION BY member.department_id ORDER BY member.created_at, principal.id) AS row_num \
                 FROM department_members AS member \
                 JOIN principals AS principal \
                   ON principal.company_id = member.company_id \
                  AND principal.id = member.principal_id \
                  AND principal.kind = 'person' \
                 LEFT JOIN users AS account \
                   ON account.id = principal.user_id \
                 WHERE member.company_id = $1 \
                   AND member.department_id = ANY($2) \
             ) \
             SELECT department_id, id, name, avatar \
             FROM ranked \
             WHERE row_num <= $3 \
             ORDER BY department_id, row_num",
        )
        .bind(company.as_uuid())
        .bind(dept_ids)
        .bind(i64::try_from(people_limit).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(
                |(department_id, principal_id, name, avatar)| BuildingOfficePersonRow {
                    department_id: DepartmentId::new(department_id),
                    principal: DepartmentPrincipal {
                        principal_id: PrincipalId::new(principal_id),
                        kind: PrincipalKind::Person,
                        name,
                        detail: String::new(),
                        avatar: parse_avatar(avatar),
                    },
                },
            )
            .collect())
    }

    async fn floor_props(
        &self,
        company: CompanyId,
        dept_ids: &[Uuid],
    ) -> AppResult<Vec<BuildingOfficePropsRow>> {
        let rows: Vec<(Uuid, bool, bool, bool)> = sqlx::query_as(
            "SELECT department.id, \
                    EXISTS (SELECT 1 FROM knowledge_documents AS document \
                            WHERE document.company_id = department.company_id \
                              AND document.unit_id = department.id) AS has_knowledge, \
                    (EXISTS (SELECT 1 FROM company_mcp_connections AS mcp_connection \
                             WHERE mcp_connection.company_id = department.company_id \
                               AND mcp_connection.unit_id = department.id \
                               AND mcp_connection.deleted_at IS NULL) \
                     OR EXISTS (SELECT 1 FROM workflow_http_connections AS http_connection \
                                WHERE http_connection.company_id = department.company_id \
                                  AND http_connection.unit_id = department.id) \
                     OR EXISTS (SELECT 1 FROM company_model_connections AS model_connection \
                                WHERE model_connection.company_id = department.company_id \
                                  AND model_connection.unit_id = department.id)) AS has_connections, \
                    EXISTS (SELECT 1 FROM skills AS skill \
                            WHERE skill.company_id = department.company_id \
                              AND skill.unit_id = department.id) AS has_skills \
             FROM departments AS department \
             WHERE department.company_id = $1 AND department.id = ANY($2)",
        )
        .bind(company.as_uuid())
        .bind(dept_ids)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(
                |(id, knowledge, connections, skills)| BuildingOfficePropsRow {
                    department_id: DepartmentId::new(id),
                    knowledge,
                    connections,
                    skills,
                },
            )
            .collect())
    }
}
