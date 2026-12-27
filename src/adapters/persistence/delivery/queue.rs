//! The delivery queue protocol in SQL: one atomic claim, and one fenced write per transition.
//!
//! Every statement below names the claiming execution in its `WHERE` clause. That is the whole
//! protocol: a run whose lease was reaped and re-claimed by someone else finds every write it
//! attempts affecting zero rows, and reports `LeaseLost` rather than overwriting the replacement
//! execution's result.
//!
//! The parent delivery is the only leased object. Part transitions join back to the parent and
//! re-check that same execution, so a part is never independently claimable -- which is what keeps
//! a multi-part send from growing a second ownership state machine for one provider call.

use std::{str::FromStr, time::Duration};

use async_trait::async_trait;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    DeliveryDb, attempt_failed_set,
    cancellation::{
        HeldDelivery, cancel_held_delivery_on, lock_held_delivery_on, settle_cancelled_on,
        settle_stranded_cancellations_on,
    },
    claimable_statuses_sql,
    enqueue::{insert_standalone_delivery_on, load_parts_on},
    qualified_delivery_columns, retry_delay_sql, sql_status_list,
};
use crate::{
    adapters::persistence::{
        PostgresPersistence,
        workflow::message::receipts::{
            WorkflowDeliveryAdmission, reopen_proof_expired_on, workflow_delivery_admission_on,
        },
    },
    app_error::{AppError, AppResult},
    entities::transport::{
        DeliveryId, DeliveryPartId, DeliveryPartStatus, DeliveryStatus, ExternalMessageKey,
        FailureClass, aggregate_parent_status,
    },
    transport::{
        ClaimedDelivery, DeliveryCreation, DeliveryFailure, DeliveryOutcome, DeliveryQueue,
        DeliveryReaping, Disposition, ExecutionLease, NewStandaloneDelivery, PartResult,
        PartTransition, StandaloneDeliveryEnqueuer, WorkerId,
    },
};

#[async_trait]
impl StandaloneDeliveryEnqueuer for PostgresPersistence {
    async fn enqueue_standalone_delivery(
        &self,
        delivery: NewStandaloneDelivery,
    ) -> AppResult<DeliveryCreation> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        let created = insert_standalone_delivery_on(&mut tx, &delivery).await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(created)
    }
}

#[async_trait]
impl DeliveryQueue for PostgresPersistence {
    async fn dispatch_boundary(
        &self,
        fence: &ExecutionLease<DeliveryId>,
    ) -> AppResult<crate::transport::queue::DeliveryBoundary> {
        super::sandbox::dispatch_boundary(self, fence).await
    }

    async fn claim_deliveries(
        &self,
        owner: WorkerId,
        lease_for: Duration,
        limit: i64,
    ) -> AppResult<Vec<ClaimedDelivery>> {
        let lease_seconds = i64::try_from(lease_for.as_secs()).unwrap_or(i64::MAX);
        let claimable = claimable_statuses_sql();
        let sending = DeliveryStatus::Sending.as_str();
        let delivered = DeliveryStatus::Delivered.as_str();

        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        // One `UPDATE ... FROM (SELECT ... FOR UPDATE SKIP LOCKED)`, ordered by `(available_at,
        // id)` so two claimants never contend for the same row and neither starves. Global rather
        // than tenant-scoped, because that is what a worker is; fairness across tenants is the
        // scheduling decision the worker makes with what it is given.
        //
        // The dependency arm is what stops a mirror overtaking the root it threads under: a row
        // whose predecessor is not yet delivered is simply not claimable. A predecessor that has
        // gone terminal is not skipped for ever either -- `reap_expired_deliveries` dead-letters
        // its descendants with a typed causal reason.
        //
        // `message_deliveries_cancellation_check` already makes a cancelled row unclaimable; the
        // predicate is repeated so the claim states the rule it depends on.
        let rows = sqlx::query_as::<_, DeliveryDb>(&format!(
            r#"WITH claimable AS (
                   SELECT delivery.id
                     FROM message_deliveries AS delivery
                    WHERE delivery.status IN ({claimable})
                      AND delivery.cancellation_requested_at IS NULL
                      AND delivery.available_at <= CURRENT_TIMESTAMP
                      AND (
                          delivery.depends_on_delivery_id IS NULL
                          OR EXISTS (
                              SELECT 1 FROM message_deliveries AS dependency
                               WHERE dependency.id = delivery.depends_on_delivery_id
                                 AND dependency.status IN ('{delivered}', 'sandbox_intercepted')
                          )
                      )
                    ORDER BY delivery.available_at, delivery.id
                      FOR UPDATE SKIP LOCKED
                    LIMIT $1
               )
               UPDATE message_deliveries AS delivery
                  SET status = '{sending}',
                      execution_id = gen_random_uuid(),
                      owner_worker_id = $2,
                      locked_at = CURRENT_TIMESTAMP,
                      lock_expires_at = CURRENT_TIMESTAMP + make_interval(secs => $3::double precision),
                      updated_at = CURRENT_TIMESTAMP
                 FROM claimable
                WHERE delivery.id = claimable.id
             RETURNING {returning}"#,
            returning = qualified_delivery_columns("delivery"),
        ))
        .bind(limit)
        .bind(owner.as_uuid())
        .bind(lease_seconds as f64)
        .fetch_all(&mut *tx)
        .await
        .map_err(AppError::from)?;

