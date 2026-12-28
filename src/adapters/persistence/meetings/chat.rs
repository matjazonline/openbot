use async_trait::async_trait;
use sqlx::{PgConnection, Postgres, Transaction};
use url::Url;
use uuid::Uuid;

use crate::{
    adapters::{
        persistence::{
            PostgresPersistence, delivery::enqueue::insert_binding_notification_delivery_on,
        },
        protocols::chat_kit::meeting_reply,
    },
    app_error::{AppError, AppResult},
    application::meetings::dispatch::{
        JoinCommand, MeetingActor, MeetingChatCommand, MeetingChatCommander,
        MeetingChatDisposition, MeetingTarget,
    },
    domain::workflow::CompanyId,
    entities::{access_level::AccessLevel, transport::InboundEventId},
    transport::{ExecutionLease, InboundEventRecord},
};

use super::admission::{
    authorize_target, authorized_tx, hidden, inherit_thread_level_on, propose_on,
};

pub(crate) struct PostgresMeetingChat {
    pub persistence: PostgresPersistence,
    pub public_origin: Url,
    pub readiness: crate::application::meetings::dispatch::MeetingReadiness,
}

async fn user(
    tx: &mut PgConnection,
    inbound: &InboundEventRecord,
    command: &MeetingChatCommand,
) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT person.user_id FROM participant_identities AS identity
          JOIN principals AS person ON (person.company_id,person.id)=(identity.company_id,identity.principal_id)
          WHERE (identity.company_id,identity.transport,identity.namespace,identity.subject)=($1,$2,$3,$4)
            AND identity.status='verified' AND person.kind='person' AND person.user_id IS NOT NULL
          FOR SHARE OF identity, person",
    ).bind(inbound.company_id).bind(inbound.transport.as_str())
        .bind(command.author.namespace().as_str()).bind(command.author.subject().as_str())
        .fetch_optional(tx).await?)
}

async fn reply_authority(
    tx: &mut PgConnection,
    inbound: &InboundEventRecord,
    command: &MeetingChatCommand,
    channel: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT binding.id FROM channel_bindings AS binding
          JOIN integration_installations AS installation ON (installation.company_id,installation.id,installation.transport)=
            (binding.company_id,binding.installation_id,binding.transport)
          WHERE (binding.company_id,binding.id,binding.channel_id,binding.installation_id,binding.transport,binding.external_endpoint_key)=($1,$2,$3,$4,$5,$6)
            AND binding.status='active' AND installation.status='active'
          FOR SHARE OF binding, installation",
    ).bind(inbound.company_id).bind(command.binding.id.as_uuid()).bind(channel)
        .bind(inbound.installation_id.map(|id| id.as_uuid())).bind(inbound.transport.as_str())
        .bind(command.binding.external_endpoint_key.as_str())
        .fetch_optional(tx).await?.is_some())
}

async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    inbound: &InboundEventRecord,
    lease: ExecutionLease<InboundEventId>,
    disposition: MeetingChatDisposition,
) -> AppResult<MeetingChatDisposition> {
    let (state, reason) = match disposition {
        MeetingChatDisposition::Replied => ("completed", None),
        MeetingChatDisposition::Refused => ("ignored", Some("meeting_command_refused")),
        MeetingChatDisposition::LeaseLost => return Ok(disposition),
    };
    let written = sqlx::query(
        "UPDATE inbound_events SET status=$7, ignore_reason=$8, processed_at=clock_timestamp(),
          execution_id=NULL, owner_worker_id=NULL, locked_at=NULL, lock_expires_at=NULL, updated_at=clock_timestamp()
        WHERE (id,company_id,installation_id,transport,execution_id,owner_worker_id)=($1,$2,$3,$4,$5,$6)
          AND status='processing' AND lock_expires_at>clock_timestamp()",
    ).bind(lease.row.as_uuid()).bind(inbound.company_id)
        .bind(inbound.installation_id.map(|id| id.as_uuid())).bind(inbound.transport.as_str())
        .bind(lease.execution.as_uuid()).bind(lease.owner.as_uuid()).bind(state).bind(reason)
        .execute(&mut **tx).await?.rows_affected();
    Ok(if written == 1 {
        disposition
    } else {
        MeetingChatDisposition::LeaseLost
    })
}

