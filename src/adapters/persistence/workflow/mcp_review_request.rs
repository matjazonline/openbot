//! Whole-request admission for scoped Meta reads and operator commands.
use super::*;

const PURPOSE_WINDOW: TimeDelta = TimeDelta::seconds(40);
const MAX_QUEUE_AGE: TimeDelta = TimeDelta::seconds(140);
const MIN_RETRY: TimeDelta = TimeDelta::seconds(1);

#[derive(Clone)]
pub(in crate::adapters::persistence) struct Position {
    pub identity: ReviewSessionIdentity,
    pub scope: Uuid,
    pub pin: ReviewDiscoveryPin,
}

pub(in crate::adapters::persistence) struct Plan {
    company: CompanyId,
    viewer: Uuid,
    owner: [u8; 32],
    positions: Vec<Position>,
}

impl Plan {
    pub(in crate::adapters::persistence) fn new(
        company: CompanyId,
        viewer: Uuid,
        owner: [u8; 32],
        positions: Vec<Position>,
    ) -> AppResult<Self> {
        if positions.is_empty()
            || positions.len() > MAX_SESSIONS as usize
            || positions
                .iter()
                .any(|position| position.pin.company != company.as_uuid())
        {
            return Err(invalid());
        }
        let plan = Self {
            company,
            viewer,
            owner,
            positions,
        };
        if plan.keys().len() > 2 {
            return Err(invalid());
        }
        Ok(plan)
    }

    fn keys(&self) -> Vec<KeyDemand<'_>> {
        let mut keys = std::collections::BTreeMap::new();
        for position in &self.positions {
            keys.entry(identity_key(&position.identity))
                .and_modify(|key: &mut KeyDemand<'_>| key.demand += 1)
                .or_insert(KeyDemand {
                    identity: &position.identity,
                    demand: 1,
                });
        }
        keys.into_values().collect()
    }
}

fn identity_key(identity: &ReviewSessionIdentity) -> (&str, &[u8]) {
    (identity.endpoint.as_str(), identity.credential.as_slice())
}

struct KeyDemand<'a> {
    identity: &'a ReviewSessionIdentity,
    demand: i16,
}

#[derive(sqlx::FromRow)]
struct RequestRow {
    id: Uuid,
    viewer_id: Uuid,
    queue_order: i64,
    created_at: DateTime<Utc>,
    deadline: DateTime<Utc>,
    generation: Option<Uuid>,
    turn_expires_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy)]
pub(in crate::adapters::persistence) struct Turn {
    company: CompanyId,
    request: Uuid,
    generation: Uuid,
    pub expires: DateTime<Utc>,
}

pub(in crate::adapters::persistence) enum Admission {
    Granted(Turn),
    Deferred(DateTime<Utc>),
}

pub(in crate::adapters::persistence) async fn reserve(
    persistence: &PostgresPersistence,
    plan: &Plan,
    cutoff: Option<DateTime<Utc>>,
) -> AppResult<Admission> {
    let keys = plan.keys();
    for key in &keys {
        Box::pin(joint::release_stale(persistence, key.identity)).await?;
    }
    let mut tx = super::super::http::begin_http(persistence).await?;
    let mut buckets = Vec::with_capacity(keys.len());
    for key in &keys {
        buckets.push(lock_bucket(&mut tx, key.identity).await?);
    }
    let now = database_now(&mut tx).await?;
    let existing = request_on(&mut tx, plan).await?;
    let request = match existing {
        Some(row) if row.deadline > now => {
            if !matches_plan(&mut tx, plan, &row).await? {
                return Err(missing());
            }
            if row.generation.is_some() {
                let wake = row.turn_expires_at.ok_or_else(invalid)?;
                tx.commit().await?;
                return Ok(Admission::Deferred(wake.max(now + MIN_RETRY)));
            }
            row
        }
        Some(row) => {
            remove(&mut tx, plan.company, row.id).await?;
            match enqueue(&mut tx, plan, &keys, now).await? {
                Some(row) => row,
                None => return Ok(Admission::Deferred(now + MIN_RETRY)),
            }
        }
        None => match enqueue(&mut tx, plan, &keys, now).await? {
            Some(row) => row,
            None => return Ok(Admission::Deferred(now + MIN_RETRY)),
        },
    };
    if !local_access(&mut tx, plan.company, request.id).await? {
        remove(&mut tx, plan.company, request.id).await?;
        tx.commit().await?;
        return Err(missing());
    }
    let result = admit_on(&mut tx, plan, &request, &keys, buckets, now, cutoff).await?;
    tx.commit().await?;
    Ok(result)
}