        let mut claimed = Vec::with_capacity(rows.len());
        for row in rows {
            let lease = row.lease().ok_or_else(|| {
                AppError::Internal(format!(
                    "Delivery {} was claimed but carries no lease",
                    row.id
                ))
            })?;
            let parts = load_parts_on(&mut tx, lease.row).await?;
            claimed.push(ClaimedDelivery {
                lease,
                record: row.record()?,
                parts: parts
                    .iter()
                    .map(super::PartDb::stored)
                    .collect::<AppResult<Vec<_>>>()?,
            });
        }
        tx.commit().await.map_err(AppError::from)?;
        Ok(claimed)
    }

    async fn renew_delivery_leases(
        &self,
        fences: &[ExecutionLease<DeliveryId>],
        lease_for: Duration,
    ) -> AppResult<Vec<DeliveryId>> {
        if fences.is_empty() {
            return Ok(Vec::new());
        }
        let sending = DeliveryStatus::Sending.as_str();
        let rows: Vec<Uuid> = fences.iter().map(|fence| fence.row.as_uuid()).collect();
        let executions: Vec<Uuid> = fences
            .iter()
            .map(|fence| fence.execution.as_uuid())
            .collect();
        let owners: Vec<Uuid> = fences.iter().map(|fence| fence.owner.as_uuid()).collect();
        // The rows are locked in id order before any is written, not in the order the worker
        // listed them; and only a live lease is extended -- a lapsed one belongs to the reaper.
        let renewed: Vec<Uuid> = sqlx::query_scalar(&format!(
            r#"WITH held AS (
                   SELECT delivery.id
                     FROM message_deliveries AS delivery
                     JOIN UNNEST($1::uuid[], $2::uuid[], $3::uuid[])
                          AS fence(id, execution_id, owner_worker_id)
                       ON fence.id = delivery.id
                      AND fence.execution_id = delivery.execution_id
                      AND fence.owner_worker_id = delivery.owner_worker_id
                    WHERE delivery.status = '{sending}'
                      AND delivery.lock_expires_at > CURRENT_TIMESTAMP
                    ORDER BY delivery.id
                      FOR UPDATE OF delivery
               )
               UPDATE message_deliveries AS delivery
                  SET lock_expires_at = CURRENT_TIMESTAMP
                          + make_interval(secs => $4::double precision),
                      updated_at = CURRENT_TIMESTAMP
                 FROM held
                WHERE delivery.id = held.id
            RETURNING delivery.id"#
        ))
        .bind(&rows)
        .bind(&executions)
        .bind(&owners)
        .bind(lease_for.as_secs_f64())
        .fetch_all(&self.pool)
        .await
        .map_err(AppError::from)?;
        Ok(renewed.into_iter().map(DeliveryId::new).collect())
    }

    async fn begin_part(
        &self,
        fence: &ExecutionLease<DeliveryId>,
        part_id: DeliveryPartId,
    ) -> AppResult<DeliveryOutcome> {
        let sending_part = DeliveryPartStatus::Sending.as_str();
        let claimable_part =
            sql_part_list(&[DeliveryPartStatus::Prepared, DeliveryPartStatus::Retryable]);
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        // A workflow-linked delivery rechecks the run, its actor's current authority and the
        // recipient first, in the company -> run -> parent order the workflow side takes.
        let admission =
            workflow_delivery_admission_on(&mut tx, self.app_domain(), fence.row.as_uuid()).await?;
        // The parent's row lock first. A cancellation that won it has already recorded its
        // intent, and no further provider request may start; one that has not yet won it waits
        // for this commit and then reports the part as potentially sent.
        match lock_held_delivery_on(&mut tx, fence).await? {
            HeldDelivery::Lost => {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(DeliveryOutcome::LeaseLost);
            }
            HeldDelivery::Cancelled(reason) => {
                let outcome = settle_cancelled_on(&mut tx, fence, reason, None).await?;
                tx.commit().await.map_err(AppError::from)?;
                return Ok(outcome);
            }
            HeldDelivery::Live => {}
        }
        match admission {
            WorkflowDeliveryAdmission::NotWorkflow => {}
            // Refused before any provider entry: the unsent work is cancelled and settled.
            WorkflowDeliveryAdmission::Refuse(reason) => {
                cancel_held_delivery_on(&mut tx, fence.row.as_uuid(), reason).await?;
                let outcome = settle_cancelled_on(&mut tx, fence, reason, None).await?;
                tx.commit().await.map_err(AppError::from)?;
                return Ok(outcome);
            }
            WorkflowDeliveryAdmission::Proceed => {
                if reopen_proof_expired_on(&mut tx, fence.row.as_uuid(), part_id.as_uuid()).await? {
                    let outcome = expire_reopened_part_on(&mut tx, fence, part_id).await?;
                    // Roll back rather than partially apply, as `complete_part` does.
                    if outcome == DeliveryOutcome::LeaseLost {
                        tx.rollback().await.map_err(AppError::from)?;
                    } else {
                        tx.commit().await.map_err(AppError::from)?;
                    }
                    return Ok(outcome);
                }
            }
        }
        // Joined to the parent and fenced on its execution: the part has no lease of its own, so
        // "may I send this?" is answered entirely by whether this run still owns the delivery.
        let result = sqlx::query(&format!(
            r#"UPDATE message_delivery_parts AS part
                  SET status = '{sending_part}',
                      attempt_count = part.attempt_count + 1,
                      request_started_at = CURRENT_TIMESTAMP,
                      updated_at = CURRENT_TIMESTAMP
                 FROM message_deliveries AS delivery
                WHERE part.id = $1 AND part.delivery_id = delivery.id
                  AND part.status IN ({claimable_part})
                  AND public.company_is_production(delivery.company_id)
                  AND {live_fence}"#,
            live_fence = live_fence_sql(),
        ))
        .bind(part_id.as_uuid())
        .bind(fence.row.as_uuid())
        .bind(fence.execution.as_uuid())
        .bind(fence.owner.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(AppError::from)?;

        if result.rows_affected() == 1 {
            tx.commit().await.map_err(AppError::from)?;
            return Ok(DeliveryOutcome::Applied(DeliveryStatus::Sending));
        }
        tx.rollback().await.map_err(AppError::from)?;
        Ok(DeliveryOutcome::LeaseLost)
    }

    async fn complete_part(&self, result: PartResult<'_>) -> AppResult<DeliveryOutcome> {
        let transition = PartTransition::of(result.outcome);
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        // Parent before part, the order `begin_part` and a cancellation take. What the provider
        // said is recorded either way: a cancellation cannot recall a request already made.
        let held = lock_held_delivery_on(&mut tx, result.fence).await?;
        if held == HeldDelivery::Lost {
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(DeliveryOutcome::LeaseLost);
        }

        let part_index: Option<i32> = sqlx::query_scalar(&format!(
            r#"UPDATE message_delivery_parts AS part
                  SET status = $5,
                      provider_message_key = COALESCE($6, part.provider_message_key),
                      last_error_class = $7,
                      last_error_detail = $8,
                      delivered_at = CASE WHEN $5 = '{delivered_part}'
                                          THEN CURRENT_TIMESTAMP ELSE NULL END,
                      updated_at = CURRENT_TIMESTAMP
                 FROM message_deliveries AS delivery
                WHERE part.id = $1 AND part.delivery_id = delivery.id
                  AND part.status = '{sending_part}'
                  AND {own_fence}
            RETURNING part.part_index"#,
            delivered_part = DeliveryPartStatus::Delivered.as_str(),
            sending_part = DeliveryPartStatus::Sending.as_str(),
            own_fence = own_fence_sql(),
        ))
        .bind(result.part_id.as_uuid())
        .bind(result.fence.row.as_uuid())
        .bind(result.fence.execution.as_uuid())
        .bind(result.fence.owner.as_uuid())
        .bind(transition.status.as_str())
        .bind(
            transition
                .provider_key
                .as_ref()
                .map(|key| key.as_str().to_string()),
        )
        .bind(transition.class.map(|class| class.as_str()))
        .bind(transition.detail.as_ref().map(|detail| detail.as_str()))
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::from)?;

        let Some(part_index) = part_index else {
            // Either this run no longer owns the delivery, the part is not one of its own, or the
            // part already took its first outcome: a duplicate callback changes nothing.
            // Rolled back rather than partially applied: the replacement execution owns the
            // outcome now, and this run's provider call is that execution's problem to reconcile.
            tx.rollback().await.map_err(AppError::from)?;
            return Ok(DeliveryOutcome::LeaseLost);
        };

        if transition.status == DeliveryPartStatus::Delivered
            && let Some(key) = transition.provider_key.as_ref()
        {
            map_delivered_key_on(&mut tx, result.fence.row.as_uuid(), key).await?;
            if part_index == 0 {
                record_prompt_delivery_on(&mut tx, result.fence.row.as_uuid(), key).await?;
            }
        }

        let outcome = match held {
            HeldDelivery::Cancelled(reason) => {
                settle_cancelled_on(&mut tx, result.fence, reason, Some(&transition)).await?
            }
            HeldDelivery::Live | HeldDelivery::Lost => {
                aggregate_parent_on(&mut tx, result.fence, &transition).await?
            }
        };
        tx.commit().await.map_err(AppError::from)?;
        Ok(outcome)
    }

    async fn fail_delivery(&self, failure: DeliveryFailure<'_>) -> AppResult<DeliveryOutcome> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        // A cancelled delivery that failed before its provider spoke is known unsent: it is
        // settled as superseded, never charged back into the retry queue.
        match lock_held_delivery_on(&mut tx, failure.fence).await? {
            HeldDelivery::Lost => {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(DeliveryOutcome::LeaseLost);
            }
            HeldDelivery::Cancelled(reason) => {
                let outcome = settle_cancelled_on(&mut tx, failure.fence, reason, None).await?;
                tx.commit().await.map_err(AppError::from)?;
                return Ok(outcome);
            }
            HeldDelivery::Live => {}
        }
        let sql = match failure.disposition {
            // A payload that will not decode, or a dependency that can never land, comes out the
            // same way on the fifth attempt as on the first. Going terminal now rather than after
            // five backoffs is what keeps a poison row from occupying a claim slot for an hour.
            Disposition::Terminal => format!(
                r#"UPDATE message_deliveries
                      SET status = '{dead}',
                          attempt_count = LEAST(attempt_count + 1, max_attempts),
                          last_error_class = $4, last_error_detail = $5,
                          execution_id = NULL, owner_worker_id = NULL,
                          locked_at = NULL, lock_expires_at = NULL,
                          updated_at = CURRENT_TIMESTAMP
                    WHERE {fence}
                RETURNING status"#,
                dead = DeliveryStatus::DeadLetter.as_str(),
                fence = own_row_fence_sql(),
            ),
            // Whether this lands in `retryable` or in `dead_letter` depends on the attempt count
            // the statement itself increments, so the status comes back from `RETURNING` rather
            // than being predicted here and read back in a second round trip.
            Disposition::Retry => format!(
                "UPDATE message_deliveries {set} WHERE {fence} RETURNING status",
                set = attempt_failed_set("$4", "$5"),
                fence = own_row_fence_sql(),
            ),
        };

        let settled: Option<String> = sqlx::query_scalar(&sql)
            .bind(failure.fence.row.as_uuid())
            .bind(failure.fence.execution.as_uuid())
            .bind(failure.fence.owner.as_uuid())
            .bind(failure.class.as_str())
            .bind(failure.detail.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(AppError::from)?;
        tx.commit().await.map_err(AppError::from)?;

        let Some(settled) = settled else {
            return Ok(DeliveryOutcome::LeaseLost);
        };
        Ok(DeliveryOutcome::Applied(
            DeliveryStatus::from_str(&settled)
                .map_err(|error| AppError::Internal(error.to_string()))?,
        ))
    }

    async fn release_delivery(
        &self,
        fence: &ExecutionLease<DeliveryId>,
    ) -> AppResult<DeliveryOutcome> {
        // No attempt is charged and no backoff applied: nothing was sent, so the honest state is
        // "claimable again, now". A shutdown that instead let the lease lapse would strand this
        // row for a full lease period *and* charge it for the privilege.
        //
        // Valid only while no provider request has started, which the caller guarantees by
        // reaching this before `begin_part` -- and `begin_part` is what stamps
        // `request_started_at`, so a part in `sending` is by construction a request that went out.
        // The delivery worker's shutdown path awaits such a call and records its real outcome
        // instead of releasing.
        //
        // A cancelled delivery is not released: handing it back would make it claimable again. It
        // is settled with what its parts prove instead.
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        match lock_held_delivery_on(&mut tx, fence).await? {
            HeldDelivery::Lost => {
                tx.rollback().await.map_err(AppError::from)?;
                return Ok(DeliveryOutcome::LeaseLost);
            }
            HeldDelivery::Cancelled(reason) => {
                let outcome = settle_cancelled_on(&mut tx, fence, reason, None).await?;
                tx.commit().await.map_err(AppError::from)?;
                return Ok(outcome);
            }
            HeldDelivery::Live => {}
        }
        let result = sqlx::query(&format!(
            r#"UPDATE message_deliveries
                  SET status = '{pending}',
                      execution_id = NULL, owner_worker_id = NULL,
                      locked_at = NULL, lock_expires_at = NULL,
                      updated_at = CURRENT_TIMESTAMP
                WHERE {fence}"#,
            pending = DeliveryStatus::Pending.as_str(),
            fence = own_row_fence_sql(),
        ))
        .bind(fence.row.as_uuid())
        .bind(fence.execution.as_uuid())
        .bind(fence.owner.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(AppError::from)?;
        tx.commit().await.map_err(AppError::from)?;

        if result.rows_affected() != 1 {
            return Ok(DeliveryOutcome::LeaseLost);
        }
        Ok(DeliveryOutcome::Applied(DeliveryStatus::Pending))
    }

    async fn census_stuck_deliveries(
        &self,
        overdue_after: Duration,
    ) -> AppResult<crate::entities::stuck_work::StuckWorkCensus> {
        // One sequential pass with FILTER over the whole table, as the census has always made:
        // it runs once per reap, and no index serves all three statuses at once.
        let (dead_lettered, overdue, unconfirmed): (i64, i64, i64) = sqlx::query_as(
            r#"SELECT count(*) FILTER (WHERE status = 'dead_letter'),
                      count(*) FILTER (
                          WHERE status IN ('pending', 'retryable')
                            AND available_at < CURRENT_TIMESTAMP - $1::interval
                      ),
                      -- Nothing retries these: an ambiguous provider outcome is exactly what must
                      -- not be re-sent, so they stay until a reconciler or a human clears them.
                      count(*) FILTER (WHERE status = 'outcome_unknown')
               FROM message_deliveries"#,
        )
        .bind(
            sqlx::postgres::types::PgInterval::try_from(overdue_after).map_err(|error| {
                AppError::Internal(format!("Invalid delivery-overdue threshold: {error}"))
            })?,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(AppError::from)?;
        Ok(crate::entities::stuck_work::StuckWorkCensus {
            delivery_dead_lettered: dead_lettered,
            delivery_overdue: overdue,
            delivery_unconfirmed: unconfirmed,
        })
    }

    async fn reap_expired_deliveries(&self) -> AppResult<DeliveryReaping> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        let leases_expired = reap_expired_leases_on(&mut tx).await?;
        let dependencies_orphaned = orphan_stuck_dependents_on(&mut tx).await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(DeliveryReaping {
            leases_expired,
            dependencies_orphaned,
        })
    }
}

/// Re-derive the parent's status from its parts, still fenced on the same execution.
///
/// The rule itself is [`aggregate_parent_status`], in the domain, applied to the statuses this
/// transaction has just written. Deliberately read-then-decide-then-write rather than expressed as
/// a SQL `CASE`: "a parent is delivered only when every part is, one ambiguous part holds it, one
/// dead part poisons it" is a domain decision with unit tests, and a second copy of it in SQL is
/// how the two answer differently for a three-part send.
async fn aggregate_parent_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: &ExecutionLease<DeliveryId>,
    transition: &PartTransition,
) -> AppResult<DeliveryOutcome> {
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM message_delivery_parts WHERE delivery_id = $1 ORDER BY part_index",
    )
    .bind(fence.row.as_uuid())
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?;

    let statuses = stored
        .iter()
        .map(|status| {
            DeliveryPartStatus::from_str(status)
                .map_err(|error| AppError::Internal(error.to_string()))
        })
        .collect::<AppResult<Vec<_>>>()?;

    // The delivery keeps its lease while this run can still make progress: a part already in
    // flight, or a part that succeeded with others still to send. Settling here instead would
    // release the claim in the middle of a multi-part send, and the next claimant would resume it
    // as if the run had crashed.
    let more_to_send = statuses.iter().any(|status| status.is_unfinished());
    if statuses.contains(&DeliveryPartStatus::Sending)
        || (transition.status == DeliveryPartStatus::Delivered && more_to_send)
    {
        return Ok(DeliveryOutcome::Applied(DeliveryStatus::Sending));
    }

    let target = aggregate_parent_status(&statuses);
    let applied = match target {
        DeliveryStatus::Retryable => retry_parent_on(tx, fence, transition).await?,
        _ => settle_parent_on(tx, fence, target, transition).await?,
    };
    if !applied {
        return Ok(DeliveryOutcome::LeaseLost);
    }
    Ok(DeliveryOutcome::Applied(target))
}

