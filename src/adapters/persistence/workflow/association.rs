use super::*;
use crate::entities::transport::PrincipalId;

pub(in crate::adapters::persistence) async fn authorize_thread(
    tx: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    thread: Uuid,
) -> AppResult<()> {
    authorize_thread_with_locks(tx, company, actor, thread, super::row_locks::RowLocks::Wait).await
}

pub(in crate::adapters::persistence) async fn authorize_thread_with_locks(
    tx: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    thread: Uuid,
    locks: super::row_locks::RowLocks,
) -> AppResult<()> {
    let columns = sqlx::query_as::<_, association::AssociationColumns>(
        "SELECT channel_id, principal_id, id AS thread_id FROM threads WHERE company_id=$1 AND id=$2",
    ).bind(company.as_uuid()).bind(thread).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    authorize_association_with_locks(
        tx,
        company,
        actor,
        association::association_from_columns(columns)?,
        locks,
    )
    .await
}

/// Company/member/principal locks are acquired by authorize_company first.
/// Channel settings writers update the channel before replacing grants; direct
/// grant revocation conflicts with the granted row's SHARE lock below.
pub(in crate::adapters::persistence) async fn authorize_association(
    tx: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    association: RelatedAssociation,
) -> AppResult<()> {
    authorize_association_with_locks(
        tx,
        company,
        actor,
        association,
        super::row_locks::RowLocks::Wait,
    )
    .await
}

pub(in crate::adapters::persistence) async fn authorize_association_with_locks(
    tx: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    association: RelatedAssociation,
    locks: super::row_locks::RowLocks,
) -> AppResult<()> {
    let Some(target) = association.target() else {
        return Ok(());
    };
    match target {
        AddressTarget::Desk(channel) => {
            authorize_channel(tx, company, actor, channel, locks).await?
        }
        AddressTarget::Principal(principal) => {
            sqlx::query_scalar::<_, Uuid>(
                &locks.sql("SELECT id FROM principals WHERE company_id=$1 AND id=$2 FOR SHARE"),
            )
            .bind(company.as_uuid())
            .bind(principal.as_uuid())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
            let visible: bool = sqlx::query_scalar(
                "SELECT direct_thread_can_view($1,$2,$3,actor.id) FROM principals AS actor \
                 WHERE actor.company_id=$1 AND actor.user_id=$4 AND actor.kind='person'",
            )
            .bind(company.as_uuid())
            .bind(principal.as_uuid())
            .bind(association.thread_id().map(RelatedThreadId::as_uuid))
            .bind(actor.user_id())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
            if !visible {
                return Err(missing());
            }
        }
    }
    if let Some(thread) = association.thread_id() {
        sqlx::query_scalar::<_, Uuid>(&locks.sql(
            "SELECT id FROM threads WHERE company_id=$1 AND id=$2 \
             AND channel_id IS NOT DISTINCT FROM $3::uuid \
             AND principal_id IS NOT DISTINCT FROM $4::uuid FOR SHARE",
        ))
        .bind(company.as_uuid())
        .bind(thread.as_uuid())
        .bind(target.desk_id())
        .bind(target.principal_id().map(|id| id.as_uuid()))
        .fetch_optional(tx)
        .await?
        .ok_or_else(missing)?;
    }
    Ok(())
}

