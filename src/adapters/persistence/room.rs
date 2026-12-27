//! Rooms (plan 09 p01): a room is a channel of kind `room` whose roster is the only source of its
//! access. The database materializes each roster row's `view`/`participate` grants and refuses
//! every other grant on a room (`guard_room_member`, `room_member_grants`,
//! `guard_channel_grant_kind`), so these writers only decide *who* and *whether*.
//!
//! Lock order, as the channel edit's: the actor account, the company and the actor's authority,
//! the owning unit (active), the roster principals in id order (`FOR KEY SHARE`, so a demotion in
//! flight finishes first), the room's settings gate, then the room row. A roster change moves the
//! room's settings revision, so a message routed under the old roster is refused at its commit.
use crate::adapters::persistence::workflow::provisioning::{
    provision_room_member_on, set_room_actor_on,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    PostgresPersistence,
    administration::management_role_on,
    channel::{insert_desk_addresses, load_channel, write_channel_email_binding},
    channel_gate::{ChannelGateAccess, ChannelGateKey, acquire_channel_gate_on},
    department::{AdministrationEvent, record_administration_on},
    department_desks::prelock_room_owner_on,
};
use crate::app_error::{AppError, AppResult};
use crate::application::ports::administration::{ManagementRole, ManagementTarget};
use crate::application::ports::channel::{RoomCreate, RoomRosterChange};
use crate::application::workflow::WorkflowActor;
use crate::domain::workflow::CompanyId;
use crate::entities::{
    channel::{Channel, ChannelKind, RoomMember},
    creation::CreationProvenance,
    department::DepartmentId,
    participant::PrincipalKind,
    transport::PrincipalId,
};
use crate::use_cases::channel::channel_not_found;
use crate::use_cases::department::department_not_found;

/// The actor's account, then their company authority and the role with which they manage `unit`.
async fn begin_room_write<'a>(
    persistence: &'a PostgresPersistence,
    company: CompanyId,
    actor: WorkflowActor,
    unit: Option<DepartmentId>,
) -> AppResult<(Transaction<'a, Postgres>, Option<ManagementRole>)> {
    let mut tx = super::workflow::management::begin(persistence, company, actor).await?;
    let role = room_authority_on(&mut tx, company, actor, unit).await?;
    Ok((tx, role))
}

/// The actor's company authority and the role with which they manage `unit`, on a transaction
/// that already holds the actor's account.
async fn room_authority_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    unit: Option<DepartmentId>,
) -> AppResult<Option<ManagementRole>> {
    super::workflow::authority::authorize_person_with_locks(
        tx,
        company,
        actor,
        super::workflow::row_locks::RowLocks::Wait,
    )
    .await?;
    match unit {
        Some(unit) => {
            management_role_on(tx, actor.user_id(), company, ManagementTarget::Unit(unit)).await
        }
        None => Ok(None),
    }
}

/// Lock the principals a roster write touches, in id order.
async fn lock_principals_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    principals: &[PrincipalId],
) -> AppResult<()> {
    let mut ids: Vec<Uuid> = principals
        .iter()
        .map(|principal| principal.as_uuid())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "SELECT id FROM principals WHERE company_id = $1 AND id = ANY($2) \
         ORDER BY id FOR KEY SHARE",
    )
    .bind(company.as_uuid())
    .bind(&ids)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The roster guard's refusals, as the user-facing reasons they are.
fn roster_error(error: sqlx::Error) -> AppError {
    match error
        .as_database_error()
        .and_then(|database| database.constraint())
    {
        Some("room_members_principal") => AppError::BadRequest(
            "Only current people and agents of this company can be room members.".into(),
        ),
        Some("room_members_limit") => AppError::BadRequest(format!(
            "A room holds at most {} members, of which at most {} agents.",
            crate::entities::channel::MAX_ROOM_MEMBERS,
            crate::domain::workflow::MAX_MESSAGE_BINDINGS_PER_CHANNEL
        )),
        Some("room_members_pkey") => {
            AppError::BadRequest("That principal is already a member of this room.".into())
        }
        _ => AppError::from(error),
    }
}

async fn insert_member_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    room: Uuid,
    principal: PrincipalId,
    created_by: &serde_json::Value,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO room_members (company_id, channel_id, principal_id, created_by) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(company.as_uuid())
    .bind(room)
    .bind(principal.as_uuid())
    .bind(created_by)
    .execute(&mut **tx)
    .await
    .map_err(roster_error)?;
    Ok(())
}