/// The parent has unfinished parts and its lease is done: count the attempt, back off, come back.
///
/// A provider that named its own deadline overrides the computed backoff and is not charged an
/// attempt -- being rate-limited is not a failure of this delivery, and spending its retry budget
/// on a busy hour leaves nothing for a real fault.
async fn retry_parent_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: &ExecutionLease<DeliveryId>,
    transition: &PartTransition,
) -> AppResult<bool> {
    let class = transition.class.map(FailureClass::as_str);
    let detail = transition.detail.as_ref().map(|detail| detail.as_str());

    let sql = match (transition.consumes_attempt, transition.retry_after) {
        (true, _) => format!(
            "UPDATE message_deliveries {set} WHERE {fence}",
            set = attempt_failed_set("$4", "$5"),
            fence = own_row_fence_sql(),
        ),
        (false, retry_after) => {
            // Either the provider named a deadline, or nothing about this attempt was chargeable.
            // Both come back without spending an attempt; the delay is the provider's when it gave
            // one and the ordinary backoff otherwise.
            let delay = match retry_after {
                Some(_) => "make_interval(secs => $6::double precision)".to_string(),
                None => retry_delay_sql("attempt_count"),
            };
            format!(
                r#"UPDATE message_deliveries
                      SET status = '{retryable}',
                          last_error_class = $4, last_error_detail = $5,
                          available_at = CURRENT_TIMESTAMP + {delay},
                          execution_id = NULL, owner_worker_id = NULL,
                          locked_at = NULL, lock_expires_at = NULL,
                          updated_at = CURRENT_TIMESTAMP
                    WHERE {fence}"#,
                retryable = DeliveryStatus::Retryable.as_str(),
                fence = own_row_fence_sql(),
            )
        }
    };

    let mut query = sqlx::query(&sql)
        .bind(fence.row.as_uuid())
        .bind(fence.execution.as_uuid())
        .bind(fence.owner.as_uuid())
        .bind(class)
        .bind(detail);
    if !transition.consumes_attempt
        && let Some(retry_after) = transition.retry_after
    {
        query = query.bind(retry_after.as_secs_f64());
    }
    Ok(query
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?
        .rows_affected()
        == 1)
}

