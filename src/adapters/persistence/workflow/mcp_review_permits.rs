use super::*;
use crate::application::{
    use_cases::mcp::ReviewDiscoveryPin,
    workflow::{
        lease::WorkflowFence,
        mcp::{ReviewSessionAdmission, ReviewSessionIdentity},
    },
};
use chrono::{DateTime, TimeDelta, Utc};

#[path = "mcp_review_authority.rs"]
pub(in crate::adapters::persistence) mod authority;
#[path = "mcp_review_joint.rs"]
pub(in crate::adapters::persistence) mod joint;
#[path = "mcp_review_request.rs"]
pub(in crate::adapters::persistence) mod request;

const MAX_SESSIONS: i64 = 10;
const MAX_WAITERS: i64 = 64;

#[cfg(test)]
pub(in crate::adapters::persistence::workflow) fn fixture_lane_capacity() -> i64 {
    MAX_SESSIONS
}

async fn live_fence(
    tx: &mut PgConnection,
    fence: WorkflowFence,
) -> AppResult<Option<(DateTime<Utc>, DateTime<Utc>)>> {
    sqlx::query_as(
        "SELECT clock_timestamp(),r.deadline
         FROM background_tasks j JOIN workflow_runs r ON (r.company_id,r.id)=($1,$2)
         JOIN workflow_executions e ON (e.company_id,e.run_id,e.id)=(r.company_id,r.id,j.workflow_execution_id)
         WHERE (j.company_id,j.id,j.workflow_execution_id)=($1,$3,$4)
           AND (j.worker_id,j.execution_generation,j.attempt_ordinal)=($5,$6,$7)
           AND j.status='processing' AND j.lock_expires_at>clock_timestamp()
           AND r.state IN ('queued','running') AND r.deadline>clock_timestamp()",
    )
    .bind(fence.scope.company.as_uuid()).bind(fence.scope.run.as_uuid())
    .bind(fence.scope.job.0).bind(fence.scope.execution.as_uuid())
    .bind(fence.worker.0).bind(fence.generation.0).bind(fence.attempt.0)
    .fetch_optional(tx).await.map_err(Into::into)
}

pub(super) async fn reserve(
    persistence: &PostgresPersistence,
    fence: WorkflowFence,
    identity: &ReviewSessionIdentity,
) -> AppResult<ReviewSessionAdmission> {
    let endpoint = identity.endpoint.as_str();
    let key = identity.credential.as_slice();
    joint::release_stale(persistence, identity).await?;
    let mut tx = super::super::http::begin_http(persistence).await?;
    live_fence(&mut tx, fence).await?.ok_or_else(missing)?;
    let bucket = lock_bucket(&mut tx, identity).await?;
    let (now, deadline) = live_fence(&mut tx, fence).await?.ok_or_else(missing)?;
    let wake = bucket.wake(now)?;
    let room = request::waiter_count(&mut tx, identity).await? < MAX_WAITERS;
    sqlx::query(
        "INSERT INTO workflow_mcp_review_tickets(endpoint,credential,company_id,run_id,execution_id,deadline)
         SELECT $1,$2,$3,$4,$5,$6 WHERE $7
         ON CONFLICT DO NOTHING",
    ).bind(endpoint).bind(key).bind(fence.scope.company.as_uuid()).bind(fence.scope.run.as_uuid())
        .bind(fence.scope.execution.as_uuid()).bind(deadline).bind(room).execute(&mut *tx).await?;
    let head = ready_head(
        &mut tx,
        identity,
        bucket.priority.map(|priority| priority.order),
    )
    .await?;
    let current = (
        fence.scope.company.as_uuid(),
        fence.scope.run.as_uuid(),
        fence.scope.execution.as_uuid(),
    );
    let owns_authority_ticket: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_mcp_review_tickets
         WHERE (endpoint,credential,company_id,run_id,execution_id)=($1,$2,$3,$4,$5)
           AND authority_scope_id IS NOT NULL)",
    )
    .bind(endpoint)
    .bind(key)
    .bind(current.0)
    .bind(current.1)
    .bind(current.2)
    .fetch_one(&mut *tx)
    .await?;
    if !head.is_some_and(|head| head.is_worker(current))
        || owns_authority_ticket
        || !bucket.available(now, 1)
    {
        tx.commit().await?;
        return Ok(ReviewSessionAdmission::Deferred(wake));
    }
    // Repeat the job check after waiting on the bucket. A consumed attempt owns no debit.
    let (now, deadline) = live_fence(&mut tx, fence).await?.ok_or_else(missing)?;
    let expires = deadline.min(now + TimeDelta::seconds(40));
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_mcp_review_debits(endpoint,credential,id,job_id,execution_generation,expires_at,retain_until)
         VALUES($1,$2,$3,$4,$5,$6,$6+interval '60 seconds')",
    )
    .bind(endpoint)
    .bind(key)
    .bind(id)
    .bind(fence.scope.job.0)
    .bind(fence.generation.0)
    .bind(expires)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM workflow_mcp_review_tickets WHERE (endpoint,credential,company_id,run_id,execution_id)=($1,$2,$3,$4,$5)")
        .bind(endpoint).bind(key).bind(current.0).bind(current.1).bind(current.2).execute(&mut *tx).await?;
    tx.commit().await?;
    #[cfg(test)]
    super::super::meta_r49_observation::worker_data(identity, fence, id, expires);
    Ok(ReviewSessionAdmission::Granted { id, expires })
}

