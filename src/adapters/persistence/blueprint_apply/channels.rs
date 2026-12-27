//! Desk and room steps through the channel and room owners. Every channel write passes the
//! product's spam interlock first (`check_spam_interlock`), as the channel use case does.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context, unbound};
use crate::adapters::persistence::{channel, channel_edit, room};
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::document::DeskAccess;
use crate::application::blueprint::operation::{
    ChannelChanges, ChannelRef, ChannelSettings, PrincipalRef, UnitRef,
};
use crate::application::ports::channel::{
    ChannelUpdate, ChannelWrite, RoomCreate, RoomRosterChange,
};
use crate::application::workflow::WorkflowActor;
use crate::domain::workflow::CompanyId;
use crate::entities::channel::{Channel, ChannelAccessMode, PUBLIC_PARTICIPANT};
use crate::entities::creation::CreationProvenance;
use crate::entities::department::DepartmentId;
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{ChannelSlug, EmailAddress};

/// The desk a unit this plan created was provisioned with, set up as stated.
pub(super) async fn set_up_own_desk(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    unit: &str,
    slug: Option<&ChannelSlug>,
    settings: &ChannelSettings,
) -> AppResult<()> {
    let unit = bound.units.get(unit).copied().ok_or_else(unbound)?;
    let desk = own_desk_on(tx, context.company(), unit).await?;
    let live = channel_on(tx, context.company(), desk).await?;
    let mut write = live_write(&live);
    if let Some(slug) = slug {
        write.slug = slug.to_string();
    }
    settle(&mut write, settings);
    update_on(tx, context, desk, write).await
}

pub(super) async fn create_desk(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    unit: &UnitRef,
    slug: &ChannelSlug,
    settings: &ChannelSettings,
) -> AppResult<()> {
    let id = Uuid::new_v4();
    let mut write = new_write(slug, bound.unit(unit)?, context.actor());
    settle(&mut write, settings);
    interlock(context, &write)?;
    if let Some(setup) = context.setup {
        channel::create_setup_channel_on(
            tx,
            setup.authority,
            context.actor(),
            context.company(),
            id,
            &write,
        )
        .await?;
    } else {
        channel::create_channel_on(tx, context.actor(), context.company().as_uuid(), id, &write)
            .await?;
    }
    bound.channels.insert(slug.to_string(), id);
    Ok(())
}

/// A desk's or room's changed settings over its live write.
pub(super) async fn update(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    desk: Uuid,
    changes: &ChannelChanges,
) -> AppResult<()> {
    let live = channel_on(tx, context.company(), desk).await?;
    let mut write = live_write(&live);
    change(&mut write, &live, changes);
    update_on(tx, context, desk, write).await
}

pub(super) async fn create_room(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    unit: &UnitRef,
    slug: &ChannelSlug,
    settings: &ChannelSettings,
) -> AppResult<()> {
    let mut write = new_write(slug, bound.unit(unit)?, context.actor());
    settle(&mut write, settings);
    interlock(context, &write)?;
    let create = RoomCreate {
        settings: write,
        members: Vec::new(),
    };
    // Boxed: a room's creation provisions its thread and roster.
    let id = if let Some(setup) = context.setup {
        Box::pin(room::create_setup_room_on(
            tx,
            setup.authority,
            context.actor(),
            context.company(),
            create,
        ))
        .await?
    } else {
        Box::pin(room::create_room_on(
            tx,
            context.actor(),
            context.company().as_uuid(),
            create,
        ))
        .await?
    };
    bound.channels.insert(slug.to_string(), id);
    Ok(())
}

pub(super) async fn add_room_member(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    room: &ChannelRef,
    principal: &PrincipalRef,
) -> AppResult<()> {
    if let Some(setup) = context.setup {
        return room::add_setup_room_member_on(
            tx,
            setup.authority,
            context.actor(),
            context.company(),
            bound.channel(room)?,
            bound.principal(principal)?,
        )
        .await;
    }
    let change = RoomRosterChange::Add(bound.principal(principal)?);
    Box::pin(room::change_room_roster_on(
        tx,
        context.actor(),
        context.company().as_uuid(),
        bound.channel(room)?,
        change,
    ))
    .await
}

pub(super) async fn remove_room_member(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    room: Uuid,
    principal: PrincipalId,
) -> AppResult<()> {
    Box::pin(room::change_room_roster_on(
        tx,
        context.actor(),
        context.company().as_uuid(),
        room,
        RoomRosterChange::Remove(principal),
    ))
    .await
}

/// The channel use case's refusal of a public channel on a server with no spam scanning (F1).
/// A blueprint carries no confirmation that scanning is off, so it never overrides it.
fn interlock(context: &Context<'_>, write: &ChannelWrite) -> AppResult<()> {
    crate::use_cases::channel::check_spam_interlock(write, context.command.spam, false)
}

async fn update_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    desk: Uuid,
    write: ChannelWrite,
) -> AppResult<()> {
    interlock(context, &write)?;
    let update = ChannelUpdate {
        actor: context.actor(),
        company_id: context.company().as_uuid(),
        channel_id: desk,
        write,
    };
    if let Some(setup) = context.setup {
        return Box::pin(channel_edit::update_setup_channel_on(
            tx,
            &update,
            context.hold.edit_budget(),
            setup.authority,
        ))
        .await
        .map(|_| ());
    }
    // Boxed: a settings edit refreshes reviewer routing.
    Box::pin(channel_edit::update_channel_on(
        tx,
        &update,
        // Inside the apply's hold (10B-C006 item 4), not the edit's own 2 s and 30 s.
        context.hold.edit_budget(),
    ))
    .await
    .map(|_| ())
}