/// Maps a delivered part's provider key to the message it carried, in the destination binding,
/// so a reply that quotes the posted copy (a Slack thread reply, a Teams channel reply, an email
/// `In-Reply-To`) resolves to the same canonical thread (finding 01 #4). Egress reports keys in
/// the destination ingress's own form, so the stored key is the one such a reply carries. A
/// delivery with no destination binding or no message maps nothing; an existing mapping is kept.
pub(super) async fn map_delivered_key_on(
    tx: &mut Transaction<'_, Postgres>,
    delivery_id: Uuid,
    key: &ExternalMessageKey,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO external_messages
               (id, company_id, binding_id, external_message_key, message_id)
           SELECT $1, delivery.company_id, delivery.destination_binding_id, $3, delivery.message_id
             FROM message_deliveries AS delivery
            WHERE delivery.id = $2
              AND delivery.destination_binding_id IS NOT NULL
              AND delivery.message_id IS NOT NULL
           ON CONFLICT (binding_id, external_message_key) DO NOTHING"#,
    )
    .bind(Uuid::new_v4())
    .bind(delivery_id)
    .bind(key.as_str())
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

/// Records the `interactive_prompt_deliveries` row for an interactive card delivery when its first
/// part transitions to `delivered`, in the same transaction as `map_delivered_key_on`. A delivery
/// with no pending prompt row is a no-op; `DO NOTHING` prevents overwriting an already-settled row.
pub(super) async fn record_prompt_delivery_on(
    tx: &mut Transaction<'_, Postgres>,
    delivery_id: Uuid,
    key: &ExternalMessageKey,
) -> AppResult<()> {
    sqlx::query(
        r#"INSERT INTO interactive_prompt_deliveries (
               company_id, prompt_id, binding_id, transport, prompt_kind,
               decision_id, expected_revision, expected_artifact,
               external_thread_key, external_message_key, status
           )
           SELECT pending.company_id, pending.prompt_id, pending.binding_id, pending.transport,
                  pending.prompt_kind, pending.decision_id, pending.expected_revision,
                  pending.expected_artifact, pending.external_thread_key, $2, 'active'
             FROM message_delivery_interactive_prompts AS pending
            WHERE pending.delivery_id = $1
           ON CONFLICT (company_id, prompt_id, binding_id) DO NOTHING"#,
    )
    .bind(delivery_id)
    .bind(key.as_str())
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

