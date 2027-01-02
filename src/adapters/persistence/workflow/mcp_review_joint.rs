//! Coordinated admission for protected starts whose audience and data use different buckets.
use super::{authority::Turn, *};

#[derive(Clone, Copy)]
pub(in crate::adapters::persistence) struct Leg<'a> {
    pub identity: &'a ReviewSessionIdentity,
    pub pin: ReviewDiscoveryPin,
    pub turn: Turn,
}

impl Leg<'_> {
    fn key(&self) -> (&str, &[u8]) {
        (
            self.identity.endpoint.as_str(),
            self.identity.credential.as_slice(),
        )
    }

    fn sorted(left: Self, right: Self) -> [Self; 2] {
        if left.key() < right.key() {
            [left, right]
        } else {
            [right, left]
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::adapters::persistence) struct PendingPosition {
    pub ordinal: i32,
    pub park: Option<Uuid>,
}

pub(in crate::adapters::persistence) enum Admission {
    Granted,
    PublicationHeld,
    Deferred(DateTime<Utc>),
}

pub(super) async fn priority_on(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    now: DateTime<Utc>,
) -> AppResult<Option<Priority>> {
    let candidate: Option<(i64, i16, Uuid, Uuid)> = sqlx::query_as(
        "SELECT q.joint_order,q.authority_size,q.company_id,q.authority_scope_id
         FROM workflow_mcp_review_tickets q
         WHERE (q.endpoint,q.credential)=($1,$2) AND q.joint_priority
           AND 2=(SELECT count(*) FROM workflow_mcp_review_tickets p
             JOIN workflow_mcp_review_limits b ON (b.endpoint,b.credential)=(p.endpoint,p.credential)
             JOIN background_tasks j ON (j.company_id,j.id,j.workflow_execution_id)=
                 (p.company_id,p.authority_job_id,p.execution_id)
             JOIN workflow_runs r ON (r.company_id,r.id)=(p.company_id,p.run_id)
             JOIN company_mcp_connections c ON (c.company_id,c.id)=(p.company_id,p.authority_connection_id)
             WHERE p.joint_order=q.joint_order AND p.joint_priority AND p.deadline>$3
               AND (p.company_id,p.run_id,p.execution_id,p.authority_job_id,p.authority_scope_id)=
                   (q.company_id,q.run_id,q.execution_id,q.authority_job_id,q.authority_scope_id)
               AND (b.retry_after IS NULL OR b.retry_after<=$3)
               AND j.status='pending' AND j.run_at<=$3 AND j.retry_count<j.max_retries
               AND j.attempt_ordinal=p.position_ordinal
               AND j.meta_financial_park_attempt IS NOT DISTINCT FROM p.position_park
               AND coalesce(workflow_mcp_publication_restart_phase(
                       p.company_id,p.run_id,p.execution_id,p.authority_job_id,
                       p.authority_scope_id,p.position_ordinal,p.position_park,$3),'fresh')='fresh'
               AND r.state IN ('queued','running') AND r.deadline>$3
               AND r.meta_financial_scope=p.authority_scope_id
               AND (c.revision,c.credential_revision,c.endpoint_url)=
                   (p.authority_revision,p.authority_credential_revision,p.endpoint)
               AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer')",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .bind(now)
    .fetch_optional(&mut *db)
    .await?;
    let Some((order, demand, company, financial)) = candidate else {
        return Ok(None);
    };
    if !super::super::meta_financial::local_live_read(db, CompanyId::new(company), financial)
        .await?
    {
        return Ok(None);
    }
    Ok(Some(Priority {
        order,
        demand,
        retry_at: None,
    }))
}

#[derive(sqlx::FromRow)]
struct Waiter {
    joint_order: Option<i64>,
    position_ordinal: Option<i32>,
    position_park: Option<Uuid>,
    turn_id: Option<Uuid>,
    turn_expires_at: Option<DateTime<Utc>>,
    authority_scope_id: Option<Uuid>,
    authority_job_id: Option<Uuid>,
    authority_connection_id: Option<Uuid>,
    authority_revision: Option<i64>,
    authority_credential_revision: Option<i64>,
    authority_size: Option<i16>,
}
impl Waiter {
    fn matches(&self, leg: Leg<'_>, position: PendingPosition) -> bool {
        self.position_ordinal == Some(position.ordinal)
            && self.position_park == position.park
            && self.authority_scope_id == Some(leg.turn.financial)
            && self.authority_job_id == Some(leg.turn.scope.job.0)
            && self.authority_connection_id == Some(leg.pin.connection)
            && self.authority_revision == Some(leg.pin.revision)
            && self.authority_credential_revision == Some(leg.pin.credential_revision)
            && self.authority_size == Some(leg.turn.size)
    }
}

async fn waiter_on(db: &mut PgConnection, leg: Leg<'_>) -> AppResult<Option<Waiter>> {
    let (endpoint, key) = leg.key();
    let scope = leg.turn.scope;
    sqlx::query_as(
        "SELECT joint_order,position_ordinal,position_park,turn_id,turn_expires_at,authority_scope_id,authority_job_id,
                authority_connection_id,authority_revision,authority_credential_revision,authority_size
         FROM workflow_mcp_review_tickets
         WHERE (endpoint,credential,company_id,run_id,execution_id)=($1,$2,$3,$4,$5)",
    )
    .bind(endpoint).bind(key).bind(scope.company.as_uuid()).bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid()).fetch_optional(db).await.map_err(Into::into)
}

async fn queued_on(
    db: &mut PgConnection,
    leg: Leg<'_>,
    deadline: DateTime<Utc>,
    order: i64,
    position: PendingPosition,
) -> AppResult<bool> {
    let (endpoint, key) = leg.key();
    let scope = leg.turn.scope;
    let room = request::waiter_count(db, leg.identity).await? < MAX_WAITERS;
    let inserted = sqlx::query(
        "INSERT INTO workflow_mcp_review_tickets
             (endpoint,credential,company_id,run_id,execution_id,deadline,authority_job_id,
              authority_scope_id,authority_connection_id,authority_revision,
              authority_credential_revision,authority_size,joint_order,position_ordinal,position_park)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15
         WHERE $16",
    )
    .bind(endpoint)
    .bind(key)
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(deadline)
    .bind(scope.job.0)
    .bind(leg.turn.financial)
    .bind(leg.pin.connection)
    .bind(leg.pin.revision)
    .bind(leg.pin.credential_revision)
    .bind(leg.turn.size)
    .bind(order)
    .bind(position.ordinal)
    .bind(position.park)
    .bind(room)
    .execute(db)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

async fn ready_on(db: &mut PgConnection, leg: Leg<'_>, except: Option<i64>) -> AppResult<bool> {
    let scope = leg.turn.scope;
    let head = ready_head(db, leg.identity, except).await?;
    Ok(head.is_some_and(|head| {
        head.is_worker((
            scope.company.as_uuid(),
            scope.run.as_uuid(),
            scope.execution.as_uuid(),
        ))
    }))
}

pub(in crate::adapters::persistence::workflow) async fn reserve(
    persistence: &PostgresPersistence,
    authority: Leg<'_>,
    data: Leg<'_>,
    position: PendingPosition,
    publication: Option<super::super::publication_restart::Grant<'_>>,
) -> AppResult<Admission> {
    let scope = authority.turn.scope;
    if data.turn.scope != scope
        || data.turn.id != authority.turn.id
        || data.turn.financial != authority.turn.financial
        || authority.pin.company != scope.company.as_uuid()
        || data.pin.company != scope.company.as_uuid()
        || (authority.turn.size, data.turn.size) != (2, 1)
        || authority.key() == data.key()
    {
        return Err(invalid());
    }
    let legs = Leg::sorted(authority, data);
    for leg in legs {
        release_stale(persistence, leg.identity).await?;
    }
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    let left = lock_bucket(&mut tx, legs[0].identity).await?;
    let right = lock_bucket(&mut tx, legs[1].identity).await?;
    if let Some(publication) = &publication {
        let server_timeout = publication.policy.attempt_bound();
        if super::super::lease::lock_scope(&mut tx, scope, server_timeout)
            .await?
            .is_none()
            || !super::super::publication_restart::admissible_on(&mut tx, scope).await?
        {
            tx.rollback().await?;
            return Ok(Admission::PublicationHeld);
        }
    }
    let (now, deadline): (DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
        "SELECT clock_timestamp(),r.deadline FROM workflow_runs r
         JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
         JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
         WHERE (r.company_id,r.id,e.id,j.id,r.meta_financial_scope)=($1,$2,$3,$4,$5)
           AND r.state IN ('queued','running') AND r.deadline>clock_timestamp()
           AND e.completed_at IS NULL AND j.status='pending' AND j.run_at<=clock_timestamp()
           AND j.retry_count<j.max_retries AND j.attempt_ordinal=$6
           AND j.meta_financial_park_attempt IS NOT DISTINCT FROM $7",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .bind(authority.turn.financial)
    .bind(position.ordinal)
    .bind(position.park)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(missing)?;
    if !super::super::meta_financial::local_live_read(
        &mut tx,
        scope.company,
        authority.turn.financial,
    )
    .await?
    {
        return Err(missing());
    }
    let waiters = [
        waiter_on(&mut tx, legs[0]).await?,
        waiter_on(&mut tx, legs[1]).await?,
    ];
    for (waiter, leg) in waiters.iter().zip(legs) {
        if let Some(waiter) = waiter {
            if !waiter.matches(leg, position) {
                return Err(missing());
            }
            if waiter.turn_id.is_some() {
                let due = waiter.turn_expires_at.ok_or_else(invalid)?;
                tx.commit().await?;
                return Ok(Admission::Deferred(due));
            }
        }
    }
    let existing_order = waiters
        .iter()
        .flatten()
        .find_map(|waiter| waiter.joint_order);
    let order =
        match existing_order {
            Some(order)
                if waiters
                    .iter()
                    .flatten()
                    .all(|waiter| waiter.joint_order == Some(order)) =>
            {
                order
            }
            Some(_) => return Err(invalid()),
            None if waiters.iter().all(Option::is_none) => sqlx::query_scalar(
                "SELECT nextval(pg_get_serial_sequence('workflow_mcp_review_tickets','ticket'))",
            )
            .fetch_one(&mut *tx)
            .await?,
            None => return Err(missing()),
        };
    for (waiter, leg) in waiters.iter().zip(legs) {
        if waiter.is_none() && !queued_on(&mut tx, leg, deadline, order, position).await? {
            tx.rollback().await?;
            return Ok(Admission::Deferred(now + TimeDelta::seconds(1)));
        }
    }
    let active = [left.priority, right.priority];
    let capacity = [left.for_owner(order), right.for_owner(order)];
    let owned_priority = active
        .iter()
        .all(|priority| priority.is_some_and(|priority| priority.order == order));
    let heads = ready_on(
        &mut tx,
        legs[0],
        active[0].filter(|p| p.order != order).map(|p| p.order),
    )
    .await?
        && ready_on(
            &mut tx,
            legs[1],
            active[1].filter(|p| p.order != order).map(|p| p.order),
        )
        .await?;
    let sole_heads = active.iter().all(Option::is_none) && heads;
    let available = capacity
        .iter()
        .zip(legs)
        .all(|(lane, leg)| lane.available(now, i64::from(leg.turn.size)));
    if (owned_priority || heads) && available {
        let granted = sqlx::query(
            "UPDATE workflow_mcp_review_tickets
             SET joint_priority=false,turn_id=$2,turn_expires_at=least(deadline,$3::timestamptz+interval '40 seconds')
             WHERE joint_order=$1 AND turn_id IS NULL",
        )
        .bind(order).bind(authority.turn.id).bind(now).execute(&mut *tx).await?;
        if granted.rows_affected() != 2 {
            return Err(invalid());
        }
        let protected_publication = publication.is_some();
        if let Some(publication) = publication {
            let expires = deadline.min(now + TimeDelta::seconds(40));
            super::super::publication_restart::remove_cleared_on(&mut tx, scope).await?;
            super::super::publication_restart::grant_on(
                &mut tx,
                authority,
                data,
                position,
                order,
                expires,
                publication,
            )
            .await?;
        }
        let committed = tx.commit().await;
        if let Err(error) = &committed
            && protected_publication
        {
            tracing::warn!(%error, "Protected publication joint grant was not confirmed");
            return Ok(Admission::PublicationHeld);
        }
        committed?;
        return Ok(Admission::Granted);
    }
    if sole_heads
        && capacity
            .iter()
            .all(|lane| lane.throttle.is_none_or(|until| until <= now))
    {
        // An invalidated pair that appeared after stale cleanup may still have
        // physical flags. Another ordered pass clears it before installation.
        let prioritized = sqlx::query(
            "UPDATE workflow_mcp_review_tickets q SET joint_priority=true
             WHERE q.joint_order=$1 AND q.turn_id IS NULL
               AND NOT EXISTS(SELECT FROM workflow_mcp_review_tickets candidate
                 JOIN workflow_mcp_review_tickets active USING(endpoint,credential)
                 WHERE candidate.joint_order=$1 AND active.joint_priority
                   AND active.joint_order<>$1)",
        )
        .bind(order)
        .execute(&mut *tx)
        .await?;
        match prioritized.rows_affected() {
            0 => {
                tx.commit().await?;
                return Ok(Admission::Deferred(now + TimeDelta::seconds(1)));
            }
            2 => {}
            _ => return Err(invalid()),
        }
    }
    let due = capacity[0]
        .wake_for(now, i64::from(legs[0].turn.size))?
        .max(capacity[1].wake_for(now, i64::from(legs[1].turn.size))?);
    tx.commit().await?;
    Ok(Admission::Deferred(due))
}

pub(in crate::adapters::persistence) async fn lock_start_pair(
    db: &mut PgConnection,
    left: Leg<'_>,
    right: Leg<'_>,
) -> AppResult<()> {
    for leg in Leg::sorted(left, right) {
        lock_bucket(db, leg.identity).await?;
    }
    Ok(())
}

pub(in crate::adapters::persistence) async fn end_turn(
    persistence: &PostgresPersistence,
    left: Leg<'_>,
    right: Leg<'_>,
    finished: bool,
) -> AppResult<()> {
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    lock_start_pair(&mut tx, left, right).await?;
    end_turn_on(&mut tx, left, finished).await?;
    tx.commit().await?;
    Ok(())
}

pub(in crate::adapters::persistence::workflow) async fn end_turn_on(
    db: &mut PgConnection,
    left: Leg<'_>,
    finished: bool,
) -> AppResult<u64> {
    let scope = left.turn.scope;
    let operation = if finished {
        "DELETE FROM workflow_mcp_review_tickets
         WHERE (company_id,run_id,execution_id,authority_job_id,turn_id)=($1,$2,$3,$4,$5)
           AND joint_order IS NOT NULL"
    } else {
        "UPDATE workflow_mcp_review_tickets q SET turn_id=NULL,turn_expires_at=NULL,authority_used=0
         WHERE (q.company_id,q.run_id,q.execution_id,q.authority_job_id,q.turn_id)=($1,$2,$3,$4,$5)
           AND q.joint_order IS NOT NULL
           AND EXISTS(SELECT FROM background_tasks j WHERE (j.company_id,j.id,j.workflow_execution_id)=
                      (q.company_id,q.authority_job_id,q.execution_id) AND j.status='pending')"
    };
    let changed = sqlx::query(operation)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .bind(left.turn.id)
        .execute(db)
        .await?;
    Ok(changed.rows_affected())
}

#[derive(PartialEq, Eq, sqlx::FromRow)]
struct ApprovalWaitKey {
    endpoint: String,
    credential: Vec<u8>,
    joint_order: i64,
    authority_size: i16,
}

/// The lock keys come from the exact ungranted pair, without opening the data credential.
/// A changed pin, position, grant or current raw approval leaves that pair alone.
pub(in crate::adapters::persistence::workflow) async fn retire_approval_wait(
    persistence: &PostgresPersistence,
    request: &crate::application::workflow::actions::ActionRequest,
    scope: crate::application::workflow::activation::ActivationRequest,
    financial: Uuid,
    witness: &super::super::super::meta_financial_park::StartWitness,
    (peer, peer_pin): (&ReviewSessionIdentity, ReviewDiscoveryPin),
    (data_endpoint, data_pin): (&str, ReviewDiscoveryPin),
) -> AppResult<()> {
    use super::super::super::{action_authority, lease, mcp, meta_financial};
    use crate::application::workflow::actions::ActionAccessDecision;

    const KEYS: &str = "SELECT endpoint,credential,joint_order,authority_size
        FROM workflow_mcp_review_tickets
        WHERE (company_id,run_id,execution_id,authority_job_id,authority_scope_id)=($1,$2,$3,$4,$5)
          AND position_ordinal=$6 AND position_park IS NOT DISTINCT FROM $7
          AND joint_order IS NOT NULL AND turn_id IS NULL AND authority_used=0
          AND (ROW(endpoint,credential,authority_connection_id,authority_revision,authority_credential_revision,authority_size)
                =ROW($8,$9,$10,$11,$12,2::smallint)
            OR ROW(endpoint,authority_connection_id,authority_revision,authority_credential_revision,authority_size)
                =ROW($13,$14,$15,$16,1::smallint))
        ORDER BY endpoint COLLATE \"C\",credential LIMIT 3";
    let keys = || {
        sqlx::query_as::<_, ApprovalWaitKey>(KEYS)
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .bind(scope.execution.as_uuid())
            .bind(scope.job.0)
            .bind(financial)
            .bind(witness.ordinal)
            .bind(witness.park)
            .bind(peer.endpoint.as_str())
            .bind(peer.credential.as_slice())
            .bind(peer_pin.connection)
            .bind(peer_pin.revision)
            .bind(peer_pin.credential_revision)
            .bind(data_endpoint)
            .bind(data_pin.connection)
            .bind(data_pin.revision)
            .bind(data_pin.credential_revision)
    };
    let before = keys().fetch_all(persistence.pool()).await?;
    let [left, right] = before.as_slice() else {
        return Ok(());
    };
    if left.joint_order != right.joint_order || left.authority_size + right.authority_size != 3 {
        return Ok(());
    }
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    for key in &before {
        let locked: Option<bool> = sqlx::query_scalar(
            "SELECT true FROM workflow_mcp_review_limits WHERE (endpoint,credential)=($1,$2) FOR UPDATE",
        ).bind(&key.endpoint).bind(&key.credential).fetch_optional(&mut *tx).await?;
        if locked.is_none() {
            return Ok(());
        }
    }
    let prefix = action_authority::prelock_live_on(&mut tx, request.scope, None).await?;
    if prefix
        .actor
        .is_none_or(|actor| actor.user_id() != request.context.actor)
        || lease::lock_scope(&mut tx, scope, std::time::Duration::from_secs(5))
            .await?
            .is_none()
        || !witness.matches_on(&mut tx, scope, financial).await?
        || !meta_financial::local_live_read(&mut tx, scope.company, financial).await?
        || keys().fetch_all(&mut *tx).await? != before
    {
        return Ok(());
    }
    let (connection, decision) = mcp::current_on(&mut tx, request).await?;
    if decision != ActionAccessDecision::ApprovalRequired
        || (
            connection.id,
            connection.revision,
            connection.credential_revision,
            connection.endpoint.as_str(),
        ) != (
            data_pin.connection,
            data_pin.revision,
            data_pin.credential_revision,
            data_endpoint,
        )
    {
        return Ok(());
    }
    for key in &before {
        let changed = sqlx::query("DELETE FROM workflow_mcp_review_tickets
            WHERE (endpoint,credential,company_id,run_id,execution_id,joint_order)=($1,$2,$3,$4,$5,$6)
              AND turn_id IS NULL AND authority_used=0")
            .bind(&key.endpoint).bind(&key.credential).bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(key.joint_order)
            .execute(&mut *tx).await?.rows_affected();
        if changed != 1 {
            return Err(invalid());
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Clear the bounded two-key priority of a stale owner without taking a partner
/// lock from inside a single-key reservation. Revalidate under both locks.
pub(super) async fn release_stale(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
) -> AppResult<()> {
    Box::pin(request::release_stale(persistence, identity)).await?;
    let owner: Option<i64> = sqlx::query_scalar(
        "SELECT joint_order FROM workflow_mcp_review_tickets
         WHERE (endpoint,credential)=($1,$2) AND joint_priority",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .fetch_optional(persistence.pool())
    .await?;
    let Some(owner) = owner else {
        return Ok(());
    };
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    let now = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    if priority_on(&mut tx, identity, now)
        .await?
        .is_some_and(|priority| priority.order == owner)
    {
        tx.rollback().await?;
        return Ok(());
    }
    let keys: Vec<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT endpoint,credential FROM workflow_mcp_review_tickets
         WHERE joint_order=$1 ORDER BY endpoint COLLATE \"C\",credential LIMIT 3",
    )
    .bind(owner)
    .fetch_all(&mut *tx)
    .await?;
    if keys.len() > 2 {
        return Err(invalid());
    }
    for (endpoint, key) in keys {
        sqlx::query(
            "SELECT endpoint FROM workflow_mcp_review_limits
             WHERE (endpoint,credential)=($1,$2) FOR UPDATE",
        )
        .bind(endpoint)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?;
    }
    let now = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let current = priority_on(&mut tx, identity, now).await?;
    if current.is_none_or(|priority| priority.order != owner) {
        let scope: Option<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT company_id,authority_scope_id FROM workflow_mcp_review_tickets
             WHERE joint_order=$1 AND joint_priority LIMIT 1",
        )
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await?;
        let mut operation =
            "UPDATE workflow_mcp_review_tickets SET joint_priority=false WHERE joint_order=$1";
        if let Some((company, scope)) = scope
            && !super::super::meta_financial::local_live_read(
                &mut tx,
                CompanyId::new(company),
                scope,
            )
            .await?
        {
            operation =
                "DELETE FROM workflow_mcp_review_tickets WHERE joint_order=$1 AND turn_id IS NULL";
        }
        sqlx::query(operation).bind(owner).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
