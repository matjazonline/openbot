//! Read-only eligibility observation for the isolated Meta workflow fixtures.

use super::*;

pub(in crate::adapters::persistence::workflow) struct FixtureLane {
    pub identity: ReviewSessionIdentity,
    pub order: i64,
    pub demand: i16,
    pub pin: FixtureLanePin,
}

#[derive(Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub(in crate::adapters::persistence::workflow) struct FixtureLanePin {
    pub company: Uuid,
    pub run: Uuid,
    pub execution: Uuid,
    pub scope: Uuid,
    pub connection: Uuid,
    pub revision: i64,
    pub credential_revision: i64,
}

pub(in crate::adapters::persistence::workflow) struct FixtureOwner {
    pub job: Uuid,
    pub ordinal: i32,
    pub park: Option<Uuid>,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::adapters::persistence::workflow) enum FixtureAdmission {
    Eligible,
    Waiting,
    Unknown,
}

pub(in crate::adapters::persistence::workflow) struct FixtureAdmissionTrace {
    pub admission: FixtureAdmission,
    pub blockers: Vec<FixtureBlocker>,
}

impl From<FixtureAdmission> for FixtureAdmissionTrace {
    fn from(admission: FixtureAdmission) -> Self {
        Self {
            admission,
            blockers: Vec::new(),
        }
    }
}

pub(in crate::adapters::persistence::workflow) struct FixtureBlocker {
    pub lane: usize,
    pub order: i64,
    pub reserved: Option<i16>,
    pub worker: Option<FixtureBlockedWorker>,
}

pub(in crate::adapters::persistence::workflow) struct FixtureBlockedWorker {
    pub ticket: i64,
    pub pin: FixtureLanePin,
    pub job: Uuid,
    pub ordinal: i32,
    pub park: Option<Uuid>,
    pub demand: i16,
}

#[derive(sqlx::FromRow)]
struct EffectiveWorker {
    ticket: i64,
    company_id: Uuid,
    run_id: Uuid,
    execution_id: Uuid,
    authority_scope_id: Option<Uuid>,
    authority_connection_id: Option<Uuid>,
    authority_revision: Option<i64>,
    authority_credential_revision: Option<i64>,
    order_number: i64,
    joint_order: Option<i64>,
    authority_job_id: Option<Uuid>,
    position_ordinal: Option<i32>,
    position_park: Option<Uuid>,
    authority_size: Option<i16>,
    job_ordinal: Option<i32>,
    job_park: Option<Uuid>,
    ready: bool,
}

impl EffectiveWorker {
    fn blocker(&self, lane: usize, reserved: Option<i16>) -> Option<FixtureBlocker> {
        let worker = FixtureBlockedWorker {
            ticket: self.ticket,
            pin: FixtureLanePin {
                company: self.company_id,
                run: self.run_id,
                execution: self.execution_id,
                scope: self.authority_scope_id?,
                connection: self.authority_connection_id?,
                revision: self.authority_revision?,
                credential_revision: self.authority_credential_revision?,
            },
            job: self.authority_job_id?,
            ordinal: self.job_ordinal?,
            park: self.job_park,
            demand: self.authority_size?,
        };
        Some(FixtureBlocker {
            lane,
            order: self.order_number,
            reserved,
            worker: Some(worker),
        })
    }
}

