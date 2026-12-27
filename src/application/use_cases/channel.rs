use std::sync::Arc;

use crate::application::ports::channel::{
    ChannelPersistence, ChannelUpdate, ChannelWrite, RoomCreate, RoomRosterChange,
};

#[cfg(test)]
use async_trait::async_trait;

use crate::entities::channel::ChannelKind;
use tracing::{info, instrument};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    entities::{
        channel::{
            Channel, PUBLIC_PARTICIPANT, RESERVED_SLUG_SUFFIXES, RESERVED_SUFFIX_SEPARATORS,
        },
        company::Company,
        creation::CreationProvenance,
        department::DepartmentId,
        participant::{IdentityProvenance, PrincipalAccessContext},
        transport::QualifiedIdentity,
        user::Viewer,
        value_objects::{ChannelSlug, CompanySlug, EmailAddress},
    },
    use_cases::agent::SpamScanning,
    use_cases::company::{CompanyPersistence, managed_company},
    use_cases::participant::{ParticipantPersistence, observe_access_context},
};

impl ChannelWrite {
    /// Trim and lower-case the fields that have canonical forms, and drop the blanks. Runs once,
    /// in the use case, so every entry point stores the same shape. A channel needs no agent: its
    /// automation is a workflow binding (P08-D4 §D4.7). Refusals name the channel's kind, since
    /// they are shown as written (09R-P05-B1-R1-F5).
    pub(crate) fn normalize(&mut self, kind: ChannelKind) -> AppResult<()> {
        self.name = self.name.trim().to_string();
        self.slug = self.slug.trim().to_lowercase().replace(' ', "-");
        let (noun, address, alias) = match kind {
            ChannelKind::Desk => ("desk", SlugKind::ChannelAddress, SlugKind::ChannelAlias),
            ChannelKind::Room => ("room", SlugKind::RoomAddress, SlugKind::RoomAlias),
        };

        if self.name.is_empty() {
            return Err(AppError::BadRequest(format!(
                "The {noun} name cannot be empty."
            )));
        }
        if self.slug.is_empty() {
            return Err(AppError::BadRequest(format!(
                "The {noun} address cannot be empty."
            )));
        }
        validate_slug(&self.slug, address)?;
        address_shape(&self.slug, address)?;
        self.normalize_alias_slugs(alias)?;

        if let Some(emails) = self.participant_emails.as_mut() {
            emails.retain_mut(|email| {
                *email = email.trim().to_lowercase();
                !email.is_empty() && email.contains('@')
            });
        }

        Ok(())
    }

    /// Aliases go through the same canonicalization and reserved-suffix rules as the primary
    /// slug, then lose blanks, duplicates and any repeat of the primary slug — the database
    /// would reject that last one as a self-collision.
    fn normalize_alias_slugs(&mut self, kind: SlugKind) -> AppResult<()> {
        let mut seen = std::collections::HashSet::new();
        let mut aliases = Vec::with_capacity(self.alias_slugs.len());

        for alias in std::mem::take(&mut self.alias_slugs) {
            let alias = alias.trim().to_lowercase().replace(' ', "-");
            if alias.is_empty() || alias == self.slug {
                continue;
            }
            validate_slug(&alias, kind)?;
            address_shape(&alias, kind)?;
            if seen.insert(alias.clone()) {
                aliases.push(alias);
            }
        }

        self.alias_slugs = aliases;
        Ok(())
    }

    /// Whether the participant list opens this channel to anyone — the only case the spam
    /// interlock applies to.
    pub(crate) fn is_public(&self) -> bool {
        self.participant_emails
            .as_ref()
            .is_some_and(|emails| emails.iter().any(|e| e == PUBLIC_PARTICIPANT))
    }
}

/// What a room's settings may never say (plan 09 01A.4): its roster is its only audience, and its
/// owning unit is the one it was created in. Shared by creation and by the generic edit, so a room
/// cannot be turned into a public or allowlisted desk through either.
fn check_room_settings(write: &ChannelWrite, owner: Option<DepartmentId>) -> AppResult<()> {
    if write
        .participant_emails
        .as_ref()
        .is_some_and(|emails| !emails.is_empty())
    {
        return Err(AppError::BadRequest(
            "A room admits its members only; it has no email allowlist or public intake.".into(),
        ));
    }
    if write.add_3rd_party {
        return Err(AppError::BadRequest(
            "A room never adds third parties copied on a message.".into(),
        ));
    }
    if let (Some(owner), Some(requested)) = (owner, write.department_id)
        && owner != requested
    {
        return Err(AppError::BadRequest(
            "A room stays in the department it was created in.".into(),
        ));
    }
    Ok(())
}

/// A channel open to `@public` must not be saved while the server has no spam scanning at all,
/// unless the caller explicitly says it knows. Create and update share this one copy, so the two
/// cannot come to refuse it in different words.
pub(crate) fn check_spam_interlock(
    write: &ChannelWrite,
    spam_scanning: SpamScanning,
    confirmed: bool,
) -> AppResult<()> {
    spam_scanning.check_public_ingress(write.is_public(), confirmed)
}

/// A channel belonging to another company is reported exactly like a missing one, so an id probe
/// cannot tell a foreign channel from a nonexistent one. See [`managed_company`].
/// How many addresses may receive email copies of one desk's chat messages.
pub const MAX_CHAT_MIRROR_RECIPIENTS: usize = 10;

/// Parses a desk editor's email-mirror list: entries separated by commas, semicolons or
/// whitespace, each one plain `local@domain` address, compared without case. `@public` and
/// anything with a display name, quotes or angle brackets are refused, so a list can only name
/// mailboxes.
pub fn parse_chat_mirror_recipients(raw: &str) -> AppResult<Vec<EmailAddress>> {
    let mut recipients: Vec<EmailAddress> = Vec::new();
    for entry in raw
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let address = entry.to_lowercase();
        let valid = address.len() <= 254
            && address.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty()
                    && !domain.is_empty()
                    && !domain.contains('@')
                    && domain.contains('.')
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
            })
            && address
                .chars()
                .all(|c| c.is_ascii_graphic() && !"<>\"(),:;[]\\".contains(c));
        if !valid {
            return Err(AppError::BadRequest(format!(
                "'{entry}' is not an email address."
            )));
        }
        let address = EmailAddress::from(address);
        if !recipients
            .iter()
            .any(|known| known.eq_ignore_case(&address))
        {
            recipients.push(address);
        }
    }
    if recipients.len() > MAX_CHAT_MIRROR_RECIPIENTS {
        return Err(AppError::BadRequest(format!(
            "At most {MAX_CHAT_MIRROR_RECIPIENTS} addresses may receive email copies of chat messages."
        )));
    }
    Ok(recipients)
}

pub fn channel_not_found() -> AppError {
    AppError::NotFound("Desk not found in this company.".into())
}

/// The ports the channel read rule needs, borrowed from whichever use case asks.
#[derive(Clone, Copy)]
pub(crate) struct ChannelReaders<'a> {
    pub(crate) companies: &'a dyn CompanyPersistence,
    pub(crate) channels: &'a dyn ChannelPersistence,
    pub(crate) participants: &'a dyn ParticipantPersistence,
}

/// What the viewer is to a company as a principal, or `None` if they are nothing to it.
async fn viewer_access(
    readers: &ChannelReaders<'_>,
    viewer: &Viewer,
    company_id: Uuid,
) -> AppResult<Option<PrincipalAccessContext>> {
    if readers
        .companies
        .company_access(viewer.user_id, company_id)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    readers
        .participants
        .access_context_for_user(company_id, viewer.user_id)
        .await
}

/// The one rule for "may this viewer read this channel": a member of its company whom
/// [`Channel::viewer_access`] lets in. `None` for an unknown channel, another company's channel and
/// a channel the viewer may not read alike; a lookup failure is an error, never a `None`.
pub(crate) async fn readable_channel(
    readers: &ChannelReaders<'_>,
    viewer: &Viewer,
    company_id: Uuid,
    channel_id: Uuid,
) -> AppResult<Option<Channel>> {
    let Some(access) = viewer_access(readers, viewer, company_id).await? else {
        return Ok(None);
    };
    let channel = readers.channels.get_by_id(channel_id).await?;
    Ok(channel.filter(|channel| channel.company_id == company_id && channel.viewer_access(access)))
}

/// Every channel of the company this viewer may read, by the same rule as [`readable_channel`].
pub(crate) async fn readable_channels(
    readers: &ChannelReaders<'_>,
    viewer: &Viewer,
    company_id: Uuid,
) -> AppResult<Vec<Channel>> {
    let Some(access) = viewer_access(readers, viewer, company_id).await? else {
        return Ok(Vec::new());
    };
    Ok(readers
        .channels
        .list_by_company_id(company_id)
        .await?
        .into_iter()
        .filter(|channel| channel.viewer_access(access))
        .collect())
}