#[derive(Clone, Copy)]
struct Priority {
    order: i64,
    demand: i16,
    retry_at: Option<DateTime<Utc>>,
}

#[cfg(test)]
#[path = "mcp_review_observation.rs"]
mod observation;
#[cfg(test)]
pub(in crate::adapters::persistence::workflow) use observation::{
    FixtureAdmission, FixtureAdmissionTrace, FixtureLane, FixtureLanePin, FixtureOwner,
    FixtureRequestUse, fixture_admission_on, fixture_admission_trace_on, fixture_request_uses_on,
};

enum QueueHead {
    Worker {
        owner: (Uuid, Uuid, Uuid),
        order: i64,
    },
    Protected(i64),
}

impl QueueHead {
    fn order(&self) -> i64 {
        match self {
            Self::Worker { order, .. } | Self::Protected(order) => *order,
        }
    }

    fn is_worker(&self, scope: (Uuid, Uuid, Uuid)) -> bool {
        matches!(self, Self::Worker { owner, .. } if *owner == scope)
    }
}

#[derive(sqlx::FromRow)]
struct WorkerCandidate {
    company_id: Uuid,
    run_id: Uuid,
    execution_id: Uuid,
    authority_scope_id: Option<Uuid>,
    order_number: i64,
}

struct Bucket {
    returns: Vec<DateTime<Utc>>,
    throttle: Option<DateTime<Utc>>,
    priority: Option<Priority>,
}

