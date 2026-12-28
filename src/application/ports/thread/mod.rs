//! Shared message writes and thread persistence; no runtime or use-case dependency.
use crate::{
    app_error::{AppError, AppResult},
    entities::{
        cursor::{MessageCursor, ThreadCursor},
        internal_note::{AddInternalNote, InternalNoteView, TombstoneInternalNote},
        message::{CanonicalMessageId, Message, MessageRole, ThreadEntryKind},
        message_view::{
            AgentHistoryMessage, EmailReplyContext, MessageAuditView, ThreadMessageView,
        },
        thread::Thread,
        transport::{IdentityNamespace, IdentitySubject, QualifiedIdentity, TransportKind},
        value_objects::{EmailAddress, MessageId, ThreadIndex},
    },
};
use async_trait::async_trait;
use std::collections::HashMap;
use uuid::Uuid;
mod message_write;
mod protocol_extension;
pub use message_write::{
    AgentAuthor, MessageAuthorWrite, MessageCorrelation, MessageParticipantWrite, MessageWrite,
};
pub use protocol_extension::ProtocolExtension;
pub fn qualified_email_identity(address: impl Into<String>) -> AppResult<QualifiedIdentity> {
    let subject = IdentitySubject::parse(address.into().trim().to_ascii_lowercase())
        .map_err(|error| AppError::Internal(format!("Invalid email identity: {error}")))?;
    let namespace =
        IdentityNamespace::parse("email").expect("the fixed email identity namespace is valid");
    Ok(QualifiedIdentity::new(
        TransportKind::Email,
        namespace,
        subject,
    ))
}

#[async_trait]
pub trait ThreadPersistence: Send + Sync {
    /// Map exact publication messages to the current authorized header, or to a redaction.
    async fn meeting_publication_headers(
        &self,
        company: Uuid,
        thread: Uuid,
        viewer: Uuid,
        messages: &[Uuid],
    ) -> AppResult<HashMap<Uuid, Option<String>>>;

    /// Classification of thread titles/previews, including messages outside the history window.
    async fn thread_access_levels(
        &self,
        company_id: Uuid,
        thread_ids: &[Uuid],
    ) -> AppResult<std::collections::HashMap<Uuid, crate::entities::access_level::AccessLevel>>;
    async fn create_thread(
        &self,
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
        subject: &str,
        participant_emails: &[EmailAddress],
    ) -> AppResult<Thread>;

    async fn get_thread_by_id(&self, company_id: Uuid, id: Uuid) -> AppResult<Option<Thread>>;

    async fn list_threads_by_target(
        &self,
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
        before: Option<ThreadCursor>,
        limit: usize,
        participant: Option<crate::entities::transport::PrincipalId>,
    ) -> AppResult<Vec<Thread>>;

    /// Who sent the newest message in each of these threads.
    ///
    /// Only the live column asks for this, to tell an agent's reply apart from a person's message
    /// when marking a thread the reader does not have open. A default of "nothing known" is a safe
    /// degradation -- the mark is simply not shown -- so test doubles need not implement it.
    async fn list_thread_last_roles(
        &self,
        _thread_ids: &[Uuid],
    ) -> AppResult<HashMap<Uuid, MessageRole>> {
        Ok(HashMap::new())
    }

    /// The channel's threads touched since `after`, oldest first — what a live column has not
    /// reflected yet. `None` means from the start of the channel.
    async fn list_threads_updated_after(
        &self,
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
        after: Option<ThreadCursor>,
        limit: usize,
        participant: Option<crate::entities::transport::PrincipalId>,
    ) -> AppResult<Vec<Thread>>;

    async fn update_thread_participants(
        &self,
        company_id: Uuid,
        id: Uuid,
        participant_emails: &[EmailAddress],
    ) -> AppResult<Thread>;

    async fn find_thread_by_thread_index(
        &self,
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
        thread_index: &ThreadIndex,
    ) -> AppResult<Option<Thread>>;

    async fn count_recent_messages(&self, thread_id: Uuid, duration_secs: i64) -> AppResult<usize>;

    /// One canonical message as it appears in one thread.
    ///
    /// The reader a queued run starts from: it holds only ids, and this is what turns the one it
    /// answers back into a message. `None` means the association is gone, which is a task failure
    /// rather than an empty history.
    async fn get_thread_message(
        &self,
        thread_id: Uuid,
        message_id: CanonicalMessageId,
    ) -> AppResult<Option<Message>>;

    /// A room's current members with their handles and settings revisions, for resolving mentions
    /// (plan 09 p02). The commit rechecks every revision it is handed; this is a routing read.
    async fn room_roster_handles(
        &self,
        company_id: Uuid,
        room_id: Uuid,
    ) -> AppResult<Vec<crate::entities::room_addressing::RosterHandle>>;

    /// The room facts of `message_ids` (canonical ids) in one room thread (09R-P05-D1 D1.3): reply
    /// targets, addressees and turn states, with review links only where `viewer` (a user) is a
    /// listed reviewer. Every id has an entry.
    async fn room_timeline(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        message_ids: &[Uuid],
        viewer: Uuid,
    ) -> AppResult<std::collections::HashMap<Uuid, crate::entities::room_timeline::RoomEntryView>>;

    /// The author of `message` in this room thread when it was posted through the product (the
    /// room composer or the rooms API), else `None` (09R-P05-D2 D2.1). An email's room header
    /// always records text mentions (`text` or `text_unseparable`), a product post `structured` or
    /// `none`, so the header tells the two apart.
    async fn room_application_post_author(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        message: CanonicalMessageId,
    ) -> AppResult<Option<crate::entities::transport::PrincipalId>>;