/// One row of the desk workspace: a desk and whether the viewer manages it or may only read it.
#[derive(Debug, Clone)]
pub struct WorkspaceChannel {
    pub channel: Channel,
    pub managed: bool,
}

/// One row of the rooms list (09R-P05-D1 D1.1): a room the viewer may read or whose unit they
/// manage. A managed room the viewer cannot read shows configuration only.
#[derive(Debug, Clone)]
pub struct RoomRow {
    pub channel: Channel,
    pub managed: bool,
    pub readable: bool,
    /// The roster's size, read for every listed room at once.
    pub members: usize,
}

#[derive(Clone)]
pub struct ChannelUseCases {
    company_persistence: Arc<dyn CompanyPersistence>,
    channel_persistence: Arc<dyn ChannelPersistence>,
    spam_scanning: SpamScanning,
    participant_persistence: Arc<dyn ParticipantPersistence>,
}

impl ChannelUseCases {
    pub fn new(
        company_persistence: Arc<dyn CompanyPersistence>,
        channel_persistence: Arc<dyn ChannelPersistence>,
        participant_persistence: Arc<dyn ParticipantPersistence>,
        spam_scanning: SpamScanning,
    ) -> Self {
        Self {
            company_persistence,
            channel_persistence,
            participant_persistence,
            spam_scanning,
        }
    }

    async fn verify_company_manager(&self, user_id: Uuid, company_id: Uuid) -> AppResult<()> {
        managed_company(self.company_persistence.as_ref(), user_id, company_id).await?;
        Ok(())
    }

    async fn verify_unit_manager(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        unit: Option<crate::entities::department::DepartmentId>,
    ) -> AppResult<()> {
        use crate::application::ports::administration::{ManagementTarget, require_management};
        require_management(
            self.participant_persistence.as_ref(),
            user_id,
            crate::domain::workflow::CompanyId::new(company_id),
            unit.map_or(ManagementTarget::Root, ManagementTarget::Unit),
        )
        .await
        .map(drop)
    }

    #[instrument(skip_all)]
    pub async fn create_channel(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        mut write: ChannelWrite,
        confirm_spam_disabled: bool,
    ) -> AppResult<Channel> {
        self.verify_unit_manager(user_id, company_id, write.department_id)
            .await?;
        write.created_by = Some(CreationProvenance::user(user_id));

        write.normalize(ChannelKind::Desk)?;
        self.check_spam_interlock(&write, confirm_spam_disabled)?;

        info!(%company_id, "Creating channel");

        self.channel_persistence
            .create(
                crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                write,
            )
            .await
    }

    fn check_spam_interlock(
        &self,
        write: &ChannelWrite,
        confirm_spam_disabled: bool,
    ) -> AppResult<()> {
        check_spam_interlock(write, self.spam_scanning, confirm_spam_disabled)
    }

    #[instrument(skip_all)]
    pub async fn list_company_channels(
        &self,
        user_id: Uuid,
        company_id: Uuid,
    ) -> AppResult<Vec<Channel>> {
        self.verify_company_manager(user_id, company_id).await?;
        self.channel_persistence
            .list_by_company_id(company_id)
            .await
    }

    /// The desks a person manages: every desk whose department they manage (all of them for a
    /// root manager). For configuration lists and pickers; each write rechecks its own desk.
    #[instrument(skip_all)]
    pub async fn list_managed_channels(
        &self,
        user_id: Uuid,
        company_id: Uuid,
    ) -> AppResult<Vec<Channel>> {
        Ok(self
            .workspace_channels(user_id, company_id, None)
            .await?
            .into_iter()
            .filter_map(|desk| desk.managed.then_some(desk.channel))
            .collect())
    }

