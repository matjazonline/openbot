//! Shared canonical destination storage; each caller owns its transaction and authorization.
use super::*;
use crate::adapters::persistence::delivery::enqueue::insert_delivery_on;
use crate::adapters::persistence::thread::{MessageStampSource, insert_message_on};
use crate::application::transport::queue::DeliveryCreation;
use crate::entities::transport::DeliveryId;
use sqlx::{PgConnection, Postgres, Transaction};

pub(in crate::adapters::persistence::workflow) struct CanonicalDestinationReceipt {
    pub(in crate::adapters::persistence::workflow) message: CanonicalMessageId,
    pub(in crate::adapters::persistence::workflow) delivery: Option<DeliveryId>,
}

/// Writes canonical content and transport work without inventing an action/attempt owner.
pub(in crate::adapters::persistence::workflow) async fn write_destination_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActionScope,
    destination: &PlannedDestination,
    room: Option<&crate::entities::room_addressing::RoomAddressing>,
) -> AppResult<CanonicalDestinationReceipt> {
    create_thread_on(tx, scope, destination).await?;
    let inserted = insert_message_on(
        tx,
        &destination.message,
        MessageStampSource::Workflow {
            company: scope.company,
            run: scope.run,
        },
    )
    .await?;
    if inserted.canonical_id != destination.message.id {
        return Err(AppError::Conflict(
            "Workflow message identity already belongs to another message".into(),
        ));
    }
    // A room turn's reply carries its structured recipients in its one header (09R-C003 item 1);
    // every other workflow write records a header that addresses nobody.
    match (room, destination.target.desk_id()) {
        (Some(addressing), Some(room_id)) => {
            crate::adapters::persistence::room_addressing::record_on(
                tx,
                crate::adapters::persistence::room_addressing::AddressingKey {
                    company_id: scope.company.as_uuid(),
                    room_id,
                    thread_id: destination.thread_id,
                    message_id: inserted.canonical_id.as_uuid(),
                },
                crate::entities::room_addressing::AddressingOrigin::Agent,
                addressing,
            )
            .await?;
        }
        (Some(_), None) => return Err(invalid()),
        (None, _) => {
            crate::adapters::persistence::room_addressing::record_workflow_message_on(
                tx,
                scope.company.as_uuid(),
                inserted.canonical_id.as_uuid(),
            )
            .await?;
        }
    }
    let delivery = match &destination.delivery {
        Some(delivery) => match insert_delivery_on(tx, delivery).await? {
            DeliveryCreation::Created(id) if id == delivery.id => Some(id),
            _ => {
                return Err(AppError::Conflict(
                    "Workflow message delivery key already belongs to another delivery".into(),
                ));
            }
        },
        None => None,
    };
    Ok(CanonicalDestinationReceipt {
        message: inserted.canonical_id,
        delivery,
    })
}

async fn create_thread_on(
    db: &mut PgConnection,
    scope: ActionScope,
    destination: &PlannedDestination,
) -> AppResult<()> {
    let Some(thread) = &destination.new_thread else {
        return Ok(());
    };
    let company = scope.company;
    sqlx::query("INSERT INTO threads (id, company_id, channel_id, subject, principal_id, goal_unit_id, workflow_producer_run_id)
                   VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(thread.id)
        .bind(company.as_uuid())
        .bind(thread.target.desk_id())
        .bind(&thread.subject)
        .bind(thread.target.principal_id().map(|id| id.as_uuid()))
        .bind(thread.goal_unit_id)
        .bind(scope.run.as_uuid())
        .execute(&mut *db)
        .await?;
    let mut participants = Vec::new();
    if destination.kind == DestinationKind::User {
        participants.extend(destination.principal_id);
    }
    participants.extend(thread.target.principal_id().map(|id| id.as_uuid()));
    participants.sort_unstable();
    participants.dedup();
    for principal in participants {
        sqlx::query("INSERT INTO thread_principals (company_id,channel_id,thread_id,principal_id,role,target_principal_id) VALUES ($1,$2,$3,$4,'participant',$5)")
            .bind(company.as_uuid()).bind(thread.target.desk_id()).bind(thread.id).bind(principal)
            .bind(thread.target.principal_id().map(|id| id.as_uuid())).execute(&mut *db).await?;
    }
    Ok(())
}

/// Whether a workflow message by `writer` (an agent principal, or `None` for a system author)
/// in `run` may be written to `channel` (plan 11 gate r3, R3-F1), the same rule for every origin:
/// - an agent author writes as a relay from it would: a public desk; a members-only one through
///   its `participate` grant or, for a desk (`kind = 'desk'`), a request allowance from the run's
///   asking unit; a room through its roster (the grant) only;
/// - a system author: a public desk, or a members-only desk with an allowance for no sender from
///   the run's unit (no agent home); never a room.
///
/// A missing or foreign channel is `false`.
pub(in crate::adapters::persistence::workflow) async fn send_admits_on(
    db: &mut PgConnection,
    company: CompanyId,
    channel: Uuid,
    writer: Option<crate::entities::transport::PrincipalId>,
    run: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE((SELECT CASE \
           WHEN $3::uuid IS NULL THEN desk.kind <> 'room' AND (desk.access_mode = 'public' \
             OR (desk.kind = 'desk' AND request_allowance($1, NULL, run_asking_unit($1, $4, NULL), \
               desk.department_id) IS NOT NULL)) \
           ELSE desk.access_mode = 'public' OR EXISTS(SELECT 1 FROM channel_principal_grants AS permission \
               WHERE permission.company_id=$1 AND permission.channel_id=desk.id \
                 AND permission.principal_id=$3 AND permission.capability='participate') \
             OR (desk.kind = 'desk' AND request_allowance($1, $3, run_asking_unit($1, $4, agent.agent_id), \
               desk.department_id) IS NOT NULL) \
           END \
         FROM channels AS desk \
         LEFT JOIN principals AS agent ON agent.company_id=desk.company_id AND agent.id=$3 \
         WHERE desk.company_id=$1 AND desk.id=$2), false)",
    )
    .bind(company.as_uuid())
    .bind(channel)
    .bind(writer.map(|writer| writer.as_uuid()))
    .bind(run)
    .fetch_one(&mut *db)
    .await?)
}