    /// A room thread's pause state.
    async fn room_thread_state(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
    ) -> AppResult<crate::entities::room_timeline::RoomThreadState>;

    /// The newest `limit` messages of a room thread that started turns, newest first, and whether
    /// older ones exist (D1.5).
    async fn room_turn_messages(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        limit: usize,
    ) -> AppResult<(
        Vec<(Uuid, crate::entities::access_level::AccessLevel)>,
        bool,
    )>;

    /// Find the thread containing this message within a given channel, if any.
    async fn find_thread_for_message(
        &self,
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
        message_id: CanonicalMessageId,
    ) -> AppResult<Option<Thread>>;

    /// The protocol extension stored beside a canonical message.
    ///
    /// Kept off [`Message`]: provider headers are reload input for the owning transport, not part
    /// of the canonical payload read by every message consumer.
    async fn get_message_protocol_extension(
        &self,
        company_id: Uuid,
        message_id: CanonicalMessageId,
    ) -> AppResult<ProtocolExtension>;

    /// Store one canonical message and associate it with its thread.
    ///
    /// Idempotent per provider key: a redelivery of a message already stored returns what is
    /// stored. A redelivery whose content changed is refused rather than allowed to rewrite a
    /// message agents have already read -- see `ExternalMessageCollision`.
    async fn create_message(&self, write: &MessageWrite) -> AppResult<Message>;

    /// The newest outbound message this thread gained *after* the message named here, if any.
    ///
    /// This is the idempotency guard for "has the agent already answered?", and it is deliberately
    /// positional rather than header-based: a scheduled run and a Slack reply have no `In-Reply-To`
    /// to match on, and one dispatch produces one reply per thread. Outbound messages that an
    /// outreach sent are excluded -- those are the agent asking a third party something, not the
    /// answer to this turn.
    async fn find_outbound_reply_after(
        &self,
        thread_id: Uuid,
        answering: CanonicalMessageId,
    ) -> AppResult<Option<Message>>;

    /// Associate a canonical message that already exists with another thread of its own company.
    ///
    /// One message, several conversations: an email addressed to three channels is stored once and
    /// associated three times. The composite foreign key refuses a thread in another company, so a
    /// caller cannot leak a message across tenants by naming the wrong thread.
    async fn associate_message(
        &self,
        thread_id: Uuid,
        message: CanonicalMessageId,
        entry_kind: ThreadEntryKind,
    ) -> AppResult<Message>;

    /// The newest turns of a thread, oldest first, as a page renders them.
    ///
    /// Bounded by `THREAD_HISTORY_LIMIT` at the query: a thread is appended to by everyone who can
    /// reach the channel, so an unbounded read is a page whose size a correspondent chooses.
    async fn list_thread_message_views(&self, thread_id: Uuid)
    -> AppResult<Vec<ThreadMessageView>>;

    /// The turns newer than `after`, oldest first — what a live reader has not seen yet. `None`
    /// means from the start of the thread.
    async fn list_thread_message_views_after(
        &self,
        thread_id: Uuid,
        after: Option<MessageCursor>,
        limit: usize,
    ) -> AppResult<Vec<ThreadMessageView>>;

    /// One message as a page renders it, reached through the thread it is being read from.
    async fn get_thread_message_view(
        &self,
        thread_id: Uuid,
        message_id: CanonicalMessageId,
    ) -> AppResult<Option<ThreadMessageView>>;

    /// The thread so far, as an agent prompt reads it: role, author name, topic, words.
    async fn list_agent_history(&self, thread_id: Uuid) -> AppResult<Vec<AgentHistoryMessage>>;

    /// What the mail renderer needs to answer this thread's newest turn.
    ///
    /// `Some` with empty header fields is the honest answer for a thread whose newest turn came
    /// over a transport that has none; a caller that needs a `Message-ID` must say what it does
    /// instead rather than be handed a fabricated one.
    async fn latest_email_reply_context(
        &self,
        thread_id: Uuid,
    ) -> AppResult<Option<EmailReplyContext>>;

    /// The newest inbound email turn a human final response can safely answer, looking past
    /// internal notes and agent turns that have no external author address.
    ///
    /// Required: falling back to the newest turn would let an internal note or an agent turn
    /// redirect a human's final response.
    async fn latest_replyable_email_context(
        &self,
        thread_id: Uuid,
    ) -> AppResult<Option<EmailReplyContext>>;

    /// The newest RFC Message-ID in a thread, looking back past turns with no email headers.
    async fn latest_thread_rfc_message_id(&self, thread_id: Uuid) -> AppResult<Option<MessageId>>;

    /// One message's operational detail, including the provider keys that reach it.
    ///
    /// Company-scoped in the query rather than by the caller's belief: this is the read that would
    /// otherwise let a guessed association id return another tenant's correlation trail.
    async fn get_message_audit(
        &self,
        company_id: Uuid,
        association_id: Uuid,
    ) -> AppResult<Option<MessageAuditView>>;

    /// Create one private note and its immutable lifecycle row in the same transaction.
    async fn create_internal_note(
        &self,
        command: &AddInternalNote,
        actor: crate::entities::transport::PrincipalId,
    ) -> AppResult<ThreadMessageView>;

    /// Record removal without deleting or rewriting the canonical note body.
    async fn tombstone_internal_note(
        &self,
        command: &TombstoneInternalNote,
        actor: crate::entities::transport::PrincipalId,
    ) -> AppResult<InternalNoteView>;
}
