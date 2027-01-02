use super::*;
use crate::application::workflow::activation::ActivationRequest;

#[derive(Clone, Copy)]
pub(in crate::adapters::persistence) struct Turn {
    pub scope: ActivationRequest,
    pub financial: Uuid,
    pub id: Uuid,
    pub size: i16,
}

pub(in crate::adapters::persistence) enum Admission {
    Granted(Turn),
    Deferred(DateTime<Utc>),
}

/// The exact unentered local job or the exact ready child wait on its completed park job.
#[derive(Clone, Copy)]
pub(in crate::adapters::persistence) struct LocalPosition {
    pub ordinal: i32,
    pub park: Option<Uuid>,
    pub child_wait: Option<Uuid>,
}

pub(in crate::adapters::persistence) async fn reserve(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: Turn,
) -> AppResult<Admission> {
    reserve_position(persistence, identity, pin, turn, None)
        .await?
        .ok_or_else(missing)
}

pub(in crate::adapters::persistence) async fn reserve_local(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: Turn,
    position: LocalPosition,
) -> AppResult<Option<Admission>> {
    reserve_position(persistence, identity, pin, turn, Some(position)).await
}

async fn reserve_position(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: Turn,
    position: Option<LocalPosition>,
) -> AppResult<Option<Admission>> {
    let endpoint = identity.endpoint.as_str();
    let credential = identity.credential.as_slice();
    let scope = turn.scope;
    joint::release_stale(persistence, identity).await?;
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    let bucket = lock_bucket(&mut tx, identity).await?;
    let ready: Option<(DateTime<Utc>, DateTime<Utc>)> = if let Some(position) = position {
        sqlx::query_as::<_, (DateTime<Utc>, Option<DateTime<Utc>>)>(
            "WITH clock AS MATERIALIZED (SELECT clock_timestamp() AS now)
             SELECT clock.now,workflow_mcp_local_guard_deadline($1,$2,$3,$4,$5,$10,$11,$12,clock.now)
             FROM clock JOIN background_tasks j
               ON (j.company_id,j.id,j.workflow_execution_id)=($1,$4,$3)
             JOIN company_mcp_connections c ON (c.company_id,c.id)=($1,$6)
             WHERE (c.revision,c.credential_revision,c.endpoint_url)=($7,$8,$9)
               AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer'
               AND (j.meta_financial_retry_at IS NULL OR j.meta_financial_retry_at<=clock.now)",
        )
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(scope.job.0).bind(turn.financial).bind(pin.connection).bind(pin.revision)
        .bind(pin.credential_revision).bind(endpoint).bind(position.ordinal).bind(position.park)
        .bind(position.child_wait).fetch_optional(&mut *tx).await?
        .and_then(|(now, deadline)| deadline.map(|deadline| (now, deadline)))
    } else {
        sqlx::query_as(
            "SELECT clock_timestamp(),r.deadline FROM workflow_runs r
         JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
         JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
         JOIN company_mcp_connections c ON (c.company_id,c.id)=(r.company_id,$6)
         WHERE (r.company_id,r.id,e.id,j.id,r.meta_financial_scope)=($1,$2,$3,$4,$5)
           AND (c.revision,c.credential_revision,c.endpoint_url)=($7,$8,$9)
           AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer'
           AND r.state IN ('queued','running') AND r.deadline>clock_timestamp()
           AND e.completed_at IS NULL AND j.status='pending' AND j.run_at<=clock_timestamp()
           AND j.retry_count<j.max_retries
           AND (j.meta_financial_retry_at IS NULL OR j.meta_financial_retry_at<=clock_timestamp())",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .bind(turn.financial)
        .bind(pin.connection)
        .bind(pin.revision)
        .bind(pin.credential_revision)
        .bind(endpoint)
        .fetch_optional(&mut *tx)
        .await?
    };
    let Some((now, deadline)) = ready else {
        tx.rollback().await?;
        return Ok(None);
    };
    let room = request::waiter_count(&mut tx, identity).await? < MAX_WAITERS;
    sqlx::query(
        "INSERT INTO workflow_mcp_review_tickets
             (endpoint,credential,company_id,run_id,execution_id,deadline,authority_job_id,
              authority_scope_id,authority_connection_id,authority_revision,authority_credential_revision,
              authority_size,position_ordinal,position_park,local_guard_wait_id)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15
         WHERE $16
         ON CONFLICT (endpoint,credential,company_id,run_id,execution_id) DO NOTHING",
    ).bind(endpoint).bind(credential).bind(scope.company.as_uuid()).bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid()).bind(deadline).bind(scope.job.0).bind(turn.financial)
        .bind(pin.connection).bind(pin.revision).bind(pin.credential_revision).bind(turn.size)
        .bind(position.map(|position| position.ordinal)).bind(position.and_then(|position| position.park))
        .bind(position.and_then(|position| position.child_wait)).bind(room).execute(&mut *tx).await?;
    let head = ready_head(
        &mut tx,
        identity,
        bucket.priority.map(|priority| priority.order),
    )
    .await?;
    let owned = (
        scope.company.as_uuid(),
        scope.run.as_uuid(),
        scope.execution.as_uuid(),
    );
    let mut granted = false;
    if head.is_some_and(|head| head.is_worker(owned)) && bucket.available(now, i64::from(turn.size))
    {
        granted = sqlx::query(
            "UPDATE workflow_mcp_review_tickets q
             SET turn_id=$6,turn_expires_at=least(deadline,$7::timestamptz+interval '40 seconds')
             WHERE (endpoint,credential,company_id,run_id,execution_id)=($1,$2,$3,$4,$5)
               AND turn_id IS NULL AND joint_order IS NULL
               AND (authority_job_id,authority_scope_id,authority_connection_id,
                   authority_revision,authority_credential_revision,authority_size)=($8,$9,$10,$11,$12,$13)
               AND (position_ordinal,position_park,local_guard_wait_id) IS NOT DISTINCT FROM ($14,$15,$16)
               AND ($14::integer IS NULL OR workflow_mcp_local_guard_ready(q,clock_timestamp()))",
        ).bind(endpoint).bind(credential).bind(owned.0).bind(owned.1).bind(owned.2)
            .bind(turn.id).bind(now).bind(scope.job.0).bind(turn.financial).bind(pin.connection)
            .bind(pin.revision).bind(pin.credential_revision).bind(turn.size)
            .bind(position.map(|position| position.ordinal)).bind(position.and_then(|position| position.park))
            .bind(position.and_then(|position| position.child_wait))
            .execute(&mut *tx).await?.rows_affected()==1;
    }
    let outcome = if granted {
        Admission::Granted(turn)
    } else {
        Admission::Deferred(bucket.wake_for(now, i64::from(turn.size))?)
    };
    tx.commit().await?;
    Ok(Some(outcome))
}