// Project the existing requeue before the deletion pass. `kept` holds the
// effective rows for the watched keys. A different key participates only
// through the indexed companion lookup of a candidate already in `kept`.
const EFFECTIVE_WORKERS: &str = "WITH keys AS MATERIALIZED (
    SELECT * FROM unnest($1::text[],$2::bytea[]) AS lane(endpoint,credential)
), present AS MATERIALIZED (
    SELECT ROW(q.*)::workflow_mcp_review_tickets AS raw, q.*, (q.turn_expires_at<=$3 AND
        CASE WHEN q.joint_order IS NULL AND q.authority_size=1
          THEN workflow_mcp_local_guard_ready(ROW(q.*)::workflow_mcp_review_tickets,$3)
          ELSE EXISTS(SELECT FROM background_tasks j WHERE
            (j.company_id,j.id,j.workflow_execution_id)=
              (q.company_id,q.authority_job_id,q.execution_id) AND j.status='pending') END
        ) IS TRUE AS requeued
      FROM keys k CROSS JOIN LATERAL (
        SELECT t.* FROM workflow_mcp_review_tickets t
        WHERE (t.endpoint,t.credential)=(k.endpoint,k.credential)
        ORDER BY coalesce(t.joint_order,t.ticket) LIMIT 65
      ) q
), normalized AS MATERIALIZED (
    SELECT p.*, CASE WHEN p.requeued THEN NULL ELSE p.turn_id END AS effective_turn
    FROM present p
    WHERE p.deadline>$3 AND (p.requeued OR p.turn_expires_at IS NULL OR p.turn_expires_at>$3)
      AND CASE WHEN p.joint_order IS NULL AND p.authority_size=1 THEN
        (p.turn_id IS NOT NULL AND NOT p.requeued) OR workflow_mcp_local_guard_ready(p.raw,$3)
      ELSE EXISTS(SELECT FROM workflow_runs r WHERE (r.company_id,r.id)=(p.company_id,p.run_id)
                  AND r.state IN ('queued','running'))
        AND (p.authority_job_id IS NULL OR EXISTS(
          SELECT FROM background_tasks j
          JOIN workflow_runs r ON (r.company_id,r.id)=(p.company_id,p.run_id)
          JOIN company_mcp_connections c ON (c.company_id,c.id)=(p.company_id,p.authority_connection_id)
          WHERE (j.company_id,j.id,j.workflow_execution_id)=(p.company_id,p.authority_job_id,p.execution_id)
            AND (j.status='pending' OR (j.status='processing' AND j.execution_generation=p.turn_id
                       AND NOT p.requeued AND j.lock_expires_at>$3))
            AND r.meta_financial_scope=p.authority_scope_id
            AND (p.joint_order IS NULL OR j.status='processing' OR
                 (j.attempt_ordinal=p.position_ordinal AND j.meta_financial_park_attempt IS NOT DISTINCT FROM p.position_park))
            AND (c.revision,c.credential_revision,c.endpoint_url)=(p.authority_revision,p.authority_credential_revision,p.endpoint)
            AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer')) END
), bounded AS (
    SELECT NOT EXISTS(SELECT FROM present GROUP BY endpoint,credential HAVING count(*)>64) AS ok
)
SELECT q.ticket,q.company_id,q.run_id,q.execution_id,q.authority_scope_id,q.authority_connection_id,
       q.authority_revision,q.authority_credential_revision,coalesce(q.joint_order,q.ticket) AS order_number,
       q.joint_order,q.authority_job_id,q.position_ordinal,q.position_park,q.authority_size,
       job.attempt_ordinal AS job_ordinal,job.meta_financial_park_attempt AS job_park,
       (SELECT ok FROM bounded) AND
       CASE WHEN q.joint_order IS NULL AND q.authority_size=1
         THEN workflow_mcp_local_guard_ready(q.raw,$3)
         ELSE q.authority_job_id IS NULL OR EXISTS(SELECT FROM background_tasks j
           WHERE (j.company_id,j.id,j.workflow_execution_id)=(q.company_id,q.authority_job_id,q.execution_id)
             AND j.status='pending' AND j.run_at<=$3 AND j.retry_count<j.max_retries
             AND (q.joint_order IS NULL OR (j.attempt_ordinal=q.position_ordinal
                    AND j.meta_financial_park_attempt IS NOT DISTINCT FROM q.position_park))) END
       AND (q.joint_order IS NULL OR coalesce(workflow_mcp_publication_restart_phase(
                       q.company_id,q.run_id,q.execution_id,q.authority_job_id,
                       q.authority_scope_id,q.position_ordinal,q.position_park,$3),'fresh')='fresh')
       AND (q.joint_order IS NULL OR 2=(SELECT count(*) FROM workflow_mcp_review_tickets p
           JOIN workflow_mcp_review_limits b USING(endpoint,credential)
           JOIN company_mcp_connections c ON (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)
               =(p.company_id,p.authority_connection_id,p.authority_revision,p.authority_credential_revision,p.endpoint)
           WHERE p.joint_order=q.joint_order AND p.deadline>$3
             AND ((EXISTS(SELECT FROM keys k WHERE (k.endpoint,k.credential)=(p.endpoint,p.credential))
                  AND EXISTS(SELECT FROM normalized n WHERE n.ticket=p.ticket AND n.effective_turn IS NULL))
                  OR (NOT EXISTS(SELECT FROM keys k WHERE (k.endpoint,k.credential)=(p.endpoint,p.credential))
                      AND p.turn_id IS NULL))
             AND (p.company_id,p.run_id,p.execution_id,p.authority_job_id,p.authority_scope_id,p.position_ordinal)
                  =(q.company_id,q.run_id,q.execution_id,q.authority_job_id,q.authority_scope_id,q.position_ordinal)
             AND p.position_park IS NOT DISTINCT FROM q.position_park
             AND coalesce(workflow_mcp_publication_restart_phase(
                       p.company_id,p.run_id,p.execution_id,p.authority_job_id,
                       p.authority_scope_id,p.position_ordinal,p.position_park,$3),'fresh')='fresh'
             AND c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer'
             AND (b.retry_after IS NULL OR b.retry_after<=$3))) AS ready
FROM normalized q
LEFT JOIN background_tasks job ON (job.company_id,job.id,job.workflow_execution_id)=
  (q.company_id,q.authority_job_id,q.execution_id)
WHERE (q.endpoint,q.credential)=($4,$5) AND q.effective_turn IS NULL
ORDER BY order_number LIMIT 65";

const EFFECTIVE_RETURNS: &str = "SELECT until FROM (
    SELECT retain_until AS until FROM workflow_mcp_review_debits
      WHERE (endpoint,credential)=($1,$2) AND retain_until>$3
    UNION ALL
    SELECT q.turn_expires_at FROM workflow_mcp_review_tickets q
      CROSS JOIN LATERAL generate_series(1,q.authority_size-q.authority_used) slot
      WHERE (q.endpoint,q.credential)=($1,$2) AND q.turn_expires_at>$3
        AND (q.joint_order IS NULL AND q.authority_size=1 OR EXISTS(
          SELECT FROM background_tasks j
          JOIN workflow_runs r ON (r.company_id,r.id)=(q.company_id,q.run_id)
          JOIN company_mcp_connections c ON (c.company_id,c.id)=(q.company_id,q.authority_connection_id)
          WHERE (j.company_id,j.id,j.workflow_execution_id)=(q.company_id,q.authority_job_id,q.execution_id)
            AND r.state IN ('queued','running') AND r.meta_financial_scope=q.authority_scope_id
            AND (j.status='pending' OR (j.status='processing' AND j.execution_generation=q.turn_id
                    AND j.lock_expires_at>$3))
            AND (q.joint_order IS NULL OR j.status='processing' OR
                    (j.attempt_ordinal=q.position_ordinal AND j.meta_financial_park_attempt IS NOT DISTINCT FROM q.position_park))
            AND (c.revision,c.credential_revision,c.endpoint_url)=(q.authority_revision,q.authority_credential_revision,q.endpoint)
            AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer'))
    UNION ALL
    SELECT r.turn_expires_at FROM workflow_mcp_protected_request_uses u
      JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(u.company_id,u.request_id)
      WHERE (u.endpoint,u.credential)=($1,$2) AND u.charged_debit IS NULL AND r.turn_expires_at>$3 AND r.deadline>$3
) occupied ORDER BY until LIMIT 11";

/// The live check deliberately uses the same scoped database predicate as
/// `ready_head`. The SELECT does not resurrect a revoked unheld joint pair.
async fn worker_live(db: &mut PgConnection, worker: &EffectiveWorker) -> AppResult<bool> {
    if let Some(scope) = worker.authority_scope_id {
        super::super::super::meta_financial::local_live_read(
            db,
            CompanyId::new(worker.company_id),
            scope,
        )
        .await
    } else {
        Ok(true)
    }
}

pub(in crate::adapters::persistence::workflow) async fn fixture_admission_on(
    db: &mut PgConnection,
    lanes: &[FixtureLane],
    owner: &FixtureOwner,
    now: DateTime<Utc>,
) -> AppResult<FixtureAdmission> {
    Ok(fixture_admission_trace_on(db, lanes, owner, now)
        .await?
        .admission)
}

pub(in crate::adapters::persistence::workflow) async fn fixture_admission_trace_on(
    db: &mut PgConnection,
    lanes: &[FixtureLane],
    owner: &FixtureOwner,
    now: DateTime<Utc>,
) -> AppResult<FixtureAdmissionTrace> {
    if !(1..=2).contains(&lanes.len()) {
        return Ok(FixtureAdmission::Unknown.into());
    }
    let endpoints: Vec<_> = lanes
        .iter()
        .map(|lane| lane.identity.endpoint.as_str())
        .collect();
    let credentials: Vec<_> = lanes
        .iter()
        .map(|lane| lane.identity.credential.to_vec())
        .collect();
    let paired = lanes.len() == 2;
    let mut owns_priority = paired;
    let mut owns_heads = true;
    let mut fits = true;
    let mut heads = Vec::new();
    let mut shadows = Vec::new();
    for (index, lane) in lanes.iter().enumerate() {
        let identity = &lane.identity;
        let joint_priority = joint::priority_on(db, identity, now).await?;
        let priority = joint_priority
            .into_iter()
            .chain(request::priority_on(db, identity, now).await?)
            .min_by_key(|priority| priority.order);
        let current_priority = priority.is_some_and(|priority| priority.order == lane.order);
        owns_priority &= current_priority;
        let except = priority
            .filter(|priority| !paired || priority.order != lane.order)
            .map(|priority| priority.order);
        let request_head = request::ready_order_at(db, identity, except, now).await?;
        let workers: Vec<EffectiveWorker> = sqlx::query_as(EFFECTIVE_WORKERS)
            .bind(&endpoints)
            .bind(&credentials)
            .bind(now)
            .bind(identity.endpoint.as_str())
            .bind(identity.credential.as_slice())
            .fetch_all(&mut *db)
            .await?;
        let own = workers.iter().find(|row| {
            row.order_number == lane.order
                && (row.company_id, row.run_id, row.execution_id)
                    == (lane.pin.company, lane.pin.run, lane.pin.execution)
                && row.authority_scope_id == Some(lane.pin.scope)
                && row.authority_connection_id == Some(lane.pin.connection)
                && row.authority_revision == Some(lane.pin.revision)
                && row.authority_credential_revision == Some(lane.pin.credential_revision)
                && row.authority_job_id == Some(owner.job)
                && row.authority_size == Some(lane.demand)
                && row.joint_order.is_some() == paired
                && (row.position_ordinal == Some(owner.ordinal) && row.position_park == owner.park
                    || !paired && lane.demand > 1 && row.position_ordinal.is_none())
        });
        let Some(own) = own else {
            return Ok(FixtureAdmission::Unknown.into());
        };
        if workers.len() > MAX_WAITERS as usize || !own.ready || !worker_live(db, own).await? {
            return Ok(FixtureAdmission::Unknown.into());
        }
        let mut head = request_head;
        let mut worker_head = None;
        for candidate in &workers {
            if !candidate.ready || (except.is_some() && candidate.joint_order == except) {
                continue;
            }
            if head.is_some_and(|head| head < candidate.order_number) {
                break;
            }
            if worker_live(db, candidate).await? {
                head = Some(candidate.order_number);
                worker_head = Some(candidate);
                break;
            }
        }
        owns_heads &= head == Some(lane.order);
        if let Some(order) = head.filter(|order| *order < lane.order) {
            heads.extend(match worker_head {
                Some(worker) => worker.blocker(index, None),
                None => Some(FixtureBlocker {
                    lane: index,
                    order,
                    reserved: None,
                    worker: None,
                }),
            });
        }
        let returns: Vec<DateTime<Utc>> = sqlx::query_scalar(EFFECTIVE_RETURNS)
            .bind(identity.endpoint.as_str())
            .bind(identity.credential.as_slice())
            .bind(now)
            .fetch_all(&mut *db)
            .await?;
        if returns.len() > MAX_SESSIONS as usize {
            return Ok(FixtureAdmission::Unknown.into());
        }
        let throttle = sqlx::query_scalar(
            "SELECT retry_after FROM workflow_mcp_review_limits WHERE (endpoint,credential)=($1,$2)",
        )
        .bind(identity.endpoint.as_str())
        .bind(identity.credential.as_slice())
        .fetch_optional(&mut *db)
        .await?
        .flatten();
        let bucket = Bucket {
            returns,
            throttle,
            priority,
        };
        let bucket = if paired {
            bucket.for_owner(lane.order)
        } else {
            bucket
        };
        let size = i64::from(lane.demand);
        fits &= bucket.available(now, size);
        if let Some(shadow) = bucket.priority
            && shadow.order < lane.order
            && bucket.returns.len() as i64 + bucket.with_priority(size) > MAX_SESSIONS
        {
            let reserved = Some(shadow.demand);
            if joint_priority.is_some_and(|joint| joint.order == shadow.order) {
                for worker in &workers {
                    if worker.order_number == shadow.order
                        && worker.ready
                        && worker_live(db, worker).await?
                    {
                        shadows.extend(worker.blocker(index, reserved));
                        break;
                    }
                }
            } else {
                shadows.push(FixtureBlocker {
                    lane: index,
                    order: shadow.order,
                    reserved,
                    worker: None,
                });
            }
        }
    }
    if fits && (owns_priority || owns_heads) {
        Ok(FixtureAdmission::Eligible.into())
    } else {
        if !owns_priority {
            shadows.extend(heads);
        }
        Ok(FixtureAdmissionTrace {
            admission: FixtureAdmission::Waiting,
            blockers: shadows,
        })
    }
}

#[derive(Clone, sqlx::FromRow)]
pub(in crate::adapters::persistence::workflow) struct FixtureRequestUse {
    pub company: Uuid,
    pub request: Uuid,
    pub queue_order: i64,
    pub position: i16,
    pub scope: Uuid,
    pub connection: Uuid,
    pub revision: i64,
    pub credential_revision: i64,
    pub generation: Option<Uuid>,
    pub held_until: Option<DateTime<Utc>>,
    pub observed_at: DateTime<Utc>,
}

pub(in crate::adapters::persistence::workflow) async fn fixture_request_uses_on(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    earlier: i64,
    now: DateTime<Utc>,
) -> AppResult<Vec<FixtureRequestUse>> {
    let rows: Vec<FixtureRequestUse> = sqlx::query_as(
        "WITH owners AS MATERIALIZED (
            SELECT r.company_id,r.id,r.queue_order,r.generation,r.turn_expires_at,k.demand
            FROM workflow_mcp_protected_request_keys k
            JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(k.company_id,k.request_id)
            WHERE (k.endpoint,k.credential)=($1,$2) AND r.deadline>$4 AND
              (r.turn_expires_at>$4 OR (r.generation IS NULL AND r.queue_order<$3))
            ORDER BY r.queue_order LIMIT 65
         )
         SELECT r.company_id AS company,r.id AS request,r.queue_order,u.position,
                u.scope_id AS scope,u.connection_id AS connection,u.connection_revision AS revision,
                u.credential_revision,r.generation,r.turn_expires_at AS held_until,$4 AS observed_at
         FROM owners r JOIN workflow_mcp_protected_request_uses u
           ON (u.company_id,u.request_id)=(r.company_id,r.id)
         WHERE (u.endpoint,u.credential)=($1,$2) AND u.charged_debit IS NULL
           AND (SELECT count(*) FROM owners)<=64
         ORDER BY r.queue_order, u.position LIMIT 641",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice()).bind(earlier).bind(now)
        .fetch_all(&mut *db).await?;
    if rows.len() > (MAX_WAITERS * MAX_SESSIONS) as usize {
        return Err(invalid());
    }
    let mut verified = Vec::new();
    let mut checked = None;
    for row in rows {
        // Already granted holds count as real occupancy whether or not the
        // request is still permitted to consume them. Only an exact, pinned
        // current request can earn later attribution as a queued predecessor.
        if checked.is_none_or(|(owner, _)| owner != row.request) {
            checked = Some((
                row.request,
                row.generation.is_some()
                    || request::live_request(db, row.company, row.request, now).await?,
            ));
        }
        if checked.is_some_and(|(_, live)| live) {
            verified.push(row);
        }
    }
    Ok(verified)
}
