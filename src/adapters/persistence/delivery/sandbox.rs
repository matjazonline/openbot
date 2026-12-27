use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    cancellation::{
        HeldDelivery, cancel_held_delivery_on, lock_held_delivery_on, settle_cancelled_on,
    },
    enqueue::load_parts_on,
    queue::own_row_fence_sql,
};
use crate::{
    adapters::{
        persistence::{
            PostgresPersistence, sandbox_effects,
            workflow::message::receipts::{
                WorkflowDeliveryAdmission, workflow_delivery_admission_on,
            },
        },
        protocols::email::{OUTBOUND_EMAIL_VERSION, OutboundEmailV1},
    },
    app_error::{AppError, AppResult},
    entities::transport::{DeliveryId, DeliveryStatus, TransportKind},
    transport::{DeliveryOutcome, ExecutionLease, queue::DeliveryBoundary},
};

pub(super) async fn dispatch_boundary(
    persistence: &PostgresPersistence,
    fence: &ExecutionLease<DeliveryId>,
) -> AppResult<DeliveryBoundary> {
    let mut tx = persistence.pool.begin().await?;
    let owner: Option<(Uuid, bool)> = sqlx::query_as(&format!(
        "SELECT company_id, public.company_is_production(company_id)
           FROM message_deliveries WHERE {} AND lock_expires_at > clock_timestamp()",
        own_row_fence_sql(),
    ))
    .bind(fence.row.as_uuid())
    .bind(fence.execution.as_uuid())
    .bind(fence.owner.as_uuid())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((company, false)) = owner else {
        return Ok(if owner.is_some() {
            DeliveryBoundary::Production
        } else {
            DeliveryBoundary::LeaseLost
        });
    };
    let admission =
        workflow_delivery_admission_on(&mut tx, persistence.app_domain(), fence.row.as_uuid())
            .await?;
    let cancellation = match lock_held_delivery_on(&mut tx, fence).await? {
        HeldDelivery::Lost => return Ok(DeliveryBoundary::LeaseLost),
        HeldDelivery::Cancelled(reason) => Some(reason),
        HeldDelivery::Live => match admission {
            WorkflowDeliveryAdmission::Refuse(reason) => {
                cancel_held_delivery_on(&mut tx, fence.row.as_uuid(), reason).await?;
                Some(reason)
            }
            WorkflowDeliveryAdmission::NotWorkflow | WorkflowDeliveryAdmission::Proceed => None,
        },
    };
    // The generation and deadline still have to hold after acquiring the locks.
    let live: bool = sqlx::query_scalar(
        "SELECT lock_expires_at > clock_timestamp() FROM message_deliveries WHERE id=$1",
    )
    .bind(fence.row.as_uuid())
    .fetch_one(&mut *tx)
    .await?;
    if !live {
        return Ok(DeliveryBoundary::LeaseLost);
    }
    let status = if let Some(reason) = cancellation {
        match settle_cancelled_on(&mut tx, fence, reason, None).await? {
            DeliveryOutcome::Applied(status) | DeliveryOutcome::Cancelled(status) => status,
            DeliveryOutcome::LeaseLost => return Ok(DeliveryBoundary::LeaseLost),
        }
    } else {
        intercept_on(&mut tx, company, fence).await?
    };
    tx.commit().await?;
    Ok(DeliveryBoundary::Settled(status))
}

async fn intercept_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    fence: &ExecutionLease<DeliveryId>,
) -> AppResult<DeliveryStatus> {
    let delivery = fence.row.as_uuid();
    sandbox_effects::lock_owner_on(tx, company).await?;
    let at_capacity = sandbox_effects::at_capacity_on(tx, company).await?;
    let (parent, part, failure) = if at_capacity {
        ("dead_letter", "dead", Some("sandbox.capture_limit"))
    } else {
        capture_on(tx, company, fence.row).await?;
        ("sandbox_intercepted", "sandbox_intercepted", None)
    };
    sqlx::query(
        "UPDATE message_delivery_parts SET
            status=$3, last_error_class=$4, last_error_detail=NULL, updated_at=clock_timestamp()
         WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company)
    .bind(delivery)
    .bind(part)
    .bind(failure)
    .execute(&mut **tx)
    .await?;
    let updated = sqlx::query(&format!(
        "UPDATE message_deliveries
            SET status=$4, execution_id=NULL, owner_worker_id=NULL, locked_at=NULL,
                lock_expires_at=NULL, last_error_class=$5, last_error_detail=NULL,
                updated_at=clock_timestamp()
          WHERE {} AND lock_expires_at > clock_timestamp()",
        own_row_fence_sql(),
    ))
    .bind(delivery)
    .bind(fence.execution.as_uuid())
    .bind(fence.owner.as_uuid())
    .bind(parent)
    .bind(failure)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "Delivery lease expired during sandbox capture".into(),
        ));
    }
    Ok(if at_capacity {
        DeliveryStatus::DeadLetter
    } else {
        DeliveryStatus::SandboxIntercepted
    })
}