/// The parent has reached a terminal state: delivered, ambiguous, or poisoned.
async fn settle_parent_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: &ExecutionLease<DeliveryId>,
    target: DeliveryStatus,
    transition: &PartTransition,
) -> AppResult<bool> {
    let delivered = DeliveryStatus::Delivered.as_str();
    // An attempt is charged for every terminal outcome except success, so a dead letter's attempt
    // ledger reads as the number of provider calls it actually cost.
    let attempt = if transition.consumes_attempt {
        "LEAST(attempt_count + 1, max_attempts)"
    } else {
        "attempt_count"
    };
    let result = sqlx::query(&format!(
        r#"UPDATE message_deliveries
              SET status = $4,
                  attempt_count = {attempt},
                  last_error_class = $5, last_error_detail = $6,
                  delivered_at = CASE WHEN $4 = '{delivered}'
                                      THEN CURRENT_TIMESTAMP ELSE NULL END,
                  execution_id = NULL, owner_worker_id = NULL,
                  locked_at = NULL, lock_expires_at = NULL,
                  updated_at = CURRENT_TIMESTAMP
            WHERE {fence}"#,
        fence = own_row_fence_sql(),
    ))
    .bind(fence.row.as_uuid())
    .bind(fence.execution.as_uuid())
    .bind(fence.owner.as_uuid())
    .bind(target.as_str())
    .bind(transition.class.map(FailureClass::as_str))
    .bind(transition.detail.as_ref().map(|detail| detail.as_str()))
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(result.rows_affected() == 1)
}