pub(in crate::adapters::persistence::workflow) async fn recheck_routes_on(
    tx: &mut PgConnection,
    company: CompanyId,
    run: Uuid,
    plan: &MessagePlan,
) -> AppResult<()> {
    let mut checks: Vec<(&RouteCheck, bool)> = plan
        .destinations
        .iter()
        .map(|d| (&d.check, d.delivery.is_some()))
        .collect();
    checks.sort_by_key(|(check, _)| match check {
        RouteCheck::Channel { channel, .. } => (0, *channel),
        RouteCheck::Member { user, .. } => (1, *user),
        RouteCheck::Source { source, .. } => (2, source.as_uuid()),
        RouteCheck::ChatSource { source, .. } => (3, source.as_uuid()),
    });
    for (check, delivering) in checks {
        let current = match check {
            RouteCheck::Channel { channel, writer } => {
                channel_exists_on(tx, company, *channel).await?
                    && send_admits_on(tx, company, *channel, *writer, run).await?
            }
            RouteCheck::Member {
                user,
                principal,
                email,
                sender,
            } => {
                target_exists_on(tx, company, *sender).await?
                    && member_on(tx, company, *user, true)
                        .await?
                        .is_some_and(|member| {
                            member.principal == *principal && member.email == *email
                        })
            }
            RouteCheck::Source {
                source,
                thread,
                target,
            } => sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM thread_messages WHERE company_id=$1 AND message_id=$2 \
                   AND thread_id=$3 AND channel_id IS NOT DISTINCT FROM $4::uuid \
                   AND principal_id IS NOT DISTINCT FROM $5::uuid FOR KEY SHARE)",
            )
            .bind(company.as_uuid())
            .bind(source.as_uuid())
            .bind(thread)
            .bind(target.desk_id())
            .bind(target.principal_id().map(|id| id.as_uuid()))
            .fetch_one(&mut *tx)
            .await?,
            RouteCheck::ChatSource {
                source,
                thread,
                target,
                binding_id,
                transport,
            } => {
                let source_exists = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM thread_messages WHERE company_id=$1 AND message_id=$2 \
                       AND thread_id=$3 AND channel_id IS NOT DISTINCT FROM $4::uuid \
                       AND principal_id IS NOT DISTINCT FROM $5::uuid FOR KEY SHARE)",
                )
                .bind(company.as_uuid())
                .bind(source.as_uuid())
                .bind(thread)
                .bind(target.desk_id())
                .bind(target.principal_id().map(|id| id.as_uuid()))
                .fetch_one(&mut *tx)
                .await?;
                if !source_exists {
                    false
                } else if delivering {
                    super::super::channel_reply_binding_authority::active_on(
                        tx,
                        super::super::channel_reply_binding_authority::BindingScope {
                            company: company.as_uuid(),
                            target: *target,
                            binding: binding_id.as_uuid(),
                            transport: *transport,
                        },
                    )
                    .await?
                } else {
                    true
                }
            }
        };
        if !current {
            return Err(AppError::BadRequest(
                "Workflow message destination changed before publication".into(),
            ));
        }
    }
    Ok(())
}

async fn channel_exists_on(
    tx: &mut PgConnection,
    company: CompanyId,
    channel: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM channels WHERE company_id=$1 AND id=$2 FOR KEY SHARE",
    )
    .bind(company.as_uuid())
    .bind(channel)
    .fetch_optional(&mut *tx)
    .await?
    .is_some())
}

async fn target_exists_on(
    tx: &mut PgConnection,
    company: CompanyId,
    target: AddressTarget,
) -> AppResult<bool> {
    match target {
        AddressTarget::Desk(id) => channel_exists_on(tx, company, id).await,
        AddressTarget::Principal(id) => Ok(sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM principals WHERE company_id=$1 AND id=$2 AND kind='agent' FOR KEY SHARE",
        ).bind(company.as_uuid()).bind(id.as_uuid()).fetch_optional(tx).await?.is_some()),
    }
}