/// Non-locking MVCC association visibility check for read-only views (matches
/// [`authorize_association_with_locks`] without taking `FOR SHARE` row locks).
pub(in crate::adapters::persistence) async fn authorize_association_read(
    tx: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    association: RelatedAssociation,
) -> AppResult<()> {
    let Some(target) = association.target() else {
        return Ok(());
    };
    match target {
        AddressTarget::Desk(channel) => {
            let mode: String = sqlx::query_scalar(
                "SELECT access_mode FROM channels WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(channel)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
            let owner: bool =
                sqlx::query_scalar("SELECT user_id = $2 FROM companies WHERE id = $1")
                    .bind(company.as_uuid())
                    .bind(actor.user_id())
                    .fetch_one(&mut *tx)
                    .await?;
            match mode.as_str() {
                "public" => {}
                "members" if owner => {}
                "members" => {
                    sqlx::query_scalar::<_, Uuid>(
                        "SELECT access_grant.principal_id FROM channel_principal_grants AS access_grant \
                         JOIN principals AS principal ON principal.company_id = access_grant.company_id \
                           AND principal.id = access_grant.principal_id \
                         JOIN users AS account ON account.id = principal.user_id \
                         WHERE access_grant.company_id = $1 AND access_grant.channel_id = $2 \
                           AND principal.user_id = $3 \
                           AND (access_grant.provenance IN ('department_membership','room_membership') OR account.email_verified_at IS NOT NULL) \
                           AND access_grant.capability = 'view'",
                    )
                    .bind(company.as_uuid())
                    .bind(channel)
                    .bind(actor.user_id())
                    .fetch_optional(&mut *tx)
                    .await?
                    .ok_or_else(missing)?;
                }
                _ => return Err(invalid()),
            }
        }
        AddressTarget::Principal(principal) => {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM principals WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(principal.as_uuid())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
            let visible: bool = sqlx::query_scalar(
                "SELECT direct_thread_can_view($1,$2,$3,actor.id) FROM principals AS actor \
                 WHERE actor.company_id=$1 AND actor.user_id=$4 AND actor.kind='person'",
            )
            .bind(company.as_uuid())
            .bind(principal.as_uuid())
            .bind(association.thread_id().map(RelatedThreadId::as_uuid))
            .bind(actor.user_id())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
            if !visible {
                return Err(missing());
            }
        }
    }
    if let Some(thread) = association.thread_id() {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM threads WHERE company_id=$1 AND id=$2 \
             AND channel_id IS NOT DISTINCT FROM $3::uuid \
             AND principal_id IS NOT DISTINCT FROM $4::uuid",
        )
        .bind(company.as_uuid())
        .bind(thread.as_uuid())
        .bind(target.desk_id())
        .bind(target.principal_id().map(|id| id.as_uuid()))
        .fetch_optional(tx)
        .await?
        .ok_or_else(missing)?;
    }
    Ok(())
}

/// Runtime association view check for a live run (Plan 11 04F): delegates to
/// [`authorize_association_with_locks`], and when a non-owner `run_as` runs an agent's own
/// direct-address reply (`channel_reply_owners` on an agent principal thread), admits that run
/// even when the `run_as` person is not a participant on the thread.
pub(in crate::adapters::persistence) async fn authorize_run_association(
    tx: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    actor: WorkflowActor,
    association: RelatedAssociation,
) -> AppResult<()> {
    authorize_run_association_with_locks(
        tx,
        company,
        run,
        actor,
        association,
        super::row_locks::RowLocks::Wait,
    )
    .await
}