pub(super) async fn create_room(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company_id: Uuid,
    room: RoomCreate,
) -> AppResult<Channel> {
    let mut tx =
        super::workflow::management::begin(persistence, CompanyId::new(company_id), actor).await?;
    let id = create_room_on(&mut tx, actor, company_id, room).await?;
    tx.commit().await?;
    load_channel(persistence, id)
        .await?
        .ok_or_else(|| AppError::Internal("Created room was not found".into()))
}

/// Create a room with its members on a caller's transaction that holds the actor's account (the
/// product command and a blueprint apply, plan 10 03C.5); the actor manages its unit.
pub(crate) async fn create_room_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company_id: Uuid,
    room: RoomCreate,
) -> AppResult<Uuid> {
    create_with_roster_on(tx, actor, company_id, room, None).await
}

pub(in crate::adapters::persistence) async fn create_setup_room_on(
    tx: &mut Transaction<'_, Postgres>,
    proof: &super::company::sandbox::BindingSetupAuthority,
    actor: WorkflowActor,
    company: CompanyId,
    room: RoomCreate,
) -> AppResult<Uuid> {
    create_with_roster_on(tx, actor, company.as_uuid(), room, Some(proof)).await
}

async fn create_with_roster_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company_id: Uuid,
    room: RoomCreate,
    proof: Option<&super::company::sandbox::BindingSetupAuthority>,
) -> AppResult<Uuid> {
    let company = CompanyId::new(company_id);
    let settings = room.settings;
    let unit = settings
        .department_id
        .ok_or_else(|| AppError::BadRequest("A room needs an owning department.".into()))?;
    if settings
        .participant_emails
        .as_ref()
        .is_some_and(|emails| !emails.is_empty())
        || settings.add_3rd_party
    {
        return Err(AppError::BadRequest(
            "A room admits its members only: no email allowlist, public intake or third parties."
                .into(),
        ));
    }
    let role = match proof {
        Some(proof) => proof.verify_unit_on(tx, company, actor, unit).await?,
        None => room_authority_on(tx, company, actor, Some(unit))
            .await?
            .ok_or_else(department_not_found)?,
    };
    prelock_room_owner_on(tx, company, unit).await?;
    lock_principals_on(tx, company, &room.members).await?;
    let id = Uuid::new_v4();
    let created_by = serde_json::to_value(CreationProvenance::user(actor.user_id()))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    sqlx::query(
        "INSERT INTO channels (id, company_id, name, description, access_mode, enabled, \
             add_3rd_party, created_by, department_id, kind) \
         VALUES ($1, $2, $3, $4, 'members', $5, false, $6, $7, $8)",
    )
    .bind(id)
    .bind(company_id)
    .bind(&settings.name)
    .bind(&settings.description)
    .bind(settings.enabled)
    .bind(&created_by)
    .bind(unit.as_uuid())
    .bind(ChannelKind::Room.as_str())
    .execute(&mut **tx)
    .await?;
    insert_desk_addresses(tx, company_id, id, &settings.slug, &settings.alias_slugs).await?;
    write_channel_email_binding(tx, company_id, id, &settings).await?;
    acquire_channel_gate_on(
        tx,
        ChannelGateKey::new(company_id, id),
        ChannelGateAccess::ChangeSettings,
    )
    .await?;
    record_administration_on(
        tx,
        company,
        actor,
        role,
        unit,
        AdministrationEvent::RoomCreated(id),
    )
    .await?;
    for member in &room.members {
        insert_member_on(tx, company, id, *member, &created_by).await?;
        if proof.is_none() {
            provision_room_member_on(tx, company, actor, id, *member).await?;
            record_administration_on(
                tx,
                company,
                actor,
                role,
                unit,
                AdministrationEvent::RoomMemberAdded(id, *member),
            )
            .await?;
        }
    }
    Ok(id)
}

/// Stage a roster entry. The setup binding/response pass installs responders with their mapped
/// seat after the entire local roster is present.
pub(in crate::adapters::persistence) async fn add_setup_room_member_on(
    tx: &mut Transaction<'_, Postgres>,
    proof: &super::company::sandbox::BindingSetupAuthority,
    actor: WorkflowActor,
    company: CompanyId,
    room: Uuid,
    principal: PrincipalId,
) -> AppResult<()> {
    let unit: Uuid = sqlx::query_scalar(
        "SELECT department_id FROM channels WHERE company_id=$1 AND id=$2 AND kind='room'",
    )
    .bind(company.as_uuid())
    .bind(room)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(channel_not_found)?;
    proof
        .verify_unit_on(tx, company, actor, DepartmentId::new(unit))
        .await?;
    lock_principals_on(tx, company, &[principal]).await?;
    let provenance = serde_json::to_value(CreationProvenance::user(actor.user_id()))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    insert_member_on(tx, company, room, principal, &provenance).await
}