impl PostgresMeetingChat {
    async fn refuse(
        &self,
        inbound: &InboundEventRecord,
        lease: ExecutionLease<InboundEventId>,
    ) -> AppResult<MeetingChatDisposition> {
        let mut tx = self.persistence.pool.begin().await?;
        let disposition = settle(&mut tx, inbound, lease, MeetingChatDisposition::Refused).await?;
        tx.commit().await?;
        Ok(disposition)
    }

    async fn route(
        &self,
        inbound: &InboundEventRecord,
        command: &MeetingChatCommand,
    ) -> AppResult<(Transaction<'_, Postgres>, MeetingActor, MeetingTarget)> {
        let channel = command.binding.target.desk_id().ok_or_else(hidden)?;
        let requester = user(
            &mut *self.persistence.pool.acquire().await?,
            inbound,
            command,
        )
        .await?
        .ok_or_else(hidden)?;
        let actor = MeetingActor {
            company: CompanyId::new(inbound.company_id),
            user: requester,
        };
        let (mut tx, authority) = authorized_tx(&self.persistence, actor, Some(channel)).await?;
        if user(&mut tx, inbound, command).await? != Some(requester)
            || !reply_authority(&mut tx, inbound, command, channel).await?
        {
            return Err(hidden());
        }
        let thread_id = sqlx::query_scalar(
            "SELECT thread_id FROM external_threads
             WHERE (company_id,channel_id,binding_id,external_thread_key)=($1,$2,$3,$4) FOR SHARE",
        )
        .bind(inbound.company_id)
        .bind(channel)
        .bind(command.binding.id.as_uuid())
        .bind(command.thread.as_str())
        .fetch_optional(&mut *tx)
        .await?;
        let target = inherit_thread_level_on(
            &mut tx,
            actor,
            MeetingTarget {
                channel_id: Some(channel),
                thread_id,
                access_level: AccessLevel::PUBLIC,
            },
        )
        .await?;
        authorize_target(&mut tx, actor, authority, target).await?;
        Ok((tx, actor, target))
    }
}

#[async_trait]
impl MeetingChatCommander for PostgresMeetingChat {
    async fn process(
        &self,
        inbound: &InboundEventRecord,
        lease: ExecutionLease<InboundEventId>,
        command: MeetingChatCommand,
    ) -> AppResult<MeetingChatDisposition> {
        let (mut tx, actor, target) = match self.route(inbound, &command).await {
            Ok(route) => route,
            Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {
                return self.refuse(inbound, lease).await;
            }
            Err(error) => return Err(error),
        };
        let (text, disposition) = match &command.join {
            Ok(url) => {
                let result = propose_on(
                    &self.persistence,
                    &mut tx,
                    JoinCommand {
                        actor,
                        target,
                        key: inbound.id.as_uuid(),
                        join: url.clone(),
                    },
                    self.readiness,
                )
                .await;
                let confirmation = match result {
                    Ok(confirmation) => confirmation,
                    Err(AppError::NotFound(_) | AppError::Forbidden(_) | AppError::Conflict(_)) => {
                        tx.rollback().await?;
                        return self.refuse(inbound, lease).await;
                    }
                    Err(error) => return Err(error),
                };
                let local = self
                    .public_origin
                    .join(&format!(
                        "/ui/meetings/{}/confirmations/{}",
                        actor.company.as_uuid(),
                        confirmation.id
                    ))
                    .map_err(|_| {
                        AppError::Internal(
                            "The meeting confirmation address is unavailable.".into(),
                        )
                    })?;
                (
                    format!(
                        "Confirm that everyone present has agreed to be recorded. The recording will be shared with authorized viewers of the linked OpenBots Desk. {local}"
                    ),
                    MeetingChatDisposition::Replied,
                )
            }
            Err(_) => (
                "Provide one supported meeting link after /join-meeting.".to_owned(),
                MeetingChatDisposition::Refused,
            ),
        };
        let delivery = meeting_reply::notification(inbound, &command, text)?;
        insert_binding_notification_delivery_on(&mut tx, &delivery).await?;
        let disposition = settle(&mut tx, inbound, lease, disposition).await?;
        if matches!(disposition, MeetingChatDisposition::LeaseLost) {
            tx.rollback().await?;
        } else {
            tx.commit().await?;
        }
        Ok(disposition)
    }
}