async fn capture_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    delivery_id: DeliveryId,
) -> AppResult<()> {
    let (transport, purpose): (String, String) = sqlx::query_as(
        "SELECT transport, purpose FROM message_deliveries WHERE company_id=$1 AND id=$2",
    )
    .bind(company)
    .bind(delivery_id.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let mut payload = json!({"version": 1, "transport": transport, "purpose": purpose});
    if transport == TransportKind::Email.as_str() {
        let parts = load_parts_on(tx, delivery_id).await?;
        let [part] = parts.as_slice() else {
            return Err(AppError::Internal(
                "Email renderer must produce exactly one part".into(),
            ));
        };
        let email = part
            .stored()?
            .rendered
            .payload
            .decode::<OutboundEmailV1>(TransportKind::Email, OUTBOUND_EMAIL_VERSION)
            .map_err(|error| AppError::Internal(format!("Invalid frozen email: {error}")))?;
        add_email(tx, &mut payload, email).await?;
    }

    sqlx::query(
        "INSERT INTO sandbox_intercepted_effects
             (company_id, kind, logical_key, operation, run_id, execution_id, turn_id, delivery_id,
              source_run_id, source_execution_id, source_turn_id, source_delivery_id, content_level, payload)
         SELECT delivery.company_id, 'delivery', delivery.id::text, delivery.transport || '.send',
                producer.run_id, producer.execution_id, turn.id, delivery.id,
                producer.run_id, producer.execution_id, turn.id, delivery.id,
                COALESCE(message.access_level, run.content_level, 0), $3
           FROM message_deliveries AS delivery
           LEFT JOIN messages AS message ON message.company_id=delivery.company_id AND message.id=delivery.message_id
           LEFT JOIN LATERAL (
                SELECT target.run_id, action.execution_id
                  FROM workflow_message_destinations AS target
                  JOIN workflow_message_actions AS action
                    ON action.company_id=target.company_id AND action.run_id=target.run_id
                   AND action.invocation_id=target.invocation_id
                 WHERE target.company_id=delivery.company_id AND target.delivery_id=delivery.id
                UNION ALL
                SELECT final.run_id, final.execution_id FROM channel_reply_decisions AS final
                 WHERE final.company_id=delivery.company_id AND final.delivery_id=delivery.id
                   AND final.state='published'
           ) AS producer ON true
           LEFT JOIN workflow_runs AS run ON run.company_id=delivery.company_id AND run.id=producer.run_id
           LEFT JOIN room_turns AS turn ON turn.company_id=delivery.company_id AND turn.run_id=run.id
          WHERE delivery.company_id=$1 AND delivery.id=$2",
    )
    .bind(company)
    .bind(delivery_id.as_uuid())
    .bind(payload)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn add_email(
    tx: &mut Transaction<'_, Postgres>,
    payload: &mut Value,
    email: OutboundEmailV1,
) -> AppResult<()> {
    let mail = email.into_mail_message();
    let headers: Vec<_> = mail
        .headers
        .iter()
        .map(|header| {
            json!({
                "name": header.name,
                "value": header.value
            })
        })
        .collect();
    payload["email"] = json!({
        "from": mail.from,
        "from_name": mail.from_name,
        "to": mail.recipients_to,
        "cc": mail.recipients_cc,
        "subject": mail.subject,
        "message_id": mail.message_id,
        "in_reply_to": mail.in_reply_to,
        "references": mail.references,
        "headers": headers,
        "body": "",
        "body_truncated": true
    });
    let metadata_bytes: i32 = sqlx::query_scalar("SELECT octet_length($1::jsonb::text)")
        .bind(&*payload)
        .fetch_one(&mut **tx)
        .await?;
    if metadata_bytes > 262144 {
        return Err(AppError::Internal(
            "Frozen email headers exceed the capture bound".into(),
        ));
    }
    // A JSON string byte increases the serialized payload by at most six bytes. Measure the
    // untruncated form first so common plain-text mail retains the full available space.
    payload["email"]["body"] = json!(mail.body_text);
    payload["email"]["body_truncated"] = json!(false);
    let whole_bytes: i32 = sqlx::query_scalar("SELECT octet_length($1::jsonb::text)")
        .bind(&*payload)
        .fetch_one(&mut **tx)
        .await?;
    if whole_bytes > 262144 {
        let end = mail
            .body_text
            .floor_char_boundary(((262144 - metadata_bytes) / 6) as usize);
        payload["email"]["body"] = json!(&mail.body_text[..end]);
        payload["email"]["body_truncated"] = json!(true);
    }
    Ok(())
}