/// End every claim whose lease ran out, charging each an attempt.
///
/// No worker guard: the lease is expired, so by definition no run still holds it. The parts are
/// settled first, and the distinction there is the one that matters -- a part whose request had
/// already started may be held by the provider, so it becomes `outcome_unknown` and is never
/// re-sent, while one that never reached the provider is plainly retryable.
async fn reap_expired_leases_on(tx: &mut Transaction<'_, Postgres>) -> AppResult<u64> {
    let expired = format!(
        r#"status = '{sending}'
           AND (execution_id IS NULL OR owner_worker_id IS NULL OR locked_at IS NULL
                OR lock_expires_at IS NULL OR lock_expires_at <= locked_at
                OR lock_expires_at <= CURRENT_TIMESTAMP)"#,
        sending = DeliveryStatus::Sending.as_str(),
    );

    // Parents first, in id order, the lock every other producer holds before a transition, so a
    // workflow receipt consumer locking parents in the same order never deadlocks with the sweep.
    let stranded: Vec<Uuid> = sqlx::query_scalar(&format!(
        "SELECT id FROM message_deliveries WHERE {expired} ORDER BY id FOR UPDATE SKIP LOCKED"
    ))
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if stranded.is_empty() {
        return Ok(0);
    }

    sqlx::query(&format!(
        r#"UPDATE message_delivery_parts
              SET status = CASE WHEN request_started_at IS NULL
                                THEN '{retryable_part}' ELSE '{unknown_part}' END,
                  last_error_class = '{lease_expired}',
                  last_error_detail = 'The delivery lease expired without a result',
                  updated_at = CURRENT_TIMESTAMP
            WHERE delivery_id = ANY($1) AND status = '{sending_part}'"#,
        retryable_part = DeliveryPartStatus::Retryable.as_str(),
        unknown_part = DeliveryPartStatus::OutcomeUnknown.as_str(),
        sending_part = DeliveryPartStatus::Sending.as_str(),
        lease_expired = FailureClass::LeaseExpired.as_str(),
    ))
    .bind(&stranded)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;

    // A delivery holding an ambiguous part must not come back as claimable, or the sweep would be
    // the very thing that resends a part the provider already accepted.
    let unknown = sqlx::query(&format!(
        r#"UPDATE message_deliveries
              SET status = '{unknown}',
                  attempt_count = LEAST(attempt_count + 1, max_attempts),
                  last_error_class = '{lease_expired}',
                  last_error_detail = 'The lease expired after the provider request had started',
                  execution_id = NULL, owner_worker_id = NULL,
                  locked_at = NULL, lock_expires_at = NULL,
                  updated_at = CURRENT_TIMESTAMP
            WHERE id = ANY($1)
              AND EXISTS (
                  SELECT 1 FROM message_delivery_parts AS part
                   WHERE part.delivery_id = message_deliveries.id
                     AND part.status = '{unknown_part}'
              )"#,
        unknown = DeliveryStatus::OutcomeUnknown.as_str(),
        unknown_part = DeliveryPartStatus::OutcomeUnknown.as_str(),
        lease_expired = FailureClass::LeaseExpired.as_str(),
    ))
    .bind(&stranded)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;

    // A cancelled delivery whose worker vanished is finished here rather than retried: the
    // cancellation check would refuse the retry anyway, and loudly.
    let cancelled = settle_stranded_cancellations_on(tx, &stranded, &expired).await?;

    let retried = sqlx::query(&format!(
        "UPDATE message_deliveries {set} WHERE id = ANY($1) AND {expired}
            AND cancellation_requested_at IS NULL",
        set = attempt_failed_set(
            &format!("'{}'", FailureClass::LeaseExpired.as_str()),
            "'The delivery lease expired without a result'",
        ),
    ))
    .bind(&stranded)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;

    Ok(unknown.rows_affected() + cancelled + retried.rows_affected())
}