    /// The desk workspace list (Plan06 U6): the desks the viewer manages, then those they may only
    /// read, each marked. Requires managing at least one unit.
    #[instrument(skip_all)]
    pub async fn list_workspace_channels(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<Vec<WorkspaceChannel>> {
        self.workspace_channels(viewer.user_id, company_id, Some(viewer))
            .await
    }

    async fn workspace_channels(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        reader: Option<&Viewer>,
    ) -> AppResult<Vec<WorkspaceChannel>> {
        use crate::application::ports::administration::{ManagementTarget, require_management};
        let company = crate::domain::workflow::CompanyId::new(company_id);
        let participants = self.participant_persistence.as_ref();
        require_management(participants, user_id, company, ManagementTarget::AnyUnit).await?;
        let managed: std::collections::HashSet<_> = participants
            .managed_units(user_id, company)
            .await?
            .into_iter()
            .collect();
        let readable: std::collections::HashSet<Uuid> = match reader {
            Some(viewer) => self
                .list_readable_channels(viewer, company_id)
                .await?
                .into_iter()
                .map(|channel| channel.id)
                .collect(),
            None => Default::default(),
        };
        let (mut managed_desks, mut readable_desks) = (Vec::new(), Vec::new());
        for channel in self
            .channel_persistence
            .list_by_company_id(company_id)
            .await?
        {
            if managed.contains(&channel.department_id) {
                managed_desks.push(WorkspaceChannel {
                    channel,
                    managed: true,
                });
            } else if readable.contains(&channel.id) {
                readable_desks.push(WorkspaceChannel {
                    channel,
                    managed: false,
                });
            }
        }
        managed_desks.append(&mut readable_desks);
        Ok(managed_desks)
    }

    /// The rooms list (09R-P05-D1 D1.1): the rooms the viewer may read, and those in units they
    /// manage, each marked. Requires nothing beyond reading the company: a member who manages
    /// nothing sees the rooms they belong to.
    #[instrument(skip_all)]
    pub async fn list_room_rows(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<Vec<RoomRow>> {
        let company = crate::domain::workflow::CompanyId::new(company_id);
        let managed: std::collections::HashSet<_> = self
            .participant_persistence
            .managed_units(viewer.user_id, company)
            .await?
            .into_iter()
            .collect();
        let readable: std::collections::HashSet<Uuid> = self
            .list_readable_channels(viewer, company_id)
            .await?
            .into_iter()
            .filter(Channel::is_room)
            .map(|channel| channel.id)
            .collect();
        let mut rows: Vec<RoomRow> = self
            .channel_persistence
            .list_by_company_id(company_id)
            .await?
            .into_iter()
            .filter(Channel::is_room)
            .filter_map(|channel| {
                let row = RoomRow {
                    managed: managed.contains(&channel.department_id),
                    readable: readable.contains(&channel.id),
                    members: 0,
                    channel,
                };
                (row.managed || row.readable).then_some(row)
            })
            .collect();
        let ids: Vec<Uuid> = rows.iter().map(|row| row.channel.id).collect();
        let counts = self
            .channel_persistence
            .room_member_counts(company_id, &ids)
            .await?;
        for row in &mut rows {
            row.members = counts.get(&row.channel.id).copied().unwrap_or(0);
        }
        Ok(rows)
    }

    /// Manager-only reads use the same visibility decision as the mailbox.
    pub async fn list_managed_readable_channels(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<Vec<Channel>> {
        self.verify_company_manager(viewer.user_id, company_id)
            .await?;
        self.list_readable_channels(viewer, company_id).await
    }

    /// Every channel of `company_id` this viewer may read.
    ///
    /// The read counterpart of [`ChannelUseCases::list_company_channels`]: that one is for the
    /// pages that *configure* channels and stays owner-or-admin, this one is what the mailbox lists,
    /// and a restricted channel simply is not in it for a colleague who is not a participant.
    #[instrument(skip_all)]
    pub async fn list_readable_channels(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<Vec<Channel>> {
        readable_channels(&self.readers(), viewer, company_id).await
    }

    /// One channel, if this viewer may read it.
    ///
    /// Answers `None` for "no such channel", "not your company" and "not yours to read" alike:
    /// telling them apart would let anyone probe ids to learn which channels a company runs.
    #[instrument(skip_all)]
    pub async fn get_readable_channel(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        channel_id: Uuid,
    ) -> AppResult<Option<Channel>> {
        readable_channel(&self.readers(), viewer, company_id, channel_id).await
    }

    fn readers(&self) -> ChannelReaders<'_> {
        ChannelReaders {
            companies: self.company_persistence.as_ref(),
            channels: self.channel_persistence.as_ref(),
            participants: self.participant_persistence.as_ref(),
        }
    }

    #[instrument(skip_all)]
    pub async fn get_company_channel(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        channel_id: Uuid,
    ) -> AppResult<Option<Channel>> {
        let channel = self.channel_persistence.get_by_id(channel_id).await?;
        if let Some(ref ch) = channel
            && ch.company_id != company_id
        {
            return Ok(None);
        }
        if let Some(channel) = &channel {
            self.verify_unit_manager(user_id, company_id, Some(channel.department_id))
                .await?;
        }
        Ok(channel)
    }

    pub fn channel_persistence(&self) -> &Arc<dyn ChannelPersistence> {
        &self.channel_persistence
    }

    pub async fn update_channel(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        channel_id: Uuid,
        write: ChannelWrite,
        confirm_spam_disabled: bool,
    ) -> AppResult<Channel> {
        Ok(self
            .update_channel_with_effects(
                user_id,
                company_id,
                channel_id,
                write,
                confirm_spam_disabled,
            )
            .await?
            .channel)
    }

    #[instrument(skip_all)]
    pub async fn update_channel_with_effects(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        channel_id: Uuid,
        mut write: ChannelWrite,
        confirm_spam_disabled: bool,
    ) -> AppResult<crate::application::ports::channel::UpdatedChannel> {
        let channel = self
            .channel_persistence
            .get_by_id(channel_id)
            .await?
            .ok_or_else(channel_not_found)?;

        if channel.company_id != company_id {
            return Err(channel_not_found());
        }
        self.verify_unit_manager(user_id, company_id, Some(channel.department_id))
            .await?;
        if let Some(unit) = write.department_id
            && unit != channel.department_id
        {
            self.verify_unit_manager(user_id, company_id, Some(unit))
                .await?;
        }

        write.normalize(channel.kind)?;
        if channel.is_room() {
            check_room_settings(&write, Some(channel.department_id))?;
        }
        self.check_spam_interlock(&write, confirm_spam_disabled)?;

        info!(%channel_id, %company_id, enabled = write.enabled, "Updating channel");

        self.channel_persistence
            .update_with_effects(ChannelUpdate {
                actor: crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                channel_id,
                write,
            })
            .await
    }

    /// Create a room (plan 09 01B.2): a manager of the owning unit names it and chooses its
    /// people and agents. Persistence rechecks management under the company lock, and the
    /// database guards the roster.
    #[instrument(skip_all)]
    pub async fn create_room(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        mut room: RoomCreate,
    ) -> AppResult<Channel> {
        let Some(unit) = room.settings.department_id else {
            return Err(AppError::BadRequest(
                "A room needs an owning department.".into(),
            ));
        };
        self.verify_unit_manager(user_id, company_id, Some(unit))
            .await?;
        room.settings.created_by = Some(CreationProvenance::user(user_id));
        room.settings.normalize(ChannelKind::Room)?;
        check_room_settings(&room.settings, None)?;
        let mut seen = std::collections::HashSet::new();
        room.members.retain(|member| seen.insert(*member));
        if room.members.len() > crate::entities::channel::MAX_ROOM_MEMBERS {
            return Err(AppError::BadRequest(format!(
                "A room holds at most {} members.",
                crate::entities::channel::MAX_ROOM_MEMBERS
            )));
        }
        info!(%company_id, members = room.members.len(), "Creating room");
        self.channel_persistence
            .create_room(
                crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                room,
            )
            .await
    }

    /// Add or remove one room member. Management of the room's unit is rechecked in persistence;
    /// a desk or another company's channel is reported as not found.
    #[instrument(skip_all)]
    pub async fn change_room_roster(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        room_id: Uuid,
        change: RoomRosterChange,
    ) -> AppResult<()> {
        let room = self
            .channel_persistence
            .get_by_id(room_id)
            .await?
            .filter(|channel| channel.company_id == company_id && channel.is_room())
            .ok_or_else(channel_not_found)?;
        self.verify_unit_manager(user_id, company_id, Some(room.department_id))
            .await?;
        info!(%company_id, %room_id, ?change, "Changing room roster");
        self.channel_persistence
            .change_room_roster(
                crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                room_id,
                change,
            )
            .await
    }

    /// Name the room's automation actor. Management of the room's unit, and the run-as rule (only
    /// the owner names someone else), are rechecked in persistence.
    #[instrument(skip_all)]
    pub async fn set_room_agent_actor(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        room_id: Uuid,
        run_as: Uuid,
    ) -> AppResult<()> {
        let room = self
            .channel_persistence
            .get_by_id(room_id)
            .await?
            .filter(|channel| channel.company_id == company_id && channel.is_room())
            .ok_or_else(channel_not_found)?;
        self.verify_unit_manager(user_id, company_id, Some(room.department_id))
            .await?;
        info!(%company_id, %room_id, "Setting the room's automation actor");
        self.channel_persistence
            .set_room_agent_actor(
                crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                room_id,
                crate::application::workflow::WorkflowActor::authenticated(run_as)?,
            )
            .await
    }

    /// Pause agent work on one room thread (plan 09 p03 D1.12): its queued and running agent turns
    /// end `room.paused` and new agent requests are refused until a person resumes it. Room reading
    /// and human posts continue. A person room participant or the owner may pause; the authority
    /// is checked in persistence under the company lock, and anyone else gets not found.
    #[instrument(skip_all)]
    pub async fn pause_room_thread(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
    ) -> AppResult<()> {
        info!(%company_id, %room_id, %thread_id, "Pausing agent work on a room thread");
        self.channel_persistence
            .set_room_thread_paused(
                crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                room_id,
                thread_id,
                true,
            )
            .await
    }

    /// Resume agent work on a paused room thread: new requests are accepted again; turns the
    /// pause cancelled never restart. Same authority as [`Self::pause_room_thread`].
    #[instrument(skip_all)]
    pub async fn resume_room_thread(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
    ) -> AppResult<()> {
        info!(%company_id, %room_id, %thread_id, "Resuming agent work on a room thread");
        self.channel_persistence
            .set_room_thread_paused(
                crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                room_id,
                thread_id,
                false,
            )
            .await
    }

    /// A room thread's discussions with their turns and shared limits (09R-P04-D1 D1.7), for
    /// someone who may read the room; nobody else learns whether it exists.
    #[instrument(skip_all)]
    pub async fn room_discussions(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        limit: usize,
    ) -> AppResult<Vec<crate::entities::channel::RoomDiscussion>> {
        match self
            .get_readable_channel(viewer, company_id, room_id)
            .await?
        {
            Some(room) if room.is_room() => {}
            _ => return Err(channel_not_found()),
        }
        self.channel_persistence
            .room_discussions(company_id, room_id, thread_id, limit)
            .await
    }

    /// A room's roster, for someone who may read the room or manage its unit; nobody else learns
    /// whether it exists.
    #[instrument(skip_all)]
    pub async fn room_members(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        room_id: Uuid,
    ) -> AppResult<Vec<crate::entities::channel::RoomMember>> {
        let room = match self
            .get_readable_channel(viewer, company_id, room_id)
            .await?
        {
            Some(room) => room,
            None => match self
                .get_company_channel(viewer.user_id, company_id, room_id)
                .await
            {
                Ok(Some(room)) => room,
                Ok(None) | Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {
                    return Err(channel_not_found());
                }
                Err(error) => return Err(error),
            },
        };
        if !room.is_room() {
            return Err(channel_not_found());
        }
        self.channel_persistence
            .room_members(company_id, room_id)
            .await
    }

    /// The desk's email-mirror recipients, for a unit manager of the desk (finding 01 #4).
    pub async fn chat_mirror_recipients(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        channel_id: Uuid,
    ) -> AppResult<Vec<EmailAddress>> {
        let channel = self.managed_desk(user_id, company_id, channel_id).await?;
        self.channel_persistence
            .chat_mirror_recipients(company_id, channel.id)
            .await
    }

    /// Replaces the desk's email-mirror recipients from a free-text list, for a unit manager of
    /// the desk. Every address is validated; an empty list turns the email mirror off.
    pub async fn set_chat_mirror_recipients(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        channel_id: Uuid,
        raw: &str,
    ) -> AppResult<Vec<EmailAddress>> {
        let channel = self.managed_desk(user_id, company_id, channel_id).await?;
        let recipients = parse_chat_mirror_recipients(raw)?;
        self.channel_persistence
            .set_chat_mirror_recipients(company_id, channel.id, &recipients)
            .await?;
        Ok(recipients)
    }

    async fn managed_desk(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        channel_id: Uuid,
    ) -> AppResult<Channel> {
        let channel = self
            .channel_persistence
            .get_by_id(channel_id)
            .await?
            .filter(|channel| channel.company_id == company_id && !channel.is_room())
            .ok_or_else(channel_not_found)?;
        self.verify_unit_manager(user_id, company_id, Some(channel.department_id))
            .await?;
        Ok(channel)
    }

    #[instrument(skip_all)]
    pub async fn delete_channel(
        &self,
        user_id: Uuid,
        company_id: Uuid,
        channel_id: Uuid,
    ) -> AppResult<()> {
        let channel = self
            .channel_persistence
            .get_by_id(channel_id)
            .await?
            .ok_or_else(channel_not_found)?;

        if channel.company_id != company_id {
            return Err(channel_not_found());
        }
        self.verify_unit_manager(user_id, company_id, Some(channel.department_id))
            .await?;

        info!("Deleting channel {} for company {}", channel_id, company_id);
        self.channel_persistence
            .delete(
                crate::application::workflow::WorkflowActor::authenticated(user_id)?,
                company_id,
                channel_id,
            )
            .await
    }

    #[instrument(skip_all)]
    pub async fn preview_inbound_route(
        &self,
        company_slug: CompanySlug,
        channel_slug: ChannelSlug,
        sender: QualifiedIdentity,
    ) -> AppResult<InboundRoutePreview> {
        let company = self.company_persistence.get_by_slug(&company_slug).await?;
        let channel = self
            .channel_persistence
            .get_by_company_slug_and_channel_slug(&company_slug, &channel_slug)
            .await?;
        let sender_authorized = match (company.as_ref(), channel.as_ref()) {
            (Some(company), Some(channel)) => {
                let context = observe_access_context(
                    self.participant_persistence.as_ref(),
                    company.id,
                    &sender,
                    IdentityProvenance::TransportIngress,
                )
                .await?;
                channel.participant_access(context).authorized
            }
            _ => false,
        };
        Ok(InboundRoutePreview {
            resolved: company.is_some() && channel.is_some() && sender_authorized,
            sender_authorized,
            company_slug,
            channel_slug,
            company,
            channel,
        })
    }
}

#[derive(Debug, Clone)]
pub struct InboundRoutePreview {
    pub resolved: bool,
    pub sender_authorized: bool,
    pub company_slug: CompanySlug,
    pub channel_slug: ChannelSlug,
    pub company: Option<Company>,
    pub channel: Option<Channel>,
}

/// Which field a slug came from, so a rejection can name the input the user has to fix instead of
/// saying "slug" for three different form fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlugKind {
    ChannelAddress,
    ChannelAlias,
    RoomAddress,
    RoomAlias,
    AgentSlug,
    DepartmentAddress,
    PersonAddress,
}

impl SlugKind {
    fn noun(self) -> &'static str {
        match self {
            SlugKind::ChannelAddress => "desk address",
            SlugKind::ChannelAlias => "desk alias",
            SlugKind::RoomAddress => "room address",
            SlugKind::RoomAlias => "room alias",
            SlugKind::AgentSlug => "agent slug",
            SlugKind::DepartmentAddress => "department address",
            SlugKind::PersonAddress => "address",
        }
    }
}

/// A name turned into slug characters: lowercase ASCII letters and digits, with every run of
/// anything else collapsed to one `-`. Onboarding names its agents and desks with it, and a
/// person's first address is derived from it.
pub fn slugify(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// The longest base a derived person address takes, leaving room for a `-<n>` or `-<8 hex>`
/// suffix when the base is already taken in the company.
const PERSON_ADDRESS_BASE_CHARS: usize = 48;

/// The address a person is first given in a company, derived from their account name.
///
/// Truncating can leave a trailing separator, so the result is trimmed again after the cut and
/// then checked against the same shape `addresses_slug_format` enforces; anything that still
/// fails, or that slug validation refuses (a reserved suffix), becomes `member`.
pub fn person_address_base(username: &str) -> String {
    let slug = slugify(username);
    let cut: String = slug.chars().take(PERSON_ADDRESS_BASE_CHARS).collect();
    let candidate = cut.trim_matches('-');
    if is_address_slug(candidate) && validate_slug(candidate, SlugKind::PersonAddress).is_ok() {
        candidate.to_owned()
    } else {
        "member".to_owned()
    }
}

/// Refuse, as the person's input, an address the `addresses_slug_format` constraint would reject
/// as a database error.
fn address_shape(slug: &str, kind: SlugKind) -> AppResult<()> {
    if is_address_slug(slug) {
        return Ok(());
    }
    Err(AppError::BadRequest(format!(
        "Invalid {} '{slug}': use lowercase letters, digits and inner hyphens.",
        kind.noun()
    )))
}

/// The shape `addresses_slug_format` enforces: lowercase ASCII letters, digits and inner `-`,
/// starting and ending with a letter or digit.
pub fn is_address_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    let edge = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    matches!((bytes.first(), bytes.last()), (Some(first), Some(last)) if edge(first) && edge(last))
        && bytes.iter().all(|b| edge(b) || *b == b'-')
}

/// A malformed slug is user input, not a server fault, so every rejection here is a
/// [`AppError::BadRequest`] — `Internal` renders as a bare "Internal error" with the message
/// dropped, which is exactly what the person filling in the form needs to see.
pub fn validate_slug(slug: &str, kind: SlugKind) -> AppResult<()> {
    let slug_clean = slug.trim().to_lowercase().replace(' ', "-");
    if slug_clean.is_empty() {
        return Err(AppError::BadRequest(format!(
            "The {} cannot be empty.",
            kind.noun()
        )));
    }

    for suffix in RESERVED_SLUG_SUFFIXES {
        let reserved = slug_clean == *suffix
            || RESERVED_SUFFIX_SEPARATORS
                .iter()
                .any(|separator| slug_clean.ends_with(&format!("{separator}{suffix}")));
        if reserved {
            return Err(AppError::BadRequest(format!(
                "Invalid {} '{}': it cannot be, or end with, one of the reserved suffixes {} \
                 (optionally preceded by '.', '+', '-' or '_'). Those mark an address as \
                 context-only, so an address named after one could never be replied to.",
                kind.noun(),
                slug_clean,
                RESERVED_SLUG_SUFFIXES.join(", ")
            )));
        }
    }

    Ok(())
}

pub fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let m = a_chars.len();
    let n = b_chars.len();

