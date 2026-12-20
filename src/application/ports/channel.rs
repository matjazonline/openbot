//! Shared channel persistence contract, independent of use-case orchestration.
use crate::{
    app_error::AppResult,
    entities::{
        address::ResolvedAddress,
        channel::{Channel, RoomMember},
        creation::CreationProvenance,
        department::DepartmentId,
        value_objects::{ChannelSlug, CompanySlug},
    },
};
use async_trait::async_trait;
use uuid::Uuid;
/// Everything one channel write sets, so create and update cannot drift apart and so a caller
/// cannot transpose two same-typed arguments in a nine-parameter list.
///
/// Values reach persistence already normalized — see [`ChannelWrite::normalize`].
#[derive(Debug, Clone, Default)]
pub struct ChannelWrite {
    pub name: String,
    /// What the channel is for, in one line. `None` and a blank string mean the same thing, so
    /// every form boundary normalizes blank to `None` before building the write.
    pub description: Option<String>,
    pub slug: String,
    /// Extra local parts the channel also answers on. Replaced wholesale by every write.
    pub alias_slugs: Vec<String>,
    pub participant_emails: Option<Vec<String>>,
    pub enabled: bool,
    /// Whether a trusted sender may pull CC'd outsiders onto this channel's threads.
    pub add_3rd_party: bool,
    pub created_by: Option<CreationProvenance>,
    /// The required owner: absent creates under the root or preserves the owner on edit.
    pub department_id: Option<DepartmentId>,
}

/// One authorized channel edit, as persistence receives it.
///
/// The tenant travels with the write rather than beside it: persistence re-checks the channel
/// against `company_id` under its row lock.
#[derive(Debug, Clone)]
pub struct ChannelUpdate {
    pub actor: crate::application::workflow::WorkflowActor,
    pub company_id: Uuid,
    pub channel_id: Uuid,
    pub write: ChannelWrite,
}

#[derive(Debug)]
pub struct UpdatedChannel {
    pub channel: Channel,
    pub withheld_layer_attachments: i64,
}

/// A new room (plan 09): ordinary channel settings plus its initial roster.
///
/// The settings carry the required owning unit and no allowlist, public intake or third parties;
/// [`crate::use_cases::channel::ChannelUseCases::create_room`] refuses anything else before
/// persistence, and the schema refuses it again. A creator is a member only if listed.
#[derive(Debug, Clone)]
pub struct RoomCreate {
    pub settings: ChannelWrite,
    pub members: Vec<crate::entities::transport::PrincipalId>,
}

/// One change to a room's roster, the only source of its access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomRosterChange {
    Add(crate::entities::transport::PrincipalId),
    Remove(crate::entities::transport::PrincipalId),
}

#[async_trait]
pub trait ChannelPersistence: Send + Sync {
    async fn create(
        &self,
        actor: crate::application::workflow::WorkflowActor,
        company_id: Uuid,
        write: ChannelWrite,
    ) -> AppResult<Channel>;

    async fn get_by_id(&self, id: Uuid) -> AppResult<Option<Channel>>;

    async fn get_by_company_slug_and_channel_slug(
        &self,
        company_slug: &CompanySlug,
        channel_slug: &ChannelSlug,
    ) -> AppResult<Option<Channel>>;

    async fn list_by_company_id(&self, company_id: Uuid) -> AppResult<Vec<Channel>>;

    /// What each of these slugs names in the company's address namespace, read in one statement
    /// so every slug of one message is answered from the same snapshot. Slugs that name nothing
    /// are absent from the result.
    async fn address_targets(
        &self,
        company_id: Uuid,
        slugs: &[ChannelSlug],
    ) -> AppResult<Vec<ResolvedAddress>>;

    /// The current primary address of an exact tenant-scoped target; archived targets have none.
    async fn address_for_target(
        &self,
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
    ) -> AppResult<Option<ResolvedAddress>>;

    /// The company's departments, to label its desks by owner (01-departments 04C.3).
    async fn list_departments(
        &self,
        company_id: Uuid,
        archived: crate::entities::department::ArchivedUnits,
    ) -> AppResult<Vec<crate::entities::department::Department>>;

    /// Save one channel edit under the channel's gate; any failure leaves it unchanged.
    async fn update(&self, request: ChannelUpdate) -> AppResult<Channel>;

    async fn update_with_effects(&self, request: ChannelUpdate) -> AppResult<UpdatedChannel> {
        Ok(UpdatedChannel {
            channel: self.update(request).await?,
            withheld_layer_attachments: 0,
        })
    }

    async fn delete(
        &self,
        actor: crate::application::workflow::WorkflowActor,
        company_id: Uuid,
        id: Uuid,
    ) -> AppResult<()>;

    /// Create a room and its roster in one transaction, rechecking that the actor manages the
    /// owning unit under the company lock.
    async fn create_room(
        &self,
        actor: crate::application::workflow::WorkflowActor,
        company_id: Uuid,
        room: RoomCreate,
    ) -> AppResult<Channel>;

    /// Add or remove one roster member under the room's settings gate, rechecking management of
    /// the owning unit. Grants follow the roster in the same transaction.
    async fn change_room_roster(
        &self,
        actor: crate::application::workflow::WorkflowActor,
        company_id: Uuid,
        room_id: Uuid,
        change: RoomRosterChange,
    ) -> AppResult<()>;

    /// Name the room's automation actor: every agent member's binding runs as `run_as` from now
    /// on, under the room's settings gate and the ordinary run-as rule (plan 09 p03 D1.4).
    async fn set_room_agent_actor(
        &self,
        actor: crate::application::workflow::WorkflowActor,
        company_id: Uuid,
        room_id: Uuid,
        run_as: crate::application::workflow::WorkflowActor,
    ) -> AppResult<()>;

    /// Pause or resume agent work on one room thread (plan 09 p03 D1.12). Authority (a person room
    /// participant or the owner) is rechecked under the company lock; anyone else gets not found.
    /// Pausing cancels the thread's open turns, their discussions and the active run in one commit.
    async fn set_room_thread_paused(
        &self,
        actor: crate::application::workflow::WorkflowActor,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        paused: bool,
    ) -> AppResult<()>;

    /// A room thread's discussions, open ones first and then newest first, at most `limit`, with
    /// their turns and shared limits (09R-P04-D1 D1.7); empty for a desk thread or another
    /// tenant's room.
    async fn room_discussions(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        limit: usize,
    ) -> AppResult<Vec<crate::entities::channel::RoomDiscussion>>;

    /// The room's roster in the order members joined; empty for a desk or another tenant's room.
    async fn room_members(&self, company_id: Uuid, room_id: Uuid) -> AppResult<Vec<RoomMember>>;

    /// Who receives email copies of this desk's chat messages, in the order an editor listed
    /// them. Empty for a desk with none, a room, or a desk of another company.
    async fn chat_mirror_recipients(
        &self,
        company_id: Uuid,
        channel_id: Uuid,
    ) -> AppResult<Vec<crate::entities::value_objects::EmailAddress>>;

    /// Replaces the desk's email-mirror recipients (already validated). `NotFound` for a room or
    /// a desk of another company.
    async fn set_chat_mirror_recipients(
        &self,
        company_id: Uuid,
        channel_id: Uuid,
        recipients: &[crate::entities::value_objects::EmailAddress],
    ) -> AppResult<()>;

    /// How many members each of these rooms has, in one read (the rooms list); a room with none,
    /// or not in this company, is absent.
    async fn room_member_counts(
        &self,
        company_id: Uuid,
        room_ids: &[Uuid],
    ) -> AppResult<std::collections::HashMap<Uuid, usize>>;
}