/// A new desk or room of `unit` before its stated settings.
fn new_write(slug: &ChannelSlug, unit: DepartmentId, actor: WorkflowActor) -> ChannelWrite {
    ChannelWrite {
        name: String::new(),
        description: None,
        slug: slug.to_string(),
        alias_slugs: Vec::new(),
        participant_emails: None,
        enabled: true,
        add_3rd_party: false,
        created_by: Some(CreationProvenance::user(actor.user_id())),
        department_id: Some(unit),
    }
}

/// The live channel as a whole write: the owner replaces every setting it is given.
fn live_write(channel: &Channel) -> ChannelWrite {
    ChannelWrite {
        name: channel.name.clone(),
        description: channel.description.clone(),
        slug: channel.slug.to_string(),
        alias_slugs: channel
            .alias_slugs
            .iter()
            .map(ToString::to_string)
            .collect(),
        participant_emails: channel
            .participant_emails
            .as_ref()
            .map(|emails| emails.iter().map(ToString::to_string).collect()),
        enabled: channel.enabled,
        add_3rd_party: channel.add_3rd_party,
        created_by: None,
        department_id: Some(channel.department_id),
    }
}

/// Stated settings of a desk or room the plan sets up or creates.
fn settle(write: &mut ChannelWrite, settings: &ChannelSettings) {
    if let Some(name) = &settings.name {
        write.name = name.clone();
    }
    if let Some(description) = &settings.description {
        write.description = Some(description.clone());
    }
    if let Some(aliases) = &settings.aliases {
        write.alias_slugs = aliases.iter().map(ToString::to_string).collect();
    }
    if settings.access.is_some() || settings.allowlist.is_some() {
        write.participant_emails = participants(
            settings.access.unwrap_or(DeskAccess::Members),
            settings.allowlist.as_deref().unwrap_or_default(),
        );
    }
    if let Some(enabled) = settings.enabled {
        write.enabled = enabled;
    }
    if let Some(third_parties) = settings.third_parties {
        write.add_3rd_party = third_parties;
    }
}

fn change(write: &mut ChannelWrite, live: &Channel, changes: &ChannelChanges) {
    if let Some(change) = &changes.slug {
        write.slug = change.to.to_string();
    }
    if let Some(change) = &changes.aliases {
        write.alias_slugs = change.to.iter().map(ToString::to_string).collect();
    }
    if let Some(change) = &changes.name {
        write.name = change.to.clone();
    }
    if let Some(change) = &changes.description {
        write.description = change.to.clone();
    }
    if changes.access.is_some() || changes.allowlist.is_some() {
        let access = changes.access.as_ref().map_or(
            match live.access_mode {
                ChannelAccessMode::Members => DeskAccess::Members,
                ChannelAccessMode::Public => DeskAccess::Public,
            },
            |change| change.to,
        );
        let allowlist: Vec<EmailAddress> = match &changes.allowlist {
            Some(change) => change.to.clone(),
            None => live
                .participant_emails
                .iter()
                .flatten()
                .filter(|email| email.as_str() != PUBLIC_PARTICIPANT)
                .cloned()
                .collect(),
        };
        write.participant_emails = participants(access, &allowlist);
    }
    if let Some(change) = &changes.enabled {
        write.enabled = change.to;
    }
    if let Some(change) = &changes.third_parties {
        write.add_3rd_party = change.to;
    }
}

/// Export's reading of `participant_emails`, reversed: the allowlist, and the public marker for
/// public access.
fn participants(access: DeskAccess, allowlist: &[EmailAddress]) -> Option<Vec<String>> {
    let mut emails: Vec<String> = allowlist.iter().map(ToString::to_string).collect();
    if access == DeskAccess::Public {
        emails.push(PUBLIC_PARTICIPANT.to_owned());
    }
    (!emails.is_empty()).then_some(emails)
}

/// The company's channel `channel` (F3: scoped to the company like every other read here).
async fn channel_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    id: Uuid,
) -> AppResult<Channel> {
    let query = format!(
        "{} WHERE channel.company_id = $1 AND channel.id = $2",
        channel::CHANNEL_SELECT
    );
    sqlx::query_as::<_, channel::ChannelDb>(&query)
        .bind(company.as_uuid())
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(crate::use_cases::channel::channel_not_found)?
        .try_into()
}

/// The desk a unit's creation provisioned, from its provisioning record (01 decision 8).
pub(super) async fn own_desk_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    unit: DepartmentId,
) -> AppResult<Uuid> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT (result -> 'channel' ->> 'id')::uuid FROM workflow_provisioning_commands \
         WHERE company_id = $1 AND command_key = $2",
    )
    .bind(company.as_uuid())
    .bind(crate::adapters::persistence::workflow::provisioning::department_desk_key(unit))
    .fetch_optional(&mut **tx)
    .await?
    .flatten()
    .ok_or_else(|| AppError::Internal("a created unit has no own desk".into()))
}