/// Authorizes an authenticated user to emit an integration-card resume event for a parked run
/// (`workflow_runs`): verifies active person membership, looks up the run's association inside
/// `company`, requires company management for company-scoped runs, and enforces desk/room/direct
/// thread visibility via [`authorize_run_association`].
pub(crate) async fn authorize_run_event_resume(
    pool: &sqlx::PgPool,
    company: CompanyId,
    run: RunId,
    actor: WorkflowActor,
) -> AppResult<()> {
    let mut tx = pool.begin().await?;
    authority::authorize_person_with_locks(
        &mut tx,
        company,
        actor,
        super::row_locks::RowLocks::Wait,
    )
    .await?;
    let columns = sqlx::query_as::<_, AssociationColumns>(
        "SELECT channel_id, principal_id, thread_id \
         FROM workflow_runs \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(missing)?;
    let association = association_from_columns(columns)?;
    if association == RelatedAssociation::Company {
        super::super::administration::management_role_on(
            &mut tx,
            actor.user_id(),
            company,
            crate::application::ports::administration::ManagementTarget::Root,
        )
        .await?
        .ok_or_else(missing)?;
    } else {
        authorize_run_association(&mut tx, company, run, actor, association).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(in crate::adapters::persistence) async fn authorize_run_association_with_locks(
    tx: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    actor: WorkflowActor,
    association: RelatedAssociation,
    locks: super::row_locks::RowLocks,
) -> AppResult<()> {
    if !sqlx::query_scalar::<_, bool>("SELECT meeting_run_publications_live($1,$2,$3)")
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .bind(actor.user_id())
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(missing());
    }
    match authorize_association_with_locks(tx, company, actor, association, locks).await {
        Ok(()) => Ok(()),
        Err(AppError::NotFound(_)) => {
            let RelatedAssociation::Thread {
                target: AddressTarget::Principal(target_principal),
                thread_id,
            } = association
            else {
                return Err(missing());
            };
            let owned: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM channel_reply_owners AS source \
                 JOIN workflow_runs AS run ON run.company_id=source.company_id AND run.id=source.run_id \
                   AND run.binding_id=source.binding_id AND run.binding_revision=source.binding_revision \
                 JOIN principals AS target ON target.company_id=source.company_id \
                   AND target.id=source.principal_id AND target.kind='agent' \
                 WHERE source.company_id=$1 AND source.run_id=$2 AND source.actor_id=$3 \
                   AND run.actor_id=source.actor_id AND source.channel_id IS NULL AND run.channel_id IS NULL \
                   AND source.principal_id=$4 AND run.principal_id=$4 \
                   AND source.thread_id=$5 AND run.thread_id=$5)",
            )
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .bind(actor.user_id())
            .bind(target_principal.as_uuid())
            .bind(thread_id.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
            if owned { Ok(()) } else { Err(missing()) }
        }
        Err(error) => Err(error),
    }
}

async fn authorize_channel(
    tx: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    channel: Uuid,
    locks: super::row_locks::RowLocks,
) -> AppResult<()> {
    let mode: String = sqlx::query_scalar(
        &locks.sql("SELECT access_mode FROM channels WHERE company_id = $1 AND id = $2 FOR SHARE"),
    )
    .bind(company.as_uuid())
    .bind(channel)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(missing)?;
    let owner: bool = sqlx::query_scalar("SELECT user_id = $2 FROM companies WHERE id = $1")
        .bind(company.as_uuid())
        .bind(actor.user_id())
        .fetch_one(&mut *tx)
        .await?;
    match mode.as_str() {
        "public" => {}
        "members" if owner => {}
        "members" => {
            sqlx::query_scalar::<_, Uuid>(&locks.sql(
                "SELECT access_grant.principal_id FROM channel_principal_grants AS access_grant \
                 JOIN principals AS principal ON principal.company_id = access_grant.company_id \
                   AND principal.id = access_grant.principal_id \
                 JOIN users AS account ON account.id = principal.user_id \
                 WHERE access_grant.company_id = $1 AND access_grant.channel_id = $2 \
                   AND principal.user_id = $3 \
                   AND (access_grant.provenance IN ('department_membership','room_membership') OR account.email_verified_at IS NOT NULL) \
                   AND access_grant.capability = 'view' \
                 FOR SHARE OF access_grant, account",
            ))
            .bind(company.as_uuid())
            .bind(channel)
            .bind(actor.user_id())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, sqlx::FromRow)]
pub(in crate::adapters::persistence) struct AssociationColumns {
    pub channel_id: Option<Uuid>,
    pub principal_id: Option<Uuid>,
    pub thread_id: Option<Uuid>,
}

pub(in crate::adapters::persistence) fn association_columns(
    association: RelatedAssociation,
) -> AssociationColumns {
    let target = association.target();
    AssociationColumns {
        channel_id: target.and_then(AddressTarget::desk_id),
        principal_id: target
            .and_then(AddressTarget::principal_id)
            .map(PrincipalId::as_uuid),
        thread_id: association.thread_id().map(RelatedThreadId::as_uuid),
    }
}

/// A thread always has exactly one tenant-scoped target; a NULL desk alone is not company scope.
pub(in crate::adapters::persistence) fn association_from_columns(
    columns: AssociationColumns,
) -> AppResult<RelatedAssociation> {
    if columns.channel_id.is_none() && columns.principal_id.is_none() {
        return if columns.thread_id.is_none() {
            Ok(RelatedAssociation::Company)
        } else {
            Err(invalid())
        };
    }
    let target = AddressTarget::from_parts(
        columns.channel_id,
        columns.principal_id.map(PrincipalId::new),
    )
    .ok_or_else(invalid)?;
    Ok(match (target, columns.thread_id) {
        (target, Some(thread)) => RelatedAssociation::Thread {
            target,
            thread_id: RelatedThreadId::new(thread),
        },
        (AddressTarget::Desk(channel), None) => {
            RelatedAssociation::Channel(RelatedChannelId::new(channel))
        }
        (AddressTarget::Principal(principal), None) => RelatedAssociation::Principal(principal),
    })
}