pub(in crate::adapters::persistence) async fn charge(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: Turn,
    purpose: i16,
) -> AppResult<(ReviewSessionAdmission, DateTime<Utc>)> {
    let scope = turn.scope;
    if scope.company.as_uuid() != pin.company {
        return Err(missing());
    }
    let endpoint = identity.endpoint.as_str();
    let credential = identity.credential.as_slice();
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    let bucket = lock_bucket(&mut tx, identity).await?;
    let now = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    if bucket.throttle.is_some_and(|until| until > now) {
        let until = bucket.wake(now)?;
        tx.commit().await?;
        return Ok((ReviewSessionAdmission::Deferred(until), now));
    }
    let expires: DateTime<Utc> = sqlx::query_scalar(
        "UPDATE workflow_mcp_review_tickets q
         SET authority_used=authority_used+1
         WHERE (endpoint,credential,company_id,run_id,execution_id)=($1,$2,$3,$4,$5)
           AND (turn_id,authority_job_id,authority_scope_id,authority_connection_id,
                authority_revision,authority_credential_revision,authority_size)=($6,$7,$8,$9,$10,$11,$12)
           AND turn_expires_at>$13 AND authority_used=$14 AND authority_used<authority_size
           AND (joint_order IS NOT NULL OR authority_size<>1 OR workflow_mcp_local_guard_ready(q,$13))
           AND EXISTS(SELECT FROM company_mcp_connections c
               WHERE (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)=($3,$9,$10,$11,$1)
                 AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer')
         RETURNING turn_expires_at",
    ).bind(endpoint).bind(credential).bind(scope.company.as_uuid()).bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid()).bind(turn.id).bind(scope.job.0).bind(turn.financial)
        .bind(pin.connection).bind(pin.revision).bind(pin.credential_revision).bind(turn.size)
        .bind(now).bind(purpose)
        .fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_mcp_review_debits(endpoint,credential,id,discovery_company_id,discovery_connection_id,
                    discovery_revision,discovery_credential_revision,expires_at,retain_until,
                    origin_turn,origin_purpose)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$8+interval '60 seconds',$9,$10)",
    ).bind(endpoint).bind(credential).bind(id).bind(pin.company).bind(pin.connection)
        .bind(pin.revision).bind(pin.credential_revision).bind(expires).bind(turn.id).bind(purpose).execute(&mut *tx).await?;
    tx.commit().await?;
    #[cfg(test)]
    super::super::super::meta_r49_observation::worker_authority(
        identity, pin, turn, purpose, id, expires,
    );
    Ok((ReviewSessionAdmission::Granted { id, expires }, now))
}