/// A reopened part whose consuming proof expired before provider entry goes back to
/// `outcome_unknown` with no call (04.11-D3 §I); the parent's lease is released.
async fn expire_reopened_part_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: &ExecutionLease<DeliveryId>,
    part_id: DeliveryPartId,
) -> AppResult<DeliveryOutcome> {
    let class = FailureClass::ReconciliationProofExpired.as_str();
    let detail = "The reconciliation proof expired before the provider request started";
    let part = sqlx::query(&format!(
        r#"UPDATE message_delivery_parts
              SET status = '{unknown_part}', last_error_class = '{class}',
                  last_error_detail = $3, updated_at = CURRENT_TIMESTAMP
            WHERE id = $1 AND delivery_id = $2 AND status = '{retryable_part}'"#,
        unknown_part = DeliveryPartStatus::OutcomeUnknown.as_str(),
        retryable_part = DeliveryPartStatus::Retryable.as_str(),
    ))
    .bind(part_id.as_uuid())
    .bind(fence.row.as_uuid())
    .bind(detail)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if part.rows_affected() != 1 {
        return Ok(DeliveryOutcome::LeaseLost);
    }
    let parent = sqlx::query(&format!(
        r#"UPDATE message_deliveries
              SET status = '{unknown}', last_error_class = '{class}', last_error_detail = $4,
                  execution_id = NULL, owner_worker_id = NULL,
                  locked_at = NULL, lock_expires_at = NULL,
                  updated_at = CURRENT_TIMESTAMP
            WHERE {fence}"#,
        unknown = DeliveryStatus::OutcomeUnknown.as_str(),
        fence = own_row_fence_sql(),
    ))
    .bind(fence.row.as_uuid())
    .bind(fence.execution.as_uuid())
    .bind(fence.owner.as_uuid())
    .bind(detail)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if parent.rows_affected() != 1 {
        return Ok(DeliveryOutcome::LeaseLost);
    }
    Ok(DeliveryOutcome::Cancelled(DeliveryStatus::OutcomeUnknown))
}