    let mut dp = vec![vec![0; n + 1]; m + 1];

    for (i, row) in dp.iter_mut().enumerate().take(m + 1) {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate().take(n + 1) {
        *cell = j;
    }

    for i in 1..=m {
        for j in 1..=n {
            let cost = if a_chars[i - 1] == b_chars[j - 1] {
                0
            } else {
                1
            };
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }

    dp[m][n]
}

pub fn find_similar_channel_slugs(target: &str, available: &[Channel]) -> Vec<ChannelSlug> {
    let target_clean = target.trim().to_lowercase();
    let mut matches: Vec<(usize, ChannelSlug)> = Vec::new();

    for slug in available.iter().flat_map(Channel::slugs) {
        let dist = levenshtein_distance(&target_clean, &slug.to_lowercase());
        let max_dist = (slug.len() / 2).max(2);
        if dist <= max_dist && dist > 0 {
            matches.push((dist, slug.clone()));
        }
    }

    matches.sort_by_key(|(d, _)| *d);
    matches.into_iter().map(|(_, slug)| slug).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding 01 #4: the email-mirror list names only plain mailboxes, deduplicated without
    /// case, bounded, and never `@public`.
    #[test]
    fn chat_mirror_recipients_are_plain_bounded_mailboxes() {
        let parsed = parse_chat_mirror_recipients(
            "Ops@Example.com, ops@example.com;\n support@example.co.uk",
        )
        .unwrap();
        let parsed: Vec<&str> = parsed.iter().map(|address| address.as_str()).collect();
        assert_eq!(parsed, vec!["ops@example.com", "support@example.co.uk"]);
        assert!(parse_chat_mirror_recipients("").unwrap().is_empty());
        for refused in [
            "@public",
            "not-an-address",
            "Ops <ops@example.com>",
            "\"ops\"@example.com",
            "ops@localhost",
            "a@b@example.com",
        ] {
            assert!(parse_chat_mirror_recipients(refused).is_err(), "{refused}");
        }
        let eleven: String = (0..11).map(|n| format!("user{n}@example.com ")).collect();
        assert!(parse_chat_mirror_recipients(&eleven).is_err());
    }

    use crate::adapters::protocols::email::EmailAddressParser;
    use crate::entities::channel::ChannelAccessMode;
    use crate::entities::company::Company;
    use crate::entities::company_member::CompanyMembership;
    use crate::entities::transport::AddressSelector;
    use crate::entities::value_objects::EmailAddress;
    use crate::use_cases::company_test_support::{MockCompanyPersistence, TeamByAddress};
    use crate::use_cases::participant::test_support::{
        InMemoryParticipantDirectory, email_allowlist_policy,
    };
    use chrono::Utc;
    use std::sync::Mutex;

    fn parse_platform_address(value: &str, domain: &str) -> Option<(CompanySlug, String)> {
        EmailAddressParser::new(domain).parse_platform_address(value)
    }

    fn parse_recipient_address_pipeline(
        value: &str,
        domain: &str,
    ) -> Option<(CompanySlug, Vec<ChannelSlug>, bool)> {
        let selection = EmailAddressParser::new(domain).parse(value)?;
        let company = selection.primary().company()?.clone();
        let channels = selection
            .selectors()
            .iter()
            .map(AddressSelector::channel)
            .cloned()
            .collect();
        Some((company, channels, selection.delivery().is_context_only()))
    }

    fn parse_recipient_address(value: &str, domain: &str) -> Option<(CompanySlug, ChannelSlug)> {
        parse_recipient_address_pipeline(value, domain)
            .and_then(|(company, channels, _)| channels.into_iter().next().map(|c| (company, c)))
    }

    struct MockChannelPersistence {
        channels: Mutex<Vec<Channel>>,
    }

    #[async_trait]
    impl ChannelPersistence for MockChannelPersistence {
        async fn create(
            &self,
            _actor: crate::application::workflow::WorkflowActor,
            company_id: Uuid,
            write: ChannelWrite,
        ) -> AppResult<Channel> {
            let channel = channel_from_write(Uuid::new_v4(), company_id, write);
            self.channels.lock().unwrap().push(channel.clone());
            Ok(channel)
        }

        async fn get_by_id(&self, id: Uuid) -> AppResult<Option<Channel>> {
            Ok(self
                .channels
                .lock()
                .unwrap()
                .iter()
                .find(|w| w.id == id)
                .cloned())
        }

        async fn get_by_company_slug_and_channel_slug(
            &self,
            _company_slug: &CompanySlug,
            channel_slug: &ChannelSlug,
        ) -> AppResult<Option<Channel>> {
            Ok(self
                .channels
                .lock()
                .unwrap()
                .iter()
                .find(|w| w.slug.eq_ignore_ascii_case(channel_slug))
                .cloned())
        }

        async fn list_departments(
            &self,
            _company_id: Uuid,
            _archived: crate::entities::department::ArchivedUnits,
        ) -> AppResult<Vec<crate::entities::department::Department>> {
            Ok(Vec::new())
        }

        async fn address_for_target(
            &self,
            company_id: Uuid,
            target: crate::entities::address::AddressTarget,
        ) -> AppResult<Option<crate::entities::address::ResolvedAddress>> {
            Ok(self
                .list_by_company_id(company_id)
                .await?
                .into_iter()
                .find(|desk| target == crate::entities::address::AddressTarget::Desk(desk.id))
                .map(|desk| crate::entities::address::ResolvedAddress {
                    slug: desk.slug,
                    target,
                }))
        }
        async fn address_targets(
            &self,
            company_id: Uuid,
            slugs: &[crate::entities::value_objects::ChannelSlug],
        ) -> AppResult<Vec<crate::entities::address::ResolvedAddress>> {
            Ok(crate::entities::address::desk_addresses(
                &self.list_by_company_id(company_id).await?,
                slugs,
            ))
        }

        async fn list_by_company_id(&self, company_id: Uuid) -> AppResult<Vec<Channel>> {
            Ok(self
                .channels
                .lock()
                .unwrap()
                .iter()
                .filter(|w| w.company_id == company_id)
                .cloned()
                .collect())
        }

        async fn update(&self, request: ChannelUpdate) -> AppResult<Channel> {
            let mut list = self.channels.lock().unwrap();
            let existing = list
                .iter_mut()
                .find(|w| w.id == request.channel_id && w.company_id == request.company_id)
                .ok_or_else(|| AppError::Internal("Not found".into()))?;
            *existing = Channel {
                created_at: existing.created_at,
                ..channel_from_write(request.channel_id, existing.company_id, request.write)
            };
            Ok(existing.clone())
        }

        async fn delete(
            &self,
            _actor: crate::application::workflow::WorkflowActor,
            _company_id: Uuid,
            id: Uuid,
        ) -> AppResult<()> {
            self.channels.lock().unwrap().retain(|w| w.id != id);
            Ok(())
        }

        async fn create_room(
            &self,
            _actor: crate::application::workflow::WorkflowActor,
            _company_id: uuid::Uuid,
            _room: crate::application::ports::channel::RoomCreate,
        ) -> crate::app_error::AppResult<crate::entities::channel::Channel> {
            Err(crate::app_error::AppError::Internal(
                "rooms are not part of this test double".into(),
            ))
        }

        async fn change_room_roster(
            &self,
            _actor: crate::application::workflow::WorkflowActor,
            _company_id: uuid::Uuid,
            _room_id: uuid::Uuid,
            _change: crate::application::ports::channel::RoomRosterChange,
        ) -> crate::app_error::AppResult<()> {
            Err(crate::app_error::AppError::Internal(
                "rooms are not part of this test double".into(),
            ))
        }
        async fn set_room_agent_actor(
            &self,
            _actor: crate::application::workflow::WorkflowActor,
            _company_id: uuid::Uuid,
            _room_id: uuid::Uuid,
            _run_as: crate::application::workflow::WorkflowActor,
        ) -> crate::app_error::AppResult<()> {
            Err(crate::app_error::AppError::Internal(
                "rooms are not part of this test double".into(),
            ))
        }

        async fn set_room_thread_paused(
            &self,
            _actor: crate::application::workflow::WorkflowActor,
            _company_id: uuid::Uuid,
            _room_id: uuid::Uuid,
            _thread_id: uuid::Uuid,
            _paused: bool,
        ) -> crate::app_error::AppResult<()> {
            Err(crate::app_error::AppError::Internal(
                "rooms are not part of this test double".into(),
            ))
        }

        async fn room_discussions(
            &self,
            _company_id: uuid::Uuid,
            _room_id: uuid::Uuid,
            _thread_id: uuid::Uuid,
            _limit: usize,
        ) -> crate::app_error::AppResult<Vec<crate::entities::channel::RoomDiscussion>> {
            Ok(Vec::new())
        }
        async fn room_members(
            &self,
            _company_id: uuid::Uuid,
            _room_id: uuid::Uuid,
        ) -> crate::app_error::AppResult<Vec<crate::entities::channel::RoomMember>> {
            Ok(Vec::new())
        }
        async fn chat_mirror_recipients(
            &self,
            _company_id: Uuid,
            _channel_id: Uuid,
        ) -> AppResult<Vec<crate::entities::value_objects::EmailAddress>> {
            Ok(Vec::new())
        }

        async fn set_chat_mirror_recipients(
            &self,
            _company_id: Uuid,
            _channel_id: Uuid,
            _recipients: &[crate::entities::value_objects::EmailAddress],
        ) -> AppResult<()> {
            Ok(())
        }

        async fn room_member_counts(
            &self,
            _company_id: uuid::Uuid,
            _room_ids: &[uuid::Uuid],
        ) -> crate::app_error::AppResult<std::collections::HashMap<uuid::Uuid, usize>> {
            Ok(std::collections::HashMap::new())
        }
    }

    fn channel_from_write(id: Uuid, company_id: Uuid, write: ChannelWrite) -> Channel {
        let participant_emails: Option<Vec<EmailAddress>> = write
            .participant_emails
            .map(|emails| emails.into_iter().map(EmailAddress::from).collect());
        // The mock resolves the entered addresses the way the SQL writer does, so a form
        // round-trip in these tests exercises the same projection the real one stores.
        let (access_mode, principal_grants) =
            email_allowlist_policy(company_id, participant_emails.as_deref());
        Channel {
            unit_archived: false,
            kind: Default::default(),
            id,
            company_id,
            name: write.name,
            description: None,
            slug: write.slug.into(),
            alias_slugs: Vec::new(),
            participant_emails,
            access_mode,
            principal_grants,
            enabled: write.enabled,
            add_3rd_party: write.add_3rd_party,
            created_by: write.created_by.unwrap_or_else(CreationProvenance::system),
            created_at: Utc::now(),
            settings_revision: 0,
            department_id: crate::entities::department::DepartmentId::random(),
        }
    }

    fn test_scanning(spam_enabled: bool) -> SpamScanning {
        if spam_enabled {
            SpamScanning::Available
        } else {
            SpamScanning::Unavailable
        }
    }

    #[tokio::test]
    async fn security_email_identity_unverified_account_cannot_read_participant_channel() {
        let owner_id = Uuid::new_v4();
        let member_id = Uuid::new_v4();
        let company_id = Uuid::new_v4();
        let channel_id = Uuid::new_v4();
        let company_persistence = Arc::new(
            MockCompanyPersistence::new(vec![Company {
                kind: crate::entities::company::CompanyKind::Production,
                source_company_id: None,
                sandbox_display: None,
                allow_agent_procedures: false,
                id: company_id,
                user_id: owner_id,
                name: "Acme".into(),
                slug: "acme".into(),
                avatar_url: None,
                created_at: Utc::now(),
                channel_defaults: Default::default(),
            }])
            .with_memberships(vec![(member_id, company_id, CompanyMembership::Member)])
            .with_team(TeamByAddress::EveryoneIsMember),
        );
        let channel = channel_from_write(
            channel_id,
            company_id,
            ChannelWrite {
                name: "Private".into(),
                slug: "private".into(),
                participant_emails: Some(vec!["member@example.com".into()]),
                enabled: true,
                ..ChannelWrite::default()
            },
        );
        let directory = Arc::new(
            InMemoryParticipantDirectory::new()
                .with_team(company_persistence.clone())
                .with_user(company_id, member_id, "member@example.com"),
        );
        let cases = ChannelUseCases::new(
            company_persistence,
            Arc::new(MockChannelPersistence {
                channels: Mutex::new(vec![channel]),
            }),
            directory.clone(),
            test_scanning(false),
        );
        let mut viewer = Viewer {
            user_id: member_id,
            email: EmailAddress::from("member@example.com"),
            email_verified_at: Some(Utc::now()),
        };
        assert!(
            cases
                .get_readable_channel(&viewer, company_id, channel_id)
                .await
                .unwrap()
                .is_some()
        );
        directory.revoke_user_email_proof(company_id, member_id);
        viewer.email_verified_at = None;
        assert!(
            cases
                .get_readable_channel(&viewer, company_id, channel_id)
                .await
                .unwrap()
                .is_none()
        );
    }

    /// `GET` and `PUT` on the same channel must agree, and neither may reveal whether an id it
    /// refuses belongs to another company or to nothing at all.
    #[tokio::test]
    async fn reads_and_writes_refuse_a_foreign_channel_exactly_like_a_missing_one() {
        let owner_id = Uuid::new_v4();
        let company_id = Uuid::new_v4();
        let other_company_id = Uuid::new_v4();

        let company = |id| Company {
            kind: crate::entities::company::CompanyKind::Production,
            source_company_id: None,
            sandbox_display: None,
            allow_agent_procedures: false,
            channel_defaults: Default::default(),
            id,
            user_id: owner_id,
            name: "Acme Corp".to_string(),
            slug: "acme".into(),
            avatar_url: None,
            created_at: Utc::now(),
        };
        let company_persistence = Arc::new(
            MockCompanyPersistence::new(vec![company(company_id), company(other_company_id)])
                .with_memberships(Vec::new())
                .with_team(TeamByAddress::EveryoneIsMember),
        );
        let channel_persistence = Arc::new(MockChannelPersistence {
            channels: Mutex::new(Vec::new()),
        });
        let use_cases = ChannelUseCases::new(
            company_persistence.clone(),
            channel_persistence,
            Arc::new(InMemoryParticipantDirectory::new().with_team(company_persistence)),
            test_scanning(true),
        );

        // The owner owns both companies, so this is a cross-tenant id, not an authorization miss.
        let foreign = use_cases
            .create_channel(
                owner_id,
                other_company_id,
                ChannelWrite {
                    name: "Elsewhere".into(),
                    slug: "elsewhere".into(),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await
            .unwrap();
        let missing = Uuid::new_v4();

        // Reads collapse both to `None`, which the route layer renders as one 404.
        assert!(
            use_cases
                .get_company_channel(owner_id, company_id, foreign.id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            use_cases
                .get_company_channel(owner_id, company_id, missing)
                .await
                .unwrap()
                .is_none()
        );

        let write = || ChannelWrite {
            name: "Hijack".into(),
            slug: "hijack".into(),
            enabled: false,
            ..ChannelWrite::default()
        };
        let foreign_err = use_cases
            .update_channel(owner_id, company_id, foreign.id, write(), false)
            .await
            .unwrap_err();
        let missing_err = use_cases
            .update_channel(owner_id, company_id, missing, write(), false)
            .await
            .unwrap_err();

        assert!(
            matches!(foreign_err, AppError::NotFound(_)),
            "{foreign_err:?}"
        );
        assert_eq!(
            foreign_err.to_string(),
            missing_err.to_string(),
            "a differing message would let an id probe map another company's channels"
        );
        assert_eq!(
            foreign_err.to_string(),
            channel_not_found().to_string(),
            "the write path must speak with the same voice as the read path"
        );

        // The foreign channel is untouched by the refused write.
        assert_eq!(
            use_cases
                .get_company_channel(owner_id, other_company_id, foreign.id)
                .await
                .unwrap()
                .unwrap()
                .name,
            "Elsewhere"
        );
    }

    #[tokio::test]
    async fn admins_manage_channels_while_members_cannot() {
        let owner_id = Uuid::new_v4();
        let admin_id = Uuid::new_v4();
        let member_id = Uuid::new_v4();
        let company_id = Uuid::new_v4();
        let company_persistence = Arc::new(
            MockCompanyPersistence::new(vec![Company {
                kind: crate::entities::company::CompanyKind::Production,
                source_company_id: None,
                sandbox_display: None,
                allow_agent_procedures: false,
                channel_defaults: Default::default(),
                id: company_id,
                user_id: owner_id,
                name: "Acme Corp".into(),
                slug: "acme".into(),
                avatar_url: None,
                created_at: Utc::now(),
            }])
            .with_memberships(vec![
                (admin_id, company_id, CompanyMembership::Admin),
                (member_id, company_id, CompanyMembership::Member),
            ])
            .with_team(TeamByAddress::EveryoneIsMember),
        );
        let channel_persistence = Arc::new(MockChannelPersistence {
            channels: Mutex::new(Vec::new()),
        });
        let use_cases = ChannelUseCases::new(
            company_persistence.clone(),
            channel_persistence,
            Arc::new(InMemoryParticipantDirectory::new().with_team(company_persistence)),
            test_scanning(true),
        );

        assert!(
            use_cases
                .create_channel(
                    member_id,
                    company_id,
                    ChannelWrite {
                        name: "Member Channel".into(),
                        slug: "member-channel".into(),
                        ..ChannelWrite::default()
                    },
                    false,
                )
                .await
                .is_err()
        );
        assert!(
            use_cases
                .list_company_channels(member_id, company_id)
                .await
                .is_err()
        );

        let channel = use_cases
            .create_channel(
                admin_id,
                company_id,
                ChannelWrite {
                    name: "Admin Channel".into(),
                    slug: "admin-channel".into(),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await
            .expect("an admin creates a channel");
        assert_eq!(
            use_cases
                .list_company_channels(admin_id, company_id)
                .await
                .expect("an admin lists channels")
                .len(),
            1
        );
        let channel = use_cases
            .update_channel(
                admin_id,
                company_id,
                channel.id,
                ChannelWrite {
                    name: "Managed Channel".into(),
                    slug: "managed-channel".into(),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await
            .expect("an admin updates a channel");
        assert_eq!(channel.name, "Managed Channel");
        use_cases
            .delete_channel(admin_id, company_id, channel.id)
            .await
            .expect("an admin deletes a channel");
    }

    #[tokio::test]
    async fn company_owner_channel_crud_flow_works() {
        let owner_id = Uuid::new_v4();
        let company_id = Uuid::new_v4();

        let company_persistence = Arc::new(
            MockCompanyPersistence::new(vec![Company {
                kind: crate::entities::company::CompanyKind::Production,
                source_company_id: None,
                sandbox_display: None,
                allow_agent_procedures: false,
                channel_defaults: Default::default(),
                id: company_id,
                user_id: owner_id,
                name: "Acme Corp".to_string(),
                slug: "acme".into(),
                avatar_url: None,
                created_at: Utc::now(),
            }])
            .with_memberships(Vec::new())
            .with_team(TeamByAddress::EveryoneIsMember),
        );

        let channel_persistence = Arc::new(MockChannelPersistence {
            channels: Mutex::new(Vec::new()),
        });

        let use_cases = ChannelUseCases::new(
            company_persistence.clone(),
            channel_persistence,
            Arc::new(InMemoryParticipantDirectory::new().with_team(company_persistence)),
            test_scanning(true),
        );

        // 1. Owner creates channel with participant emails and config
        let emails = vec![
            "agent1@example.com".to_string(),
            "agent2@example.com".to_string(),
        ];

        let channel = use_cases
            .create_channel(
                owner_id,
                company_id,
                ChannelWrite {
                    name: "Support Flow".into(),
                    slug: "support-flow".into(),
                    participant_emails: Some(emails.clone()),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await
            .unwrap();

        assert_eq!(channel.name, "Support Flow");
        assert_eq!(channel.slug, "support-flow");
        assert_eq!(
            channel.participant_emails,
            Some(
                emails
                    .into_iter()
                    .map(EmailAddress::from)
                    .collect::<Vec<_>>()
            )
        );

        // 2. Non-owner cannot create channel
        let non_owner_id = Uuid::new_v4();
        let err = use_cases
            .create_channel(
                non_owner_id,
                company_id,
                ChannelWrite {
                    name: "Hacker Flow".into(),
                    slug: "hacker-flow".into(),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await;
        assert!(err.is_err());

        // 3. List channels for company
        let list = use_cases
            .list_company_channels(owner_id, company_id)
            .await
            .unwrap();
        assert_eq!(list.len(), 1);

        // 4. Update channel
        let updated = use_cases
            .update_channel(
                owner_id,
                company_id,
                channel.id,
                ChannelWrite {
                    name: "Updated Flow".into(),
                    slug: "updated-flow".into(),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "Updated Flow");
        assert_eq!(updated.slug, "updated-flow");
        assert_eq!(updated.participant_emails, None);

        // 5. Delete channel
        use_cases
            .delete_channel(owner_id, company_id, channel.id)
            .await
            .unwrap();

        let list_after = use_cases
            .list_company_channels(owner_id, company_id)
            .await
            .unwrap();
        assert_eq!(list_after.len(), 0);
    }

    #[test]
    fn parse_recipient_address_works() {
        let app_domain = "mailagents.com";

        // Plain email
        let (company_slug, channel_slug) =
            parse_recipient_address("support@acme.mailagents.com", app_domain).unwrap();
        assert_eq!(company_slug, "acme");
        assert_eq!(channel_slug, "support");

        // Named email format
        let (company_slug, channel_slug) = parse_recipient_address(
            "Inbound Handler <inbound-email@wf-corp.mailagents.com>",
            app_domain,
        )
        .unwrap();
        assert_eq!(company_slug, "wf-corp");
        assert_eq!(channel_slug, "inbound-email");

        // Chained pipeline email format
        let (company_slug, channel_slugs, is_ctx) = parse_recipient_address_pipeline(
            "support+billing+legal@acme.mailagents.com",
            app_domain,
        )
        .unwrap();
        assert_eq!(company_slug, "acme");
        assert_eq!(channel_slugs, vec!["support", "billing", "legal"]);
        assert!(!is_ctx);

        // Quiet / Context-only subaddressing formats (.quiet, .noagent, .message, .msg, .na)
        let (comp1, ch1, is_ctx1) =
            parse_recipient_address_pipeline("support.quiet@acme.mailagents.com", app_domain)
                .unwrap();
        assert_eq!(comp1, "acme");
        assert_eq!(ch1, vec!["support"]);
        assert!(is_ctx1);

        let (comp2, ch2, is_ctx2) =
            parse_recipient_address_pipeline("support+noagent@acme.mailagents.com", app_domain)
                .unwrap();
        assert_eq!(comp2, "acme");
        assert_eq!(ch2, vec!["support"]);
        assert!(is_ctx2);

        // Localhost app domain
        let (company_slug, channel_slug) =
            parse_recipient_address("trigger@my-company.localhost", "localhost").unwrap();
        assert_eq!(company_slug, "my-company");
        assert_eq!(channel_slug, "trigger");

        // Invalid formats
        assert!(parse_recipient_address("invalid-email", app_domain).is_none());
        assert!(parse_recipient_address("support@mailagents.com", app_domain).is_none());
        assert!(parse_recipient_address("support@acme.example.com", app_domain).is_none());
    }

    #[test]
    fn normalize_canonicalizes_and_dedupes_alias_slugs() {
        let mut write = ChannelWrite {
            name: "Support".into(),
            slug: "support".into(),
            alias_slugs: vec![
                "  Sales  ".into(),
                "Customer Care".into(),
                "sales".into(),
                "support".into(),
                "   ".into(),
            ],
            enabled: false,
            ..ChannelWrite::default()
        };

        write.normalize(ChannelKind::Desk).unwrap();

        // Lower-cased and space-hyphenated, blanks and duplicates dropped, and the alias that
        // repeats the canonical slug removed — the database would reject that as a self-collision.
        assert_eq!(write.alias_slugs, vec!["sales", "customer-care"]);
    }

    #[test]
    fn normalize_rejects_an_alias_ending_in_a_reserved_suffix() {
        let mut write = ChannelWrite {
            name: "Support".into(),
            slug: "support".into(),
            alias_slugs: vec!["sales-quiet".into()],
            enabled: false,
            ..ChannelWrite::default()
        };

        let err = write.normalize(ChannelKind::Desk).unwrap_err().to_string();
        assert!(err.contains("sales-quiet"), "unexpected error: {err}");
    }

    #[test]
    fn test_slug_validation_reserved_suffixes() {
        let check = |slug| validate_slug(slug, SlugKind::ChannelAddress);

        assert!(check("support").is_ok());
        assert!(check("tech-help").is_ok());

        assert!(check("quiet").is_err());
        assert!(check("noagent").is_err());
        assert!(check("support.quiet").is_err());
        assert!(check("support-noagent").is_err());
        assert!(check("sales_message").is_err());
        assert!(check("bot+na").is_err());
    }

    /// A rejected slug is user input: the message must survive to the client, name the field the
    /// user typed into, and say which values are reserved.
    #[test]
    fn rejected_slugs_are_bad_requests_that_name_the_field_and_the_reason() {
        let alias_err = validate_slug("ops-quiet", SlugKind::ChannelAlias).unwrap_err();
        assert!(
            matches!(alias_err, AppError::BadRequest(_)),
            "Internal drops the message on the way out: {alias_err:?}"
        );
        let message = alias_err.to_string();
        assert!(message.contains("desk alias"), "{message}");
        assert!(message.contains("ops-quiet"), "{message}");
        assert!(
            message.contains("noagent, quiet, message, msg, na"),
            "{message}"
        );

        // The same value from the address field names that field instead.
        let address_message = validate_slug("ops-quiet", SlugKind::ChannelAddress)
            .unwrap_err()
            .to_string();
        assert!(
            address_message.contains("desk address"),
            "{address_message}"
        );

        let empty_message = validate_slug("  ", SlugKind::AgentSlug)
            .unwrap_err()
            .to_string();
        assert!(empty_message.contains("agent slug"), "{empty_message}");
    }

    #[test]
    fn test_levenshtein_and_fuzzy_channel_suggestions() {
        assert_eq!(levenshtein_distance("suppport", "support"), 1);
        assert_eq!(levenshtein_distance("biling", "billing"), 1);

        let company_id = uuid::Uuid::new_v4();
        let available = vec![
            Channel {
                unit_archived: false,
                kind: Default::default(),
                enabled: false,
                add_3rd_party: true,
                id: uuid::Uuid::new_v4(),
                company_id,
                name: "Support".to_string(),
                description: None,
                slug: "support".into(),
                alias_slugs: Vec::new(),
                participant_emails: None,
                access_mode: ChannelAccessMode::Members,
                principal_grants: Vec::new(),
                created_by: crate::entities::creation::CreationProvenance::system(),
                created_at: chrono::Utc::now(),
                settings_revision: 0,
                department_id: crate::entities::department::DepartmentId::random(),
            },
            Channel {
                unit_archived: false,
                kind: Default::default(),
                enabled: false,
                add_3rd_party: true,
                id: uuid::Uuid::new_v4(),
                company_id,
                name: "Billing".to_string(),
                description: None,
                slug: "billing".into(),
                alias_slugs: Vec::new(),
                participant_emails: None,
                access_mode: ChannelAccessMode::Members,
                principal_grants: Vec::new(),
                created_by: crate::entities::creation::CreationProvenance::system(),
                created_at: chrono::Utc::now(),
                settings_revision: 0,
                department_id: crate::entities::department::DepartmentId::random(),
            },
        ];

        let suggestions = find_similar_channel_slugs("suppport", &available);
        assert_eq!(suggestions, vec!["support"]);

        let suggestions_biling = find_similar_channel_slugs("biling", &available);
        assert_eq!(suggestions_biling, vec!["billing"]);
    }

    #[tokio::test]
    async fn process_inbound_email_resolves_company_and_channel() {
        let owner_id = Uuid::new_v4();
        let company_id = Uuid::new_v4();

        let company_persistence = Arc::new(
            MockCompanyPersistence::new(vec![Company {
                kind: crate::entities::company::CompanyKind::Production,
                source_company_id: None,
                sandbox_display: None,
                allow_agent_procedures: false,
                channel_defaults: Default::default(),
                id: company_id,
                user_id: owner_id,
                name: "Acme Corp".to_string(),
                slug: "acme".into(),
                avatar_url: None,
                created_at: Utc::now(),
            }])
            .with_memberships(Vec::new())
            .with_team(TeamByAddress::EveryoneIsMember),
        );

        let channel_persistence = Arc::new(MockChannelPersistence {
            channels: Mutex::new(Vec::new()),
        });

        let use_cases = ChannelUseCases::new(
            company_persistence.clone(),
            channel_persistence,
            Arc::new(InMemoryParticipantDirectory::new().with_team(company_persistence)),
            test_scanning(true),
        );

        let _ = use_cases
            .create_channel(
                owner_id,
                company_id,
                ChannelWrite {
                    name: "Support Flow".into(),
                    participant_emails: Some(vec!["customer@example.com".into()]),
                    slug: "support".into(),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await
            .unwrap();

        let result = use_cases
            .preview_inbound_route(
                "acme".into(),
                "support".into(),
                crate::application::ports::thread::qualified_email_identity("customer@example.com")
                    .unwrap(),
            )
            .await
            .unwrap();

        assert!(result.resolved);
        assert!(result.sender_authorized);
        assert_eq!(result.company_slug, "acme");
        assert_eq!(result.channel_slug, "support");
        assert_eq!(result.company.unwrap().name, "Acme Corp");
        assert_eq!(result.channel.unwrap().name, "Support Flow");

        // Channel with participant_emails restriction
        let _ = use_cases
            .create_channel(
                owner_id,
                company_id,
                ChannelWrite {
                    name: "Restricted Flow".into(),
                    slug: "restricted".into(),
                    participant_emails: Some(vec!["agent@example.com".to_string()]),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await
            .unwrap();

        // 1. Authorized sender
        let auth_result = use_cases
            .preview_inbound_route(
                "acme".into(),
                "restricted".into(),
                crate::application::ports::thread::qualified_email_identity("agent@example.com")
                    .unwrap(),
            )
            .await
            .unwrap();

        assert!(auth_result.resolved);
        assert!(auth_result.sender_authorized);

        // 2. Unauthorized sender
        let unauth_result = use_cases
            .preview_inbound_route(
                "acme".into(),
                "restricted".into(),
                crate::application::ports::thread::qualified_email_identity(
                    "stranger@external.com",
                )
                .unwrap(),
            )
            .await
            .unwrap();

        assert!(!unauth_result.resolved);
        assert!(!unauth_result.sender_authorized);
    }

    #[tokio::test]
    async fn test_channel_creation_spam_disabled_confirmation() {
        let owner_id = Uuid::new_v4();
        let company_id = Uuid::new_v4();

        let company_persistence = Arc::new(
            MockCompanyPersistence::new(vec![Company {
                kind: crate::entities::company::CompanyKind::Production,
                source_company_id: None,
                sandbox_display: None,
                allow_agent_procedures: false,
                channel_defaults: Default::default(),
                id: company_id,
                user_id: owner_id,
                name: "Acme Corp".to_string(),
                slug: "acme".into(),
                avatar_url: None,
                created_at: Utc::now(),
            }])
            .with_memberships(Vec::new())
            .with_team(TeamByAddress::EveryoneIsMember),
        );

        let channel_persistence = Arc::new(MockChannelPersistence {
            channels: Mutex::new(Vec::new()),
        });

        // Config with spam scanning completely disabled
        let use_cases = ChannelUseCases::new(
            company_persistence.clone(),
            channel_persistence,
            Arc::new(InMemoryParticipantDirectory::new().with_team(company_persistence)),
            test_scanning(false),
        );

        // 1. Trying to create public channel (@public) without confirmation fails when spam scanning is disabled
        let res = use_cases
            .create_channel(
                owner_id,
                company_id,
                ChannelWrite {
                    name: "Public Flow".into(),
                    slug: "public".into(),
                    participant_emails: Some(vec!["@public".to_string()]),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await;
        assert!(res.is_err());
        assert!(
            res.unwrap_err()
                .to_string()
                .contains("Spam scanning is disabled")
        );

        // 2. Creating public channel (@public) BUT WITH confirm_spam_disabled=true succeeds
        let res_ok = use_cases
            .create_channel(
                owner_id,
                company_id,
                ChannelWrite {
                    name: "Public Flow".into(),
                    slug: "public".into(),
                    participant_emails: Some(vec!["@public".to_string()]),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                true,
            )
            .await;
        assert!(res_ok.is_ok());

        // 3. Creating channel WITH participants even without confirmation succeeds
        let res_participants = use_cases
            .create_channel(
                owner_id,
                company_id,
                ChannelWrite {
                    name: "Restricted Flow".into(),
                    slug: "restricted".into(),
                    participant_emails: Some(vec!["allowed@example.com".to_string()]),
                    enabled: false,
                    ..ChannelWrite::default()
                },
                false,
            )
            .await;
        assert!(res_participants.is_ok());
    }

    #[test]
    fn a_platform_address_splits_into_its_company_and_untouched_local_part() {
        let domain = "mailagents.com";

        let (company, local) =
            parse_platform_address("_help@acme.mailagents.com", domain).expect("ours");
        assert_eq!(company, "acme");
        assert_eq!(
            local, "_help",
            "the local part must survive whole -- no pipeline split, no suffix stripping"
        );

        let (_, piped) =
            parse_platform_address("Support Desk <SUPPORT+Billing@acme.mailagents.com>", domain)
                .expect("ours");
        assert_eq!(
            piped, "support+billing",
            "a display name is stripped and the address lowercased, but nothing is expanded"
        );

        assert!(parse_platform_address("someone@elsewhere.com", domain).is_none());
        assert!(
            parse_platform_address("someone@mailagents.com", domain).is_none(),
            "the bare application domain names no company"
        );
        assert!(parse_platform_address("not-an-address", domain).is_none());
    }

    #[test]
    fn the_platform_domain_test_is_wider_than_the_address_parser() {
        // Email destination classification relies on this gap: `someone@mailagents.com` is ours
        // but malformed, and must not be classified as an external stranger.
        let parser = EmailAddressParser::new("mailagents.com");
        assert!(parser.is_platform_domain("mailagents.com"));
        assert!(parser.is_platform_domain("acme.mailagents.com"));
        assert!(!parser.is_platform_domain("elsewhere.com"));
        assert!(!parser.is_platform_domain("notmailagents.com"));
    }

    #[test]
    fn address_slug_derivation_keeps_the_database_shape() {
        // A separator at the 48-character cut would end the slug in `-`; it is trimmed after.
        let long = format!("{}_tail", "a".repeat(47));
        let derived = person_address_base(&long);
        assert_eq!(derived, "a".repeat(47));
        assert!(is_address_slug(&derived));
        assert_eq!(person_address_base(&"b".repeat(80)).len(), 48);

        // Letters outside ASCII become separators, and a name that is nothing else falls back.
        assert_eq!(person_address_base("José Núñez"), "jos-n-ez");
        assert_eq!(person_address_base("李小龍"), "member");
        assert_eq!(person_address_base("___"), "member");

        // A reserved context suffix would make the address unanswerable, so it falls back too.
        assert_eq!(person_address_base("Alice Quiet"), "member");
        assert_eq!(person_address_base("quiet"), "member");
        assert_eq!(person_address_base("Alice_Ng"), "alice-ng");
    }

    #[test]
    fn address_slug_shape_matches_the_format_constraint() {
        for good in ["a", "a1", "a-b", "front-desk-2"] {
            assert!(is_address_slug(good), "{good}");
        }
        for bad in ["", "-a", "a-", "A", "a_b", "a.b", "é"] {
            assert!(!is_address_slug(bad), "{bad}");
        }
    }

    #[test]
    fn address_slug_onboarding_names_are_unchanged_by_the_shared_helper() {
        assert_eq!(slugify("  Sales Assistant  "), "sales-assistant");
        assert_eq!(slugify("Support--Bot!"), "support-bot");
        assert_eq!(slugify("Ünïcode"), "n-code");
    }
}

#[cfg(test)]
#[path = "channel/public_settings_tests.rs"]
mod public_settings_tests;