/// Remove only the unused model ticket at the exact ineligible protected frontier.
pub(in crate::adapters::persistence) async fn retire_model_wait(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: Turn,
    position: (i32, Option<Uuid>),
) -> AppResult<()> {
    use super::super::super::{
        action_authority, lease, meta_financial, meta_financial_park, token_budget,
    };

    let scope = turn.scope;
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    let exists: Option<bool> = sqlx::query_scalar(
        "SELECT true FROM workflow_mcp_review_limits WHERE (endpoint,credential)=($1,$2) FOR UPDATE",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice()).fetch_optional(&mut *tx).await?;
    if exists.is_none() {
        return Ok(());
    }
    let prefix = action_authority::prelock_live_on(
        &mut tx,
        crate::application::workflow::actions::ActionScope {
            company: scope.company,
            run: scope.run,
            execution: scope.execution,
        },
        None,
    )
    .await?;
    if prefix.actor.is_none()
        || lease::lock_scope(&mut tx, scope, std::time::Duration::from_secs(5))
            .await?
            .is_none()
        || !meta_financial_park::StartWitness::read_on(
            &mut tx,
            scope,
            turn.financial,
            meta_financial_park::Kind::ModelUnentered,
        )
        .await?
        .is_some_and(|witness| (witness.ordinal, witness.park) == position)
        || !meta_financial::local_live_read(&mut tx, scope.company, turn.financial).await?
        || !token_budget::lock_scope(&mut tx, scope)
            .await?
            .protected_refusal
    {
        return Ok(());
    }
    sqlx::query("DELETE FROM workflow_mcp_review_tickets AS ticket
        USING company_mcp_connections AS connection, workflow_runs AS owner
        WHERE (ticket.endpoint,ticket.credential,ticket.company_id,ticket.run_id,ticket.execution_id,
               ticket.authority_job_id,ticket.authority_scope_id) = ($1,$2,$3,$4,$5,$6,$7)
          AND (ticket.authority_connection_id,ticket.authority_revision,ticket.authority_credential_revision,ticket.authority_size)=($8,$9,$10,4)
          AND ticket.turn_id IS NULL AND ticket.authority_used=0 AND ticket.joint_order IS NULL
          AND ticket.position_ordinal IS NULL AND ticket.local_guard_wait_id IS NULL
          AND (connection.company_id,connection.id,connection.revision,connection.credential_revision,connection.endpoint_url)
            =($3,$8,$9,$10,$1) AND connection.enabled AND connection.deleted_at IS NULL AND connection.auth_type='bearer'
          AND (owner.company_id,owner.id,owner.meta_financial_scope,owner.deadline) = ($3,$4,$7,ticket.deadline)")
        .bind(identity.endpoint.as_str()).bind(identity.credential.as_slice()).bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(scope.job.0).bind(turn.financial)
        .bind(pin.connection).bind(pin.revision).bind(pin.credential_revision).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(in crate::adapters::persistence) async fn finish(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    turn: Turn,
) -> AppResult<()> {
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    lock_bucket(&mut tx, identity).await?;
    sqlx::query(
        "DELETE FROM workflow_mcp_review_tickets
         WHERE (endpoint,credential,company_id,run_id,execution_id,authority_job_id,turn_id)=($1,$2,$3,$4,$5,$6,$7)",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice())
        .bind(turn.scope.company.as_uuid()).bind(turn.scope.run.as_uuid())
        .bind(turn.scope.execution.as_uuid()).bind(turn.scope.job.0).bind(turn.id)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(in crate::adapters::persistence) async fn rearm(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    turn: Turn,
) -> AppResult<()> {
    let mut tx = super::super::super::http::begin_http(persistence).await?;
    lock_bucket(&mut tx, identity).await?;
    let scope = turn.scope;
    sqlx::query(
        "UPDATE workflow_mcp_review_tickets q SET turn_id=NULL,turn_expires_at=NULL,authority_used=0
         WHERE (q.endpoint,q.credential,q.company_id,q.run_id,q.execution_id,q.authority_job_id,q.turn_id)=
             ($1,$2,$3,$4,$5,$6,$7)
           AND q.joint_order IS NULL
           AND CASE WHEN q.authority_size=1 THEN workflow_mcp_local_guard_ready(q,clock_timestamp())
                    ELSE EXISTS(SELECT FROM background_tasks j WHERE (j.company_id,j.id,j.workflow_execution_id)=
                         (q.company_id,q.authority_job_id,q.execution_id) AND j.status='pending') END",
    )
    .bind(identity.endpoint.as_str()).bind(identity.credential.as_slice())
    .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
    .bind(scope.job.0).bind(turn.id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(in crate::adapters::persistence) async fn check_live(
    persistence: &PostgresPersistence,
    identity: &ReviewSessionIdentity,
    turn: Turn,
    purpose: i16,
) -> AppResult<bool> {
    let scope = turn.scope;
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_mcp_review_tickets q
         JOIN background_tasks j ON (j.company_id,j.id,j.workflow_execution_id)=
             (q.company_id,q.authority_job_id,q.execution_id)
         JOIN workflow_runs r ON (r.company_id,r.id)=(q.company_id,q.run_id)
         WHERE (q.endpoint,q.credential,q.company_id,q.run_id,q.execution_id,q.turn_id,q.authority_job_id)
             =($1,$2,$3,$4,$5,$6,$7)
           AND q.authority_used=$8+1 AND q.turn_expires_at>clock_timestamp()
           AND CASE WHEN q.joint_order IS NULL AND q.authority_size=1
                THEN workflow_mcp_local_guard_ready(q,clock_timestamp())
                ELSE (j.status='pending' OR (j.status='processing' AND j.execution_generation=q.turn_id
                       AND j.lock_expires_at>clock_timestamp()))
                  AND r.deadline>clock_timestamp() AND r.state IN ('queued','running')
                  AND r.meta_financial_scope=q.authority_scope_id END)",
    )
    .bind(identity.endpoint.as_str()).bind(identity.credential.as_slice())
    .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
    .bind(turn.id).bind(scope.job.0).bind(purpose)
    .fetch_one(persistence.pool()).await.map_err(Into::into)
}

/// Verify the paid local check inside the normal transition without taking quota locks.
pub(in crate::adapters::persistence) async fn local_check_on(
    db: &mut PgConnection,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: Turn,
) -> AppResult<bool> {
    let scope = turn.scope;
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_mcp_review_tickets q
         WHERE (q.endpoint,q.credential,q.company_id,q.run_id,q.execution_id,q.turn_id,q.authority_job_id)
                     =($1,$2,$3,$4,$5,$6,$7)
           AND (q.authority_scope_id,q.authority_connection_id,q.authority_revision,q.authority_credential_revision)
                     =($8,$9,$10,$11)
           AND q.authority_used=1 AND q.turn_expires_at>clock_timestamp()
           AND workflow_mcp_local_guard_ready(q,clock_timestamp()))",
    ).bind(identity.endpoint.as_str()).bind(identity.credential.as_slice())
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(turn.id).bind(scope.job.0).bind(turn.financial).bind(pin.connection)
        .bind(pin.revision).bind(pin.credential_revision).fetch_one(db).await.map_err(Into::into)
}