/// Dead-letter the descendants of a dependency that can never be delivered.
///
/// Without this a mirror whose root post was poisoned waits for a predecessor that will never
/// arrive, forever: it is excluded from every claim and nothing ever changes its status, so it is
/// invisible to the stuck-work census as well. The reason is typed
/// ([`FailureClass::DependencyFailed`]) rather than a sentence, so an operator can tell a delivery
/// that failed from one that was never given a chance.
async fn orphan_stuck_dependents_on(tx: &mut Transaction<'_, Postgres>) -> AppResult<u64> {
    let claimable = claimable_statuses_sql();
    let terminal = sql_status_list(
        DeliveryStatus::ALL
            .iter()
            .filter(|status| status.needs_attention()),
    );
    let result = sqlx::query(&format!(
        r#"UPDATE message_deliveries AS dependent
              SET status = '{dead}',
                  attempt_count = max_attempts,
                  last_error_class = '{dependency_failed}',
                  last_error_detail = 'The delivery this one threads under can never be delivered',
                  updated_at = CURRENT_TIMESTAMP
            WHERE dependent.status IN ({claimable})
              AND EXISTS (
                  SELECT 1 FROM message_deliveries AS dependency
                   WHERE dependency.id = dependent.depends_on_delivery_id
                     AND dependency.status IN ({terminal})
              )"#,
        dead = DeliveryStatus::DeadLetter.as_str(),
        dependency_failed = FailureClass::DependencyFailed.as_str(),
    ))
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(result.rows_affected())
}

/// The parent-side half of a part transition's `WHERE` clause: this delivery, still `sending`,
/// under this execution and this worker. Reads `$2` as the delivery, `$3` as the execution and
/// `$4` as the worker; `$1` is the part the statement is about.
///
/// No expiry check, for the reason [`own_row_fence_sql`] gives: recording what a provider said
/// must survive a lease that lapsed during the call. That is ownership, not a suggestion, because
/// `message_deliveries_lease_check` clears `execution_id` whenever the row leaves `sending`, a
/// claim mints a new one, and the reaper changes both under the parent's row lock -- which
/// `complete_part` takes first.
fn own_fence_sql() -> String {
    format!(
        r#"delivery.id = $2 AND delivery.status = '{sending}'
           AND delivery.execution_id = $3 AND delivery.owner_worker_id = $4"#,
        sending = DeliveryStatus::Sending.as_str(),
    )
}

/// [`own_fence_sql`] plus a lease that has not lapsed: what starting a provider request needs.
///
/// Written once because it appears in every statement that may begin a send, and because dropping
/// any one of the five turns the fence into a suggestion.
fn live_fence_sql() -> String {
    format!(
        "{own} AND delivery.lock_expires_at > CURRENT_TIMESTAMP",
        own = own_fence_sql()
    )
}

/// The same fence for a statement whose subject *is* the delivery: binds `$1`/`$2`/`$3`.
///
/// The lease expiry is deliberately not checked here. A run that spent longer in a provider call
/// than its lease allowed still has to be able to record what the provider said, and the reaper
/// cannot have taken the row while this execution id is still on it. Checking expiry would throw
/// away exactly the outcome that matters most.
pub(super) fn own_row_fence_sql() -> String {
    format!(
        r#"id = $1 AND status = '{sending}' AND execution_id = $2 AND owner_worker_id = $3"#,
        sending = DeliveryStatus::Sending.as_str(),
    )
}

fn sql_part_list(statuses: &[DeliveryPartStatus]) -> String {
    statuses
        .iter()
        .map(|status| format!("'{}'", status.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}