async fn admit_on(
    db: &mut PgConnection,
    plan: &Plan,
    request: &RequestRow,
    keys: &[KeyDemand<'_>],
    buckets: Vec<Bucket>,
    now: DateTime<Utc>,
    cutoff: Option<DateTime<Utc>>,
) -> AppResult<Admission> {
    let position = queue_position(db, keys, &buckets, request.queue_order).await?;
    let is_active = buckets.iter().all(|bucket| {
        bucket
            .priority
            .is_some_and(|priority| priority.order == request.queue_order)
    });
    let lanes = buckets
        .into_iter()
        .map(|bucket| bucket.for_owner(request.queue_order));
    let mut fits = true;
    let mut unthrottled = true;
    let mut wake = now + MIN_RETRY;
    for (lane, key) in lanes.zip(keys) {
        fits &= lane.available(now, i64::from(key.demand));
        unthrottled &= lane.throttle.is_none_or(|until| until <= now);
        wake = wake.max(lane.wake_for(now, i64::from(key.demand))?);
    }
    if (is_active || position.surplus_head) && fits {
        let expires = (now + PURPOSE_WINDOW)
            .min(request.deadline)
            .min(cutoff.unwrap_or(DateTime::<Utc>::MAX_UTC));
        if expires <= now {
            return Err(AppError::Timeout(
                "Protected workflow request budget".into(),
            ));
        }
        let generation = Uuid::new_v4();
        set_priority(db, plan.company, request.id, false).await?;
        sqlx::query(
            "UPDATE workflow_mcp_protected_requests SET generation=$3,turn_expires_at=$4
             WHERE (company_id,id)=($1,$2) AND generation IS NULL",
        )
        .bind(plan.company.as_uuid())
        .bind(request.id)
        .bind(generation)
        .bind(expires)
        .execute(db)
        .await?;
        return Ok(Admission::Granted(Turn {
            company: plan.company,
            request: request.id,
            generation,
            expires,
        }));
    }
    if position.common_head && unthrottled {
        set_priority(db, plan.company, request.id, true).await?;
    }
    let deadline = wake
        .checked_add_signed(PURPOSE_WINDOW)
        .unwrap_or(DateTime::<Utc>::MAX_UTC)
        .min(request.created_at + MAX_QUEUE_AGE);
    sqlx::query(
        "UPDATE workflow_mcp_protected_requests
         SET deadline=greatest(deadline,$3),retry_at=$4 WHERE (company_id,id)=($1,$2)",
    )
    .bind(plan.company.as_uuid())
    .bind(request.id)
    .bind(deadline)
    .bind(wake)
    .execute(db)
    .await?;
    Ok(Admission::Deferred(wake))
}

struct QueuePosition {
    common_head: bool,
    surplus_head: bool,
}

async fn queue_position(
    db: &mut PgConnection,
    keys: &[KeyDemand<'_>],
    buckets: &[Bucket],
    order: i64,
) -> AppResult<QueuePosition> {
    let mut position = QueuePosition {
        common_head: true,
        surplus_head: true,
    };
    for (key, bucket) in keys.iter().zip(buckets) {
        let priority = bucket.priority.map(|priority| priority.order);
        position.common_head &= priority.is_none_or(|existing| existing == order);
        let except = priority.filter(|existing| *existing != order);
        position.surplus_head &= ready_head(db, key.identity, except)
            .await?
            .is_some_and(|head| head.order() == order);
    }
    position.common_head &= position.surplus_head;
    Ok(position)
}

async fn database_now(db: &mut PgConnection) -> AppResult<DateTime<Utc>> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(db)
        .await
        .map_err(Into::into)
}

async fn request_on(db: &mut PgConnection, plan: &Plan) -> AppResult<Option<RequestRow>> {
    Ok(sqlx::query_as(
        "SELECT id,viewer_id,queue_order,created_at,deadline,generation,turn_expires_at
         FROM workflow_mcp_protected_requests WHERE (company_id,owner_digest)=($1,$2) FOR UPDATE",
    )
    .bind(plan.company.as_uuid())
    .bind(plan.owner.as_slice())
    .fetch_optional(db)
    .await?)
}

async fn enqueue(
    db: &mut PgConnection,
    plan: &Plan,
    keys: &[KeyDemand<'_>],
    now: DateTime<Utc>,
) -> AppResult<Option<RequestRow>> {
    for key in keys {
        if waiter_count(db, key.identity).await? >= MAX_WAITERS {
            return Ok(None);
        }
    }
    let request: RequestRow = sqlx::query_as(
        "INSERT INTO workflow_mcp_protected_requests
            (company_id,id,owner_digest,viewer_id,queue_order,created_at,deadline)
         VALUES($1,$2,$3,$4,nextval(pg_get_serial_sequence('workflow_mcp_review_tickets','ticket')),$5,$6)
         RETURNING id,viewer_id,queue_order,created_at,deadline,generation,turn_expires_at",
    )
    .bind(plan.company.as_uuid())
    .bind(Uuid::new_v4())
    .bind(plan.owner.as_slice())
    .bind(plan.viewer)
    .bind(now)
    .bind(now + PURPOSE_WINDOW)
    .fetch_one(&mut *db)
    .await?;
    for key in keys {
        let (endpoint, credential) = identity_key(key.identity);
        sqlx::query(
            "INSERT INTO workflow_mcp_protected_request_keys
                (company_id,request_id,endpoint,credential,demand) VALUES($1,$2,$3,$4,$5)",
        )
        .bind(plan.company.as_uuid())
        .bind(request.id)
        .bind(endpoint)
        .bind(credential)
        .bind(key.demand)
        .execute(&mut *db)
        .await?;
    }
    for (ordinal, position) in plan.positions.iter().enumerate() {
        let (endpoint, credential) = identity_key(&position.identity);
        sqlx::query(
            "INSERT INTO workflow_mcp_protected_request_uses
                (company_id,request_id,position,endpoint,credential,scope_id,connection_id,
                 connection_revision,credential_revision) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(plan.company.as_uuid())
        .bind(request.id)
        .bind(ordinal as i16)
        .bind(endpoint)
        .bind(credential)
        .bind(position.scope)
        .bind(position.pin.connection)
        .bind(position.pin.revision)
        .bind(position.pin.credential_revision)
        .execute(&mut *db)
        .await?;
    }
    Ok(Some(request))
}

#[derive(sqlx::FromRow)]
struct StoredPosition {
    endpoint: String,
    credential: Vec<u8>,
    scope_id: Uuid,
    connection_id: Uuid,
    connection_revision: i64,
    credential_revision: i64,
}

async fn matches_plan(db: &mut PgConnection, plan: &Plan, row: &RequestRow) -> AppResult<bool> {
    if row.viewer_id != plan.viewer {
        return Ok(false);
    }
    let stored: Vec<StoredPosition> = sqlx::query_as(
        "SELECT endpoint,credential,scope_id,connection_id,connection_revision,credential_revision
         FROM workflow_mcp_protected_request_uses WHERE (company_id,request_id)=($1,$2)
         ORDER BY position",
    )
    .bind(plan.company.as_uuid())
    .bind(row.id)
    .fetch_all(db)
    .await?;
    Ok(stored.len() == plan.positions.len()
        && stored.iter().zip(&plan.positions).all(|(stored, current)| {
            (stored.endpoint.as_str(), stored.credential.as_slice())
                == identity_key(&current.identity)
                && stored.scope_id == current.scope
                && stored.connection_id == current.pin.connection
                && stored.connection_revision == current.pin.revision
                && stored.credential_revision == current.pin.credential_revision
        }))
}

async fn set_priority(
    db: &mut PgConnection,
    company: CompanyId,
    request: Uuid,
    priority: bool,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE workflow_mcp_protected_request_keys SET priority=$3 WHERE (company_id,request_id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(request)
    .bind(priority)
    .execute(db)
    .await?;
    Ok(())
}

async fn remove(db: &mut PgConnection, company: CompanyId, request: Uuid) -> AppResult<()> {
    sqlx::query("DELETE FROM workflow_mcp_protected_requests WHERE (company_id,id)=($1,$2)")
        .bind(company.as_uuid())
        .bind(request)
        .execute(db)
        .await?;
    Ok(())
}

pub(super) async fn waiter_count(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT
           (SELECT count(*) FROM workflow_mcp_review_tickets
             WHERE (endpoint,credential)=($1,$2))
           + (SELECT count(*) FROM workflow_mcp_protected_request_keys k
               JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(k.company_id,k.request_id)
              WHERE (k.endpoint,k.credential)=($1,$2)
                AND r.deadline>clock_timestamp()
                AND (r.generation IS NULL OR r.turn_expires_at>clock_timestamp()))",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .fetch_one(db)
    .await?)
}

#[derive(sqlx::FromRow)]
struct QueueCandidate {
    company_id: Uuid,
    id: Uuid,
    queue_order: i64,
    demand: i16,
    retry_at: Option<DateTime<Utc>>,
}

async fn candidate_live(
    db: &mut PgConnection,
    candidate: &QueueCandidate,
    now: DateTime<Utc>,
) -> AppResult<bool> {
    live_request(db, candidate.company_id, candidate.id, now).await
}

pub(super) async fn live_request(
    db: &mut PgConnection,
    company: Uuid,
    request: Uuid,
    now: DateTime<Utc>,
) -> AppResult<bool> {
    let source_available: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT FROM workflow_mcp_protected_request_keys k
             JOIN workflow_mcp_review_limits b USING(endpoint,credential)
             WHERE (k.company_id,k.request_id)=($1,$2) AND b.retry_after>$3)",
    )
    .bind(company)
    .bind(request)
    .bind(now)
    .fetch_one(&mut *db)
    .await?;
    if !source_available {
        return Ok(false);
    }
    local_access(db, CompanyId::new(company), request).await
}

async fn local_access(db: &mut PgConnection, company: CompanyId, request: Uuid) -> AppResult<bool> {
    let scoped: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT u.scope_id FROM workflow_mcp_protected_request_uses u
         JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(u.company_id,u.request_id)
         WHERE (u.company_id,u.request_id)=($1,$2)
           AND EXISTS(SELECT FROM membership_of(r.viewer_id,r.company_id))
           AND NOT EXISTS(
             SELECT FROM workflow_mcp_protected_request_keys k
             WHERE (k.company_id,k.request_id)=($1,$2) AND k.demand<>(
               SELECT count(*) FROM workflow_mcp_protected_request_uses v
               JOIN company_mcp_connections c
                 ON (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)
                  =(v.company_id,v.connection_id,v.connection_revision,v.credential_revision,v.endpoint)
               WHERE (v.company_id,v.request_id,v.endpoint,v.credential)
                  =(k.company_id,k.request_id,k.endpoint,k.credential)
                 AND c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer'))",
    )
    .bind(company.as_uuid())
    .bind(request)
    .fetch_all(&mut *db)
    .await?;
    if scoped.is_empty() {
        return Ok(false);
    }
    for scope in scoped {
        if !super::super::meta_financial::local_live_read(db, company, scope).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) async fn ready_order(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    except: Option<i64>,
) -> AppResult<Option<i64>> {
    let now = database_now(db).await?;
    ready_order_at(db, identity, except, now).await
}

pub(super) async fn ready_order_at(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    except: Option<i64>,
    now: DateTime<Utc>,
) -> AppResult<Option<i64>> {
    let candidates: Vec<QueueCandidate> = sqlx::query_as(
        "SELECT r.company_id,r.id,r.queue_order,k.demand,r.retry_at
         FROM workflow_mcp_protected_request_keys k
         JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(k.company_id,k.request_id)
         WHERE (k.endpoint,k.credential)=($1,$2)
           AND r.deadline>$3 AND r.generation IS NULL AND r.queue_order IS DISTINCT FROM $4
         ORDER BY r.queue_order LIMIT $5",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .bind(now)
    .bind(except)
    .bind(MAX_WAITERS)
    .fetch_all(&mut *db)
    .await?;
    for candidate in candidates {
        if candidate_live(db, &candidate, now).await? {
            return Ok(Some(candidate.queue_order));
        }
    }
    Ok(None)
}

pub(super) async fn priority_on(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    now: DateTime<Utc>,
) -> AppResult<Option<Priority>> {
    let candidate: Option<QueueCandidate> = sqlx::query_as(
        "SELECT r.company_id,r.id,r.queue_order,k.demand,r.retry_at
         FROM workflow_mcp_protected_request_keys k
         JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(k.company_id,k.request_id)
         WHERE (k.endpoint,k.credential)=($1,$2) AND k.priority
           AND r.deadline>$3 AND r.generation IS NULL",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .bind(now)
    .fetch_optional(&mut *db)
    .await?;
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    if !candidate_live(db, &candidate, now).await? {
        return Ok(None);
    }
    Ok(Some(Priority {
        order: candidate.queue_order,
        demand: candidate.demand,
        retry_at: candidate.retry_at,
    }))
}

pub(super) async fn release_stale(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
) -> AppResult<()> {
    let candidates: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.company_id,r.id FROM workflow_mcp_protected_request_keys k
         JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(k.company_id,k.request_id)
         WHERE (k.endpoint,k.credential)=($1,$2)
           AND (k.priority OR r.deadline<=clock_timestamp() OR r.turn_expires_at<=clock_timestamp())
         ORDER BY r.queue_order LIMIT $3",
    )
    .bind(identity.endpoint.as_str())
    .bind(identity.credential.as_slice())
    .bind(MAX_WAITERS)
    .fetch_all(persistence.pool())
    .await?;
    for (company, request) in candidates {
        cleanup(persistence, identity, CompanyId::new(company), request).await?;
    }
    Ok(())
}

async fn cleanup(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    company: CompanyId,
    request: Uuid,
) -> AppResult<()> {
    let mut tx = super::super::http::begin_http(persistence).await?;
    let now = database_now(&mut tx).await?;
    let (endpoint, credential) = identity_key(identity);
    let expired: Option<bool> = sqlx::query_scalar(
        "SELECT deadline<=$3 OR coalesce(turn_expires_at<=$3,false)
         FROM workflow_mcp_protected_requests WHERE (company_id,id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(request)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    if expired.is_none() {
        return Ok(());
    }
    let priority = priority_on(&mut tx, identity, now).await?;
    if expired == Some(false) && priority.is_some() {
        return Ok(());
    }
    lock_request_keys(&mut tx, company, request).await?;
    let now = database_now(&mut tx).await?;
    let removed = sqlx::query(
        "DELETE FROM workflow_mcp_protected_requests WHERE (company_id,id)=($1,$2)
         AND (deadline<=$3 OR turn_expires_at<=$3)",
    )
    .bind(company.as_uuid())
    .bind(request)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    if removed.rows_affected() == 0 && priority_on(&mut tx, identity, now).await?.is_none() {
        let visible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_protected_request_keys
             WHERE (company_id,request_id,endpoint,credential)=($1,$2,$3,$4) AND priority)",
        )
        .bind(company.as_uuid())
        .bind(request)
        .bind(endpoint)
        .bind(credential)
        .fetch_one(&mut *tx)
        .await?;
        if visible {
            set_priority(&mut tx, company, request, false).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

async fn lock_request_keys(
    db: &mut PgConnection,
    company: CompanyId,
    request: Uuid,
) -> AppResult<()> {
    let keys: Vec<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT endpoint,credential FROM workflow_mcp_protected_request_keys
         WHERE (company_id,request_id)=($1,$2) ORDER BY endpoint COLLATE \"C\",credential LIMIT 3",
    )
    .bind(company.as_uuid())
    .bind(request)
    .fetch_all(&mut *db)
    .await?;
    if keys.len() > 2 {
        return Err(invalid());
    }
    for (endpoint, credential) in keys {
        sqlx::query(
            "SELECT endpoint FROM workflow_mcp_review_limits WHERE (endpoint,credential)=($1,$2) FOR UPDATE",
        )
        .bind(endpoint)
        .bind(credential)
        .fetch_optional(&mut *db)
        .await?;
    }
    Ok(())
}

impl Turn {
    #[cfg(test)]
    pub(in crate::adapters::persistence::workflow) fn fixture_identity(
        self,
    ) -> super::super::super::meta_r49_observation::RequestTurn {
        super::super::super::meta_r49_observation::RequestTurn {
            company: self.company.as_uuid(),
            request: self.request,
            generation: self.generation,
        }
    }

    pub(in crate::adapters::persistence) async fn charge(
        self,
        persistence: &PostgresPersistence,
        ordinal: u8,
        reserved: &Position,
        position: &Position,
    ) -> AppResult<ReviewSessionAdmission> {
        let mut tx = super::super::http::begin_http(persistence).await?;
        let (endpoint, credential) = identity_key(&position.identity);
        if identity_key(&reserved.identity) != (endpoint, credential) {
            return Err(missing());
        }
        let bucket = lock_bucket(&mut tx, &position.identity).await?;
        let now = database_now(&mut tx).await?;
        if let Some(retry) = bucket.throttle.filter(|until| *until > now) {
            return Ok(ReviewSessionAdmission::Deferred(retry));
        }
        let id = Uuid::new_v4();
        let expires: DateTime<Utc> = sqlx::query_scalar(
            "UPDATE workflow_mcp_protected_request_uses u SET charged_debit=$11
             FROM workflow_mcp_protected_requests r, company_mcp_connections c, company_mcp_connections actual
             WHERE (u.company_id,u.request_id)=(r.company_id,r.id)
               AND (r.company_id,r.id,r.generation)=($1,$2,$3)
               AND r.turn_expires_at>clock_timestamp() AND u.charged_debit IS NULL
               AND (u.position,u.endpoint,u.credential,u.scope_id,u.connection_id,
                    u.connection_revision,u.credential_revision)=($4,$5,$6,$7,$8,$9,$10)
               AND (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)
                  =(u.company_id,u.connection_id,u.connection_revision,u.credential_revision,u.endpoint)
               AND c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer'
               AND (actual.company_id,actual.id,actual.revision,actual.credential_revision,actual.endpoint_url)
                  =(u.company_id,$12,$13,$14,u.endpoint)
               AND actual.enabled AND actual.deleted_at IS NULL AND actual.auth_type='bearer'
             RETURNING r.turn_expires_at",
        )
        .bind(self.company.as_uuid())
        .bind(self.request)
        .bind(self.generation)
        .bind(i16::from(ordinal))
        .bind(endpoint)
        .bind(credential)
        .bind(reserved.scope)
        .bind(reserved.pin.connection)
        .bind(reserved.pin.revision)
        .bind(reserved.pin.credential_revision)
        .bind(id)
        .bind(position.pin.connection)
        .bind(position.pin.revision)
        .bind(position.pin.credential_revision)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(missing)?;
        sqlx::query(
            "INSERT INTO workflow_mcp_review_debits(endpoint,credential,id,discovery_company_id,
                discovery_connection_id,discovery_revision,discovery_credential_revision,expires_at,retain_until)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$8+interval '60 seconds')",
        )
        .bind(endpoint)
        .bind(credential)
        .bind(id)
        .bind(self.company.as_uuid())
        .bind(position.pin.connection)
        .bind(position.pin.revision)
        .bind(position.pin.credential_revision)
        .bind(expires)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ReviewSessionAdmission::Granted { id, expires })
    }

    pub(in crate::adapters::persistence) async fn finish(
        self,
        persistence: &PostgresPersistence,
    ) -> AppResult<()> {
        let mut tx = super::super::http::begin_http(persistence).await?;
        lock_request_keys(&mut tx, self.company, self.request).await?;
        let _deleted = sqlx::query(
            "DELETE FROM workflow_mcp_protected_requests WHERE (company_id,id,generation)=($1,$2,$3)",
        )
        .bind(self.company.as_uuid())
        .bind(self.request)
        .bind(self.generation)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        #[cfg(test)]
        super::super::super::meta_r49_observation::record(|| {
            super::super::super::meta_r49_observation::Evidence::Finished {
                turn: self.fixture_identity(),
                removed: _deleted.rows_affected(),
            }
        });
        Ok(())
    }
}