pub(super) async fn change_room_roster(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company_id: Uuid,
    room_id: Uuid,
    change: RoomRosterChange,
) -> AppResult<()> {
    let mut tx =
        super::workflow::management::begin(persistence, CompanyId::new(company_id), actor).await?;
    change_room_roster_on(&mut tx, actor, company_id, room_id, change).await?;
    tx.commit().await?;
    Ok(())
}

/// Add or remove one room member on a caller's transaction that holds the actor's account (the
/// product command and a blueprint apply, plan 10 03C.5); the actor manages the room's unit.
pub(crate) async fn change_room_roster_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: WorkflowActor,
    company_id: Uuid,
    room_id: Uuid,
    change: RoomRosterChange,
) -> AppResult<()> {
    let company = CompanyId::new(company_id);
    room_authority_on(tx, company, actor, None).await?;
    // The company lock is held: a room's owner never changes, and a deletion waits for it.
    let unit: Uuid = sqlx::query_scalar(
        "SELECT department_id FROM channels WHERE company_id = $1 AND id = $2 AND kind = 'room'",
    )
    .bind(company_id)
    .bind(room_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(channel_not_found)?;
    let unit = DepartmentId::new(unit);
    let role = management_role_on(tx, actor.user_id(), company, ManagementTarget::Unit(unit))
        .await?
        .ok_or_else(channel_not_found)?;
    prelock_room_owner_on(tx, company, unit).await?;
    let principal = match change {
        RoomRosterChange::Add(principal) | RoomRosterChange::Remove(principal) => principal,
    };
    lock_principals_on(tx, company, &[principal]).await?;
    acquire_channel_gate_on(
        tx,
        ChannelGateKey::new(company_id, room_id),
        ChannelGateAccess::ChangeSettings,
    )
    .await?;
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM channels WHERE company_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(company_id)
    .bind(room_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(channel_not_found)?;
    let event = match change {
        RoomRosterChange::Add(principal) => {
            let created_by = serde_json::to_value(CreationProvenance::user(actor.user_id()))
                .map_err(|error| AppError::Internal(error.to_string()))?;
            insert_member_on(tx, company, room_id, principal, &created_by).await?;
            provision_room_member_on(tx, company, actor, room_id, principal).await?;
            AdministrationEvent::RoomMemberAdded(room_id, principal)
        }
        RoomRosterChange::Remove(principal) => {
            let removed = sqlx::query(
                "DELETE FROM room_members \
                  WHERE company_id = $1 AND channel_id = $2 AND principal_id = $3",
            )
            .bind(company_id)
            .bind(room_id)
            .bind(principal.as_uuid())
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if removed == 0 {
                return Err(AppError::NotFound(
                    "That principal is not a member of this room.".into(),
                ));
            }
            AdministrationEvent::RoomMemberRemoved(room_id, principal)
        }
    };
    record_administration_on(tx, company, actor, role, unit, event).await
}

/// Name the room's automation actor (gate 09R-P03-D1 D1.4): every active member binding moves to
/// `run_as` and the room's settings revision moves, under the room's settings gate, in one
/// transaction, with the roster change's lock prefix.
pub(super) async fn set_room_agent_actor(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company_id: Uuid,
    room_id: Uuid,
    run_as: WorkflowActor,
) -> AppResult<()> {
    let company = CompanyId::new(company_id);
    let (mut tx, _) = begin_room_write(persistence, company, actor, None).await?;
    let unit: Uuid = sqlx::query_scalar(
        "SELECT department_id FROM channels WHERE company_id = $1 AND id = $2 AND kind = 'room'",
    )
    .bind(company_id)
    .bind(room_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(channel_not_found)?;
    let unit = DepartmentId::new(unit);
    let role = management_role_on(
        &mut tx,
        actor.user_id(),
        company,
        ManagementTarget::Unit(unit),
    )
    .await?
    .ok_or_else(channel_not_found)?;
    prelock_room_owner_on(&mut tx, company, unit).await?;
    acquire_channel_gate_on(
        &mut tx,
        ChannelGateKey::new(company_id, room_id),
        ChannelGateAccess::ChangeSettings,
    )
    .await?;
    sqlx::query_scalar::<_, Uuid>(
        "UPDATE channels SET settings_revision = settings_revision + 1 \
         WHERE company_id = $1 AND id = $2 RETURNING id",
    )
    .bind(company_id)
    .bind(room_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(channel_not_found)?;
    if set_room_actor_on(&mut tx, company, actor, room_id, run_as).await? == 0 {
        return Err(AppError::BadRequest(
            "This room has no agents whose actor could be set.".into(),
        ));
    }
    record_administration_on(
        &mut tx,
        company,
        actor,
        role,
        unit,
        AdministrationEvent::RoomUpdated(room_id),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub(super) async fn room_members(
    persistence: &PostgresPersistence,
    company_id: Uuid,
    room_id: Uuid,
) -> AppResult<Vec<RoomMember>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        principal_id: Uuid,
        member_kind: String,
        created_at: chrono::DateTime<chrono::Utc>,
        label: String,
        ready: Option<bool>,
        actor_label: Option<String>,
    }
    // An agent can answer in the room when it holds an active member binding there (p03); that
    // binding's newest revision names the person it runs as.
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT member.principal_id, member.member_kind, member.created_at, \
                principal.display_label AS label, \
                CASE WHEN member.member_kind = 'agent' THEN EXISTS ( \
                    SELECT 1 FROM workflow_bindings AS binding \
                     WHERE binding.company_id = member.company_id \
                       AND binding.channel_id = member.channel_id \
                       AND binding.member_principal_id = member.principal_id AND binding.active) \
                END AS ready, actor.display_label AS actor_label \
           FROM room_members AS member \
           JOIN principals AS principal \
             ON principal.company_id = member.company_id AND principal.id = member.principal_id \
           LEFT JOIN LATERAL ( \
                SELECT person.display_label FROM workflow_bindings AS binding \
                  JOIN LATERAL (SELECT revision.run_as_user_id FROM workflow_binding_revisions AS revision \
                                 WHERE revision.company_id = binding.company_id \
                                   AND revision.binding_id = binding.id \
                                 ORDER BY revision.revision DESC LIMIT 1) AS current ON true \
                  JOIN principals AS person \
                    ON person.company_id = binding.company_id AND person.kind = 'person' \
                   AND person.user_id = current.run_as_user_id \
                 WHERE binding.company_id = member.company_id AND binding.channel_id = member.channel_id \
                   AND binding.member_principal_id = member.principal_id AND binding.active \
                 ORDER BY binding.id LIMIT 1) AS actor ON member.member_kind = 'agent' \
          WHERE member.company_id = $1 AND member.channel_id = $2 \
          ORDER BY member.created_at, member.principal_id",
    )
    .bind(company_id)
    .bind(room_id)
    .fetch_all(persistence.pool())
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(RoomMember {
                principal_id: PrincipalId::new(row.principal_id),
                kind: row
                    .member_kind
                    .parse::<PrincipalKind>()
                    .map_err(|error| AppError::Internal(error.to_string()))?,
                created_at: row.created_at,
                label: row.label,
                ready: row.ready,
                actor_label: row.actor_label,
            })
        })
        .collect()
}

/// The role with which `actor` manages a room being edited or deleted, for its audit row; `None`
/// for a desk (desk edits keep their own audit). The caller holds the company lock.
pub(super) async fn room_management_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    channel: Uuid,
) -> AppResult<Option<(DepartmentId, ManagementRole)>> {
    let unit: Option<Uuid> = sqlx::query_scalar(
        "SELECT department_id FROM channels WHERE company_id = $1 AND id = $2 AND kind = 'room'",
    )
    .bind(company.as_uuid())
    .bind(channel)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(unit) = unit.map(DepartmentId::new) else {
        return Ok(None);
    };
    let role = management_role_on(tx, actor.user_id(), company, ManagementTarget::Unit(unit))
        .await?
        .ok_or_else(channel_not_found)?;
    Ok(Some((unit, role)))
}

/// Record a room settings edit or deletion in its unit's administration history.
pub(super) async fn record_room_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    (unit, role): (DepartmentId, ManagementRole),
    event: AdministrationEvent,
) -> AppResult<()> {
    record_administration_on(tx, company, actor, role, unit, event).await
}