// A protected ticket is enqueued only when the job is due. A subsequent local
// quota wake delays that job's next poll without letting later aliases pass it.
// The engine's run_at remains the gate for independently scheduled work.
async fn ready_head(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    except: Option<i64>,
) -> AppResult<Option<QueueHead>> {
    let protected = request::ready_order(db, identity, except).await?;
    let candidates: Vec<WorkerCandidate> = sqlx::query_as(
        "WITH snapshot AS MATERIALIZED (SELECT clock_timestamp() AS now)
         SELECT q.company_id,q.run_id,q.execution_id,q.authority_scope_id,
                coalesce(q.joint_order,q.ticket) AS order_number
         FROM workflow_mcp_review_tickets q CROSS JOIN snapshot
         WHERE (q.endpoint,q.credential)=($1,$2) AND q.turn_id IS NULL
           AND CASE WHEN q.joint_order IS NULL AND q.authority_size=1
                 THEN workflow_mcp_local_guard_ready(q,snapshot.now)
                 ELSE q.authority_job_id IS NULL OR EXISTS (SELECT FROM background_tasks j
                   WHERE (j.company_id,j.id,j.workflow_execution_id)=(q.company_id,q.authority_job_id,q.execution_id)
                     AND j.status='pending' AND j.run_at<=snapshot.now AND j.retry_count<j.max_retries
                     AND (q.joint_order IS NULL OR (j.attempt_ordinal=q.position_ordinal
                            AND j.meta_financial_park_attempt IS NOT DISTINCT FROM q.position_park))) END
           AND ($3::bigint IS NULL OR q.joint_order IS DISTINCT FROM $3)
           AND (q.joint_order IS NULL OR coalesce(workflow_mcp_publication_restart_phase(
                       q.company_id,q.run_id,q.execution_id,q.authority_job_id,
                       q.authority_scope_id,q.position_ordinal,q.position_park,snapshot.now),'fresh')='fresh')
           AND (q.joint_order IS NULL OR 2=(SELECT count(*) FROM workflow_mcp_review_tickets p
               JOIN workflow_mcp_review_limits b USING(endpoint,credential)
               JOIN company_mcp_connections c ON (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)
                   =(p.company_id,p.authority_connection_id,p.authority_revision,p.authority_credential_revision,p.endpoint)
               WHERE p.joint_order=q.joint_order AND p.turn_id IS NULL AND p.deadline>snapshot.now
                 AND (p.company_id,p.run_id,p.execution_id,p.authority_job_id,p.authority_scope_id,p.position_ordinal)
                     =(q.company_id,q.run_id,q.execution_id,q.authority_job_id,q.authority_scope_id,q.position_ordinal)
                 AND p.position_park IS NOT DISTINCT FROM q.position_park
                 AND coalesce(workflow_mcp_publication_restart_phase(
                       p.company_id,p.run_id,p.execution_id,p.authority_job_id,
                       p.authority_scope_id,p.position_ordinal,p.position_park,snapshot.now),'fresh')='fresh'
                 AND c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer'
                 AND (b.retry_after IS NULL OR b.retry_after<=snapshot.now)))
         ORDER BY coalesce(q.joint_order,q.ticket) LIMIT $4",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice()).bind(except)
       .bind(MAX_WAITERS).fetch_all(&mut *db).await?;
    for candidate in candidates {
        if protected.is_some_and(|order| order < candidate.order_number) {
            break;
        }
        if let Some(scope) = candidate.authority_scope_id
            && !super::super::meta_financial::local_live_read(
                &mut *db,
                CompanyId::new(candidate.company_id),
                scope,
            )
            .await?
        {
            continue;
        }
        return Ok(Some(QueueHead::Worker {
            owner: (
                candidate.company_id,
                candidate.run_id,
                candidate.execution_id,
            ),
            order: candidate.order_number,
        }));
    }
    Ok(protected.map(QueueHead::Protected))
}

#[cfg(test)]
pub(in crate::adapters::persistence::workflow) struct FixtureWorkerQueue {
    pub head: Option<i64>,
    pub priority: Option<(i64, i16)>,
    pub returns: Vec<DateTime<Utc>>,
}

/// A read-only view of the same head and reservations used by the worker.
#[cfg(test)]
pub(in crate::adapters::persistence::workflow) async fn fixture_worker_queue_on(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    now: DateTime<Utc>,
) -> AppResult<FixtureWorkerQueue> {
    let worker = joint::priority_on(db, identity, now).await?;
    let interactive = request::priority_on(db, identity, now).await?;
    let priority = worker
        .into_iter()
        .chain(interactive)
        .min_by_key(|priority| priority.order);
    let head = ready_head(db, identity, priority.map(|priority| priority.order))
        .await?
        .map(|head| head.order());
    let returns = sqlx::query_scalar(
        "SELECT until FROM (
             SELECT retain_until AS until FROM workflow_mcp_review_debits
             WHERE (endpoint,credential)=($1,$2) AND retain_until>$3
             UNION ALL
             SELECT q.turn_expires_at FROM workflow_mcp_review_tickets q
             CROSS JOIN LATERAL generate_series(1,q.authority_size-q.authority_used) slot
             WHERE (q.endpoint,q.credential)=($1,$2) AND q.turn_expires_at>$3
             UNION ALL
             SELECT r.turn_expires_at FROM workflow_mcp_protected_request_uses u
             JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(u.company_id,u.request_id)
             WHERE (u.endpoint,u.credential)=($1,$2) AND u.charged_debit IS NULL
               AND r.turn_expires_at>$3
         ) live ORDER BY until LIMIT $4",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .bind(now)
    .bind(MAX_SESSIONS + 1)
    .fetch_all(db)
    .await?;
    if returns.len() as i64 > MAX_SESSIONS {
        return Err(invalid());
    }
    Ok(FixtureWorkerQueue {
        head,
        priority: priority.map(|priority| (priority.order, priority.demand)),
        returns,
    })
}

impl Bucket {
    fn wake(&self, now: DateTime<Utc>) -> AppResult<DateTime<Utc>> {
        self.wake_for(now, 1)
    }

    fn wake_for(&self, now: DateTime<Utc>, size: i64) -> AppResult<DateTime<Utc>> {
        let mut wake = now + TimeDelta::seconds(1);
        let deficit = self.returns.len() as i64 + self.with_priority(size) - MAX_SESSIONS;
        if deficit > 0 {
            if let Some(release) = self.returns.get((deficit - 1) as usize) {
                wake = wake.max(*release);
            } else if let Some(priority) = self.priority {
                // A whole request can protect all ten units. The next useful
                // poll is when that owner wakes, not a nonexistent return.
                wake = wake.max(priority.retry_at.unwrap_or(now));
            } else {
                return Err(invalid());
            }
        }
        Ok(wake.max(self.throttle.unwrap_or(now)))
    }

    fn available(&self, now: DateTime<Utc>, size: i64) -> bool {
        self.returns.len() as i64 + self.with_priority(size) <= MAX_SESSIONS
            && self.throttle.is_none_or(|until| until <= now)
    }

    fn with_priority(&self, size: i64) -> i64 {
        size + self
            .priority
            .map_or(0, |priority| i64::from(priority.demand))
    }

    fn for_owner(mut self, order: i64) -> Self {
        if self
            .priority
            .is_some_and(|priority| priority.order == order)
        {
            self.priority = None;
        }
        self
    }
}

async fn lock_bucket(tx: &mut PgConnection, identity: &ReviewSessionIdentity) -> AppResult<Bucket> {
    let endpoint = identity.endpoint.as_str();
    let key = identity.credential.as_slice();
    sqlx::query("INSERT INTO workflow_mcp_review_limits(endpoint,credential) VALUES($1,$2) ON CONFLICT DO NOTHING")
        .bind(endpoint).bind(key).execute(&mut *tx).await?;
    let throttle: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT retry_after FROM workflow_mcp_review_limits WHERE (endpoint,credential)=($1,$2) FOR UPDATE",
    ).bind(endpoint).bind(key).fetch_one(&mut *tx).await?;
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM workflow_mcp_review_debits WHERE (endpoint,credential)=($1,$2) AND retain_until<=$3")
        .bind(endpoint).bind(key).bind(now).execute(&mut *tx).await?;
    sqlx::query(
        "UPDATE workflow_mcp_review_tickets q SET turn_id=NULL,turn_expires_at=NULL,authority_used=0
         WHERE (q.endpoint,q.credential)=($1,$2) AND q.turn_expires_at<=$3
           AND CASE WHEN q.joint_order IS NULL AND q.authority_size=1
                 THEN workflow_mcp_local_guard_ready(q,$3)
                 ELSE EXISTS(SELECT FROM background_tasks j WHERE (j.company_id,j.id,j.workflow_execution_id)=
                      (q.company_id,q.authority_job_id,q.execution_id) AND j.status='pending') END",
    ).bind(endpoint).bind(key).bind(now).execute(&mut *tx).await?;
    sqlx::query(
        "DELETE FROM workflow_mcp_review_tickets q WHERE (q.endpoint,q.credential)=($1,$2)
          AND (q.deadline<=$3 OR q.turn_expires_at<=$3
             OR CASE WHEN q.joint_order IS NULL AND q.authority_size=1 THEN
                 q.turn_id IS NULL AND NOT workflow_mcp_local_guard_ready(q,$3)
                ELSE NOT EXISTS(SELECT FROM workflow_runs r
                     WHERE (r.company_id,r.id)=(q.company_id,q.run_id) AND r.state IN ('queued','running'))
                 OR (q.authority_job_id IS NOT NULL AND NOT EXISTS (
                     SELECT FROM background_tasks j
                     JOIN workflow_runs r ON (r.company_id,r.id)=(q.company_id,q.run_id)
                     JOIN company_mcp_connections c ON (c.company_id,c.id)=(q.company_id,q.authority_connection_id)
                     WHERE (j.company_id,j.id,j.workflow_execution_id)=(q.company_id,q.authority_job_id,q.execution_id)
                       AND (j.status='pending' OR (j.status='processing' AND j.execution_generation=q.turn_id
                           AND j.lock_expires_at>clock_timestamp()))
                       AND r.meta_financial_scope=q.authority_scope_id
                       AND (q.joint_order IS NULL OR j.status='processing' OR
                            (j.attempt_ordinal=q.position_ordinal
                             AND j.meta_financial_park_attempt IS NOT DISTINCT FROM q.position_park))
                       AND (c.revision,c.credential_revision,c.endpoint_url)=
                           (q.authority_revision,q.authority_credential_revision,q.endpoint)
                       AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer')) END)",
    ).bind(endpoint).bind(key).bind(now).execute(&mut *tx).await?;
    // Each unused purpose returns one unit at its turn's cutoff. Use the
    // required returning unit, since the first one cannot wake a larger group.
    let returns: Vec<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT until FROM (
             SELECT retain_until AS until FROM workflow_mcp_review_debits
             WHERE (endpoint,credential)=($1,$2)
             UNION ALL
             SELECT q.turn_expires_at FROM workflow_mcp_review_tickets q
             CROSS JOIN LATERAL generate_series(1,q.authority_size-q.authority_used) slot
             WHERE (q.endpoint,q.credential)=($1,$2) AND q.turn_id IS NOT NULL
             UNION ALL
             SELECT r.turn_expires_at FROM workflow_mcp_protected_request_uses u
             JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(u.company_id,u.request_id)
             WHERE (u.endpoint,u.credential)=($1,$2) AND u.charged_debit IS NULL
               AND r.turn_expires_at>$4
         ) live ORDER BY until LIMIT $3",
    )
    .bind(endpoint)
    .bind(key)
    .bind(MAX_SESSIONS + 1)
    .bind(now)
    .fetch_all(&mut *tx)
    .await?;
    if returns.len() as i64 > MAX_SESSIONS {
        return Err(invalid());
    }
    let worker = joint::priority_on(tx, identity, now).await?;
    let interactive = request::priority_on(tx, identity, now).await?;
    let priority = worker
        .into_iter()
        .chain(interactive)
        .min_by_key(|priority| priority.order);
    Ok(Bucket {
        returns,
        throttle,
        priority,
    })
}

pub(in crate::adapters::persistence) async fn lock_start_bucket(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
) -> AppResult<()> {
    lock_bucket(db, identity).await.map(|_| ())
}

pub(in crate::adapters::persistence) async fn reserve_discovery(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
) -> AppResult<ReviewSessionAdmission> {
    let endpoint = identity.endpoint.as_str();
    let credential = identity.credential.as_slice();
    joint::release_stale(persistence, identity).await?;
    let mut tx = super::super::http::begin_http(persistence).await?;
    let bucket = lock_bucket(&mut tx, identity).await?;
    let waiting = ready_head(
        &mut tx,
        identity,
        bucket.priority.map(|priority| priority.order),
    )
    .await?
    .is_some();
    let (now, current): (DateTime<Utc>, bool) = sqlx::query_as(
        "SELECT clock_timestamp(),
            EXISTS(SELECT FROM company_mcp_connections c
                   WHERE (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)=($2,$3,$4,$5,$1)
                     AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer')",
    ).bind(endpoint).bind(pin.company).bind(pin.connection).bind(pin.revision).bind(pin.credential_revision)
     .fetch_one(&mut *tx).await?;
    if !current {
        return Err(missing());
    }
    if waiting || !bucket.available(now, 1) {
        let wake = bucket.wake(now)?;
        tx.commit().await?;
        return Ok(ReviewSessionAdmission::Deferred(wake));
    }
    let expires = now + TimeDelta::seconds(40);
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_mcp_review_debits(endpoint,credential,id,discovery_company_id,discovery_connection_id,
                    discovery_revision,discovery_credential_revision,expires_at,retain_until)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$8+interval '60 seconds')",
    ).bind(endpoint).bind(credential).bind(id).bind(pin.company).bind(pin.connection)
        .bind(pin.revision).bind(pin.credential_revision).bind(expires).execute(&mut *tx).await?;
    tx.commit().await?;
    #[cfg(test)]
    super::super::meta_r49_observation::discovery(identity, pin, id, expires);
    Ok(ReviewSessionAdmission::Granted { id, expires })
}

pub(in crate::adapters::persistence) async fn discovery_live(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    lease: Uuid,
) -> AppResult<bool> {
    let mut tx = super::super::http::begin_http(persistence).await?;
    let live = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_mcp_review_debits d
         JOIN company_mcp_connections c ON (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)
             =(d.discovery_company_id,d.discovery_connection_id,d.discovery_revision,d.discovery_credential_revision,d.endpoint)
         WHERE (d.endpoint,d.credential,d.id)=($1,$2,$3)
           AND (c.company_id,c.id,c.revision,c.credential_revision)=($4,$5,$6,$7)
           AND d.closed_at IS NULL AND d.expires_at>clock_timestamp()
           AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer')",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice()).bind(lease)
        .bind(pin.company).bind(pin.connection).bind(pin.revision).bind(pin.credential_revision)
        .fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(live)
}

pub(super) async fn live(
    persistence: &PostgresPersistence,
    fence: WorkflowFence,
    identity: &ReviewSessionIdentity,
    id: Uuid,
) -> AppResult<bool> {
    let mut tx = super::super::http::begin_http(persistence).await?;
    if live_fence(&mut tx, fence).await?.is_none() {
        return Ok(false);
    }
    let valid = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_mcp_review_debits WHERE (endpoint,credential,id)=($1,$2,$3)
          AND (job_id,execution_generation)=($4,$5)
          AND closed_at IS NULL AND expires_at>clock_timestamp())",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice()).bind(id)
        .bind(fence.scope.job.0).bind(fence.generation.0)
        .fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(valid)
}

pub(in crate::adapters::persistence) async fn close(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    id: Uuid,
    retry_after: Option<DateTime<Utc>>,
) -> AppResult<()> {
    let mut tx = super::super::http::begin_http(persistence).await?;
    let endpoint = identity.endpoint.as_str();
    let key = identity.credential.as_slice();
    sqlx::query("UPDATE workflow_mcp_review_limits SET retry_after=greatest(retry_after,$3) WHERE (endpoint,credential)=($1,$2)")
        .bind(endpoint).bind(key).bind(retry_after).execute(&mut *tx).await?;
    let _closed = sqlx::query(
        "UPDATE workflow_mcp_review_debits SET closed_at=at.now,retain_until=least(expires_at,at.now)+interval '60 seconds'
         FROM (SELECT clock_timestamp() AS now) at WHERE (endpoint,credential,id)=($1,$2,$3) AND closed_at IS NULL",
    ).bind(endpoint).bind(key).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    #[cfg(test)]
    super::super::meta_r49_observation::record(|| {
        super::super::meta_r49_observation::Evidence::DebitClosed {
            lane: super::super::meta_r49_observation::Lane::from_identity(identity),
            debit: id,
            changed: _closed.rows_affected(),
            retry_after,
        }
    });
    Ok(())
}
