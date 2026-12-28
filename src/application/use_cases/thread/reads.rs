//! Viewer reads: load immutable stamps, then resolve current authority and remove inaccessible data.
use super::*;
use crate::entities::access_level::{AccessLevel, visible_to};

#[derive(Clone, Copy)]
pub struct InboxReadScope {
    pub company_id: Uuid,
    pub target: AddressTarget,
}
impl From<&Channel> for InboxReadScope {
    fn from(channel: &Channel) -> Self {
        Self {
            company_id: channel.company_id,
            target: AddressTarget::Desk(channel.id),
        }
    }
}
impl From<&super::ReadableInbox> for InboxReadScope {
    fn from(inbox: &super::ReadableInbox) -> Self {
        inbox.scope()
    }
}

#[derive(Clone, Copy)]
pub struct ThreadReadScope {
    pub inbox: InboxReadScope,
    pub thread_id: Uuid,
}
impl ThreadReadScope {
    pub fn new(channel: impl Into<InboxReadScope>, thread_id: Uuid) -> Self {
        Self {
            inbox: channel.into(),
            thread_id,
        }
    }
}

/// Remove data before it can reach a template, serializer, attachment lookup or diagnostics link.
pub(crate) fn project_message(message: &mut ThreadMessageView, viewer: AccessLevel) {
    if visible_to(viewer, message.access_level) {
        return;
    }
    redact_message(message);
}

fn redact_message(message: &mut ThreadMessageView) {
    message.restricted = true;
    message.subject.clear();
    message.body.clear();
    message.attachments.clear();
    message.response_contract = None;
    message.interactive_prompt = None;
    message.internal_note = None;
    message.run_ids.clear();
}

impl ThreadUseCases {
    async fn viewer_level(&self, viewer: &Viewer, company_id: Uuid) -> AppResult<AccessLevel> {
        // One fresh query returns joint role/level; a profile address is never an elevation.
        Ok(self
            .participant_persistence
            .access_context_for_user(company_id, viewer.user_id)
            .await?
            .map_or(AccessLevel::PUBLIC, |context| context.access_level))
    }

    /// The inbox's channel when it is a desk or room, `None` for a principal inbox; not found when
    /// the viewer may not read it.
    pub(super) async fn require_readable_inbox(
        &self,
        viewer: &Viewer,
        scope: InboxReadScope,
    ) -> AppResult<Option<Channel>> {
        let allowed = match scope.target {
            AddressTarget::Desk(id) => {
                let readers = ChannelReaders {
                    companies: self.company_persistence.as_ref(),
                    channels: self.channel_persistence.as_ref(),
                    participants: self.participant_persistence.as_ref(),
                };
                let channel = readable_channel(&readers, viewer, scope.company_id, id).await?;
                return channel
                    .map(Some)
                    .ok_or_else(|| AppError::NotFound("Inbox not found".into()));
            }
            AddressTarget::Principal(id) => {
                let principal = self
                    .participant_persistence
                    .principal_by_id(scope.company_id, id)
                    .await?;
                let context = self
                    .participant_persistence
                    .access_context_for_user(scope.company_id, viewer.user_id)
                    .await?;
                match principal.zip(context) {
                    Some((principal, context)) if principal.direct_viewer_access(context) => true,
                    Some((principal, context))
                        if principal.kind == crate::entities::participant::PrincipalKind::Agent
                            && context.membership.is_team() =>
                    {
                        self.participant_persistence
                            .can_open_direct_inbox(scope.company_id, id, viewer.user_id)
                            .await?
                    }
                    _ => false,
                }
            }
        };
        if !allowed {
            return Err(AppError::NotFound("Inbox not found".into()));
        }
        Ok(None)
    }

    /// Thread-level direct access check (Plan 11 04F): for a `Principal` target, enforces
    /// `direct_thread_viewer_access` against the thread's current `participant_principal_ids`
    /// rather than inbox-open access (which also admits writers with no threads yet).
    pub(super) async fn require_readable_thread(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
    ) -> AppResult<(Option<Channel>, Thread)> {
        let not_found = || AppError::NotFound("Thread not found".into());
        let channel = match scope.inbox.target {
            AddressTarget::Desk(id) => {
                let readers = ChannelReaders {
                    companies: self.company_persistence.as_ref(),
                    channels: self.channel_persistence.as_ref(),
                    participants: self.participant_persistence.as_ref(),
                };
                let channel = readable_channel(&readers, viewer, scope.inbox.company_id, id)
                    .await?
                    .ok_or_else(not_found)?;
                Some(channel)
            }
            AddressTarget::Principal(_) => None,
        };
        let thread = self
            .thread_persistence
            .get_thread_by_id(scope.inbox.company_id, scope.thread_id)
            .await?
            .filter(|thread| thread.belongs_to(scope.inbox.company_id, scope.inbox.target))
            .ok_or_else(not_found)?;
        if let AddressTarget::Principal(id) = scope.inbox.target {
            let principal = self
                .participant_persistence
                .principal_by_id(scope.inbox.company_id, id)
                .await?
                .ok_or_else(not_found)?;
            let context = self
                .participant_persistence
                .access_context_for_user(scope.inbox.company_id, viewer.user_id)
                .await?
                .ok_or_else(not_found)?;
            if !principal.direct_thread_viewer_access(context, &thread.participant_principal_ids) {
                return Err(not_found());
            }
        }
        Ok((channel, thread))
    }

    async fn direct_list_participant_filter(
        &self,
        viewer: &Viewer,
        scope: InboxReadScope,
    ) -> AppResult<Option<crate::entities::transport::PrincipalId>> {
        let AddressTarget::Principal(id) = scope.target else {
            return Ok(None);
        };
        let principal = self
            .participant_persistence
            .principal_by_id(scope.company_id, id)
            .await?
            .ok_or_else(|| AppError::NotFound("Inbox not found".into()))?;
        let context = self
            .participant_persistence
            .access_context_for_user(scope.company_id, viewer.user_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Inbox not found".into()))?;
        if principal.direct_viewer_access(context) {
            return Ok(None);
        }
        Ok(Some(context.principal_id.ok_or_else(|| {
            AppError::NotFound("Inbox not found".into())
        })?))
    }

    pub(super) async fn project_thread_titles(
        &self,
        viewer: &Viewer,
        scope: InboxReadScope,
        mut threads: Vec<Thread>,
    ) -> AppResult<Vec<Thread>> {
        self.require_readable_inbox(viewer, scope).await?;
        if let AddressTarget::Principal(id) = scope.target {
            let principal = self
                .participant_persistence
                .principal_by_id(scope.company_id, id)
                .await?
                .ok_or_else(|| AppError::NotFound("Inbox not found".into()))?;
            let context = self
                .participant_persistence
                .access_context_for_user(scope.company_id, viewer.user_id)
                .await?
                .ok_or_else(|| AppError::NotFound("Inbox not found".into()))?;
            threads.retain(|thread| {
                principal.direct_thread_viewer_access(context, &thread.participant_principal_ids)
            });
        }
        let company_id = scope.company_id;
        let ids = threads.iter().map(|thread| thread.id).collect::<Vec<_>>();
        // A title may originate outside the bounded message window. Protect it conservatively
        // with the maximum immutable stamp, without hiding the thread or moving its cursor.
        let levels = self
            .thread_persistence
            .thread_access_levels(company_id, &ids)
            .await?;
        let level = self.viewer_level(viewer, company_id).await?;
        for thread in &mut threads {
            let stamp = levels
                .get(&thread.id)
                .copied()
                .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
            if !visible_to(level, stamp) {
                thread.subject = "Restricted message".into();
            }
        }
        Ok(threads)
    }

    pub async fn list_inbox_threads(
        &self,
        viewer: &Viewer,
        scope: InboxReadScope,
        before: Option<ThreadCursor>,
        limit: usize,
    ) -> AppResult<Vec<Thread>> {
        self.require_readable_inbox(viewer, scope).await?;
        let participant = self.direct_list_participant_filter(viewer, scope).await?;
        let threads = self
            .thread_persistence
            .list_threads_by_target(scope.company_id, scope.target, before, limit, participant)
            .await?;
        self.project_thread_titles(viewer, scope, threads).await
    }

    pub async fn inbox_threads_after(
        &self,
        viewer: &Viewer,
        scope: InboxReadScope,
        after: Option<ThreadCursor>,
        limit: usize,
    ) -> AppResult<Vec<Thread>> {
        self.require_readable_inbox(viewer, scope).await?;
        let participant = self.direct_list_participant_filter(viewer, scope).await?;
        let threads = self
            .thread_persistence
            .list_threads_updated_after(scope.company_id, scope.target, after, limit, participant)
            .await?;
        self.project_thread_titles(viewer, scope, threads).await
    }

    async fn project_messages(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
        mut messages: Vec<ThreadMessageView>,
    ) -> AppResult<Vec<ThreadMessageView>> {
        // Post-payload authority recheck at thread granularity (Plan 11 04F).
        let (channel, _) = self.require_readable_thread(viewer, scope).await?;
        let company_id = scope.inbox.company_id;
        // This authority read follows ALL payload reads. Message stamps cannot change.
        let level = self.viewer_level(viewer, company_id).await?;
        let visible_ids = messages
            .iter()
            .filter(|message| visible_to(level, message.access_level))
            .map(|message| message.canonical_id.as_uuid())
            .collect::<Vec<_>>();
        let mut meeting_headers = self
            .thread_persistence
            .meeting_publication_headers(company_id, scope.thread_id, viewer.user_id, &visible_ids)
            .await?;
        for message in &mut messages {
            project_message(message, level);
            if !message.restricted
                && let Some(publication) = meeting_headers.remove(&message.canonical_id.as_uuid())
            {
                match publication {
                    Some(header) => message.body = header,
                    None => redact_message(message),
                }
            }
        }
        if let Some(room) = channel.filter(Channel::is_room) {
            self.fill_room_entries(viewer, &room, &mut messages).await?;
        }
        Ok(messages)
    }

    /// The room facts beside each message of one room thread (09R-P05-D1 D1.3), in one batched
    /// read. A restricted message keeps its addressees and turn states, never a review link.
    async fn fill_room_entries(
        &self,
        viewer: &Viewer,
        room: &Channel,
        messages: &mut [ThreadMessageView],
    ) -> AppResult<()> {
        let Some(thread_id) = messages.first().map(|message| message.thread_id) else {
            return Ok(());
        };
        if messages
            .iter()
            .any(|message| message.thread_id != thread_id)
        {
            return Err(AppError::Internal(
                "A room timeline read spans several threads".into(),
            ));
        }
        let ids: Vec<Uuid> = messages
            .iter()
            .map(|message| message.canonical_id.as_uuid())
            .collect();
        let mut entries = self
            .thread_persistence
            .room_timeline(room.company_id, room.id, thread_id, &ids, viewer.user_id)
            .await?;
        for message in messages {
            let entry = entries
                .remove(&message.canonical_id.as_uuid())
                .unwrap_or_default();
            message.room = Some(entry.for_reader(!message.restricted));
        }
        Ok(())
    }

    /// A room thread's pause state and its agent discussions panel (09R-P05-D1 D1.3): the
    /// newest [`ROOM_DISCUSSION_PANEL_LIMIT`] discussions, open ones first. One read for the page
    /// render and the live stream.
    pub async fn room_thread_parts(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
    ) -> AppResult<crate::entities::room_timeline::RoomThreadParts> {
        use crate::entities::room_timeline::ROOM_DISCUSSION_PANEL_LIMIT;
        let room = self.readable_room(viewer, scope).await?;
        let state = self
            .thread_persistence
            .room_thread_state(room.company_id, room.id, scope.thread_id)
            .await?;
        // One more than the panel shows, so it can say more exist (D1.3, 09R-P05-B1-R1-F7).
        let mut discussions = self
            .channel_persistence
            .room_discussions(
                room.company_id,
                room.id,
                scope.thread_id,
                ROOM_DISCUSSION_PANEL_LIMIT + 1,
            )
            .await?;
        let truncated = discussions.len() > ROOM_DISCUSSION_PANEL_LIMIT;
        discussions.truncate(ROOM_DISCUSSION_PANEL_LIMIT);
        Ok(crate::entities::room_timeline::RoomThreadParts {
            state,
            discussions,
            discussions_truncated: truncated,
        })
    }

    /// The newest room messages that started turns, with their room facts (the live stream's
    /// per-wake read, D1.5), keyed by canonical message id, and whether older ones exist. The
    /// same projection as the page: a restricted message keeps its turns, never a review link.
    pub async fn room_live_entries(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
        limit: usize,
    ) -> AppResult<(
        Vec<(Uuid, crate::entities::room_timeline::RoomEntryView)>,
        bool,
    )> {
        let room = self.readable_room(viewer, scope).await?;
        let (messages, more) = self
            .thread_persistence
            .room_turn_messages(room.company_id, room.id, scope.thread_id, limit)
            .await?;
        let ids: Vec<Uuid> = messages.iter().map(|(id, _)| *id).collect();
        let mut entries = self
            .thread_persistence
            .room_timeline(
                room.company_id,
                room.id,
                scope.thread_id,
                &ids,
                viewer.user_id,
            )
            .await?;
        // The authority read follows the payload reads, as in `project_messages`.
        let level = self.viewer_level(viewer, room.company_id).await?;
        let live = messages
            .into_iter()
            .map(|(id, stamp)| {
                let entry = entries.remove(&id).unwrap_or_default();
                (id, entry.for_reader(visible_to(level, stamp)))
            })
            .collect();
        Ok((live, more))
    }

    /// One page of a readable room's mention directory (09R-P05-D1 D1.7): current members with
    /// their handles, filtered by `query` (at most [`ROOM_DIRECTORY_QUERY_MAX`] characters).
    pub async fn room_member_directory(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        room_id: Uuid,
        query: &str,
        after: Option<&str>,
    ) -> AppResult<(
        Vec<crate::entities::room_timeline::RoomDirectoryEntry>,
        Option<String>,
    )> {
        use crate::entities::room_timeline::{
            ROOM_DIRECTORY_QUERY_MAX, RoomDirectoryEntry, room_directory_page,
        };
        if query.chars().count() > ROOM_DIRECTORY_QUERY_MAX {
            return Err(AppError::BadRequest(format!(
                "A member search is at most {ROOM_DIRECTORY_QUERY_MAX} characters."
            )));
        }
        let scope = InboxReadScope {
            company_id,
            target: AddressTarget::Desk(room_id),
        };
        let room = self
            .require_readable_inbox(viewer, scope)
            .await?
            .filter(Channel::is_room)
            .ok_or_else(|| AppError::NotFound("Room not found".into()))?;
        let handles = self
            .thread_persistence
            .room_roster_handles(company_id, room.id)
            .await?;
        let members: std::collections::HashMap<_, _> = self
            .channel_persistence
            .room_members(company_id, room.id)
            .await?
            .into_iter()
            .map(|member| (member.principal_id, member))
            .collect();
        let entries = handles
            .into_iter()
            .filter_map(|handle| {
                members
                    .get(&handle.principal)
                    .map(|member| RoomDirectoryEntry {
                        principal_id: handle.principal,
                        kind: member.kind,
                        label: member.label.clone(),
                        handle: handle.handle,
                    })
            })
            .collect();
        Ok(room_directory_page(entries, query, after))
    }

    /// The mentions of a refused room send that still validate against the room's current roster,
    /// and how many did not (09R-P05-D1 D1.6): each span is checked on its own, as the send's
    /// all-or-nothing check would check it.
    pub async fn room_mentions_kept(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        room_id: Uuid,
        text: &str,
        spans: &[crate::entities::room_addressing::MentionSpan],
    ) -> AppResult<(
        Vec<crate::entities::room_timeline::RoomKeptMention>,
        Vec<crate::entities::room_timeline::RoomDroppedMention>,
    )> {
        use crate::entities::room_addressing::resolve_mention_spans;
        let scope = InboxReadScope {
            company_id,
            target: AddressTarget::Desk(room_id),
        };
        let room = self
            .require_readable_inbox(viewer, scope)
            .await?
            .filter(Channel::is_room)
            .ok_or_else(|| AppError::NotFound("Room not found".into()))?;
        let handles: std::collections::HashMap<_, _> = self
            .thread_persistence
            .room_roster_handles(company_id, room.id)
            .await?
            .into_iter()
            .map(|handle| (handle.principal, handle.handle))
            .collect();
        let labels: std::collections::HashMap<_, _> = self
            .channel_persistence
            .room_members(company_id, room.id)
            .await?
            .into_iter()
            .map(|member| (member.principal_id, member.label))
            .collect();
        let mut kept = Vec::new();
        let mut dropped = Vec::new();
        for span in spans {
            let valid = resolve_mention_spans(text, std::slice::from_ref(span), |principal| {
                handles.get(&principal).cloned()
            })
            .is_ok();
            match (
                valid,
                handles.get(&span.principal),
                labels.get(&span.principal),
            ) {
                (true, Some(handle), Some(label)) => {
                    kept.push(crate::entities::room_timeline::RoomKeptMention {
                        start: span.start,
                        end: span.end,
                        principal_id: span.principal,
                        handle: handle.clone(),
                        label: label.clone(),
                    })
                }
                (_, handle, label) => {
                    dropped.push(crate::entities::room_timeline::RoomDroppedMention {
                        text: text.get(span.start..span.end).map(str::to_owned),
                        left_room: handle.is_none() || label.is_none(),
                    })
                }
            }
        }
        Ok((kept, dropped))
    }

    async fn readable_room(&self, viewer: &Viewer, scope: ThreadReadScope) -> AppResult<Channel> {
        self.readable_thread(
            viewer,
            scope.inbox.company_id,
            scope.inbox.target,
            scope.thread_id,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
        self.require_readable_inbox(viewer, scope.inbox)
            .await?
            .filter(Channel::is_room)
            .ok_or_else(|| AppError::NotFound("Room not found".into()))
    }

    /// Protocol metadata shown by simulation still belongs to the classified message.
    pub async fn viewer_email_reply_context(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
    ) -> AppResult<Option<EmailReplyContext>> {
        self.readable_thread(
            viewer,
            scope.inbox.company_id,
            scope.inbox.target,
            scope.thread_id,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
        let Some(context) = self
            .thread_persistence
            .latest_email_reply_context(scope.thread_id)
            .await?
        else {
            return Ok(None);
        };
        let message = self
            .get_thread_message_view(viewer, scope, context.canonical_id)
            .await?;
        Ok(message
            .filter(|message| !message.restricted)
            .map(|_| context))
    }

    pub async fn get_thread_history(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
    ) -> AppResult<Vec<ThreadMessageView>> {
        self.readable_thread(
            viewer,
            scope.inbox.company_id,
            scope.inbox.target,
            scope.thread_id,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
        let messages = self
            .thread_persistence
            .list_thread_message_views(scope.thread_id)
            .await?;
        self.project_messages(viewer, scope, messages).await
    }

    pub async fn get_thread_messages_after(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
        after: Option<MessageCursor>,
        limit: usize,
    ) -> AppResult<Vec<ThreadMessageView>> {
        self.readable_thread(
            viewer,
            scope.inbox.company_id,
            scope.inbox.target,
            scope.thread_id,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
        let messages = self
            .thread_persistence
            .list_thread_message_views_after(scope.thread_id, after, limit)
            .await?;
        self.project_messages(viewer, scope, messages).await
    }

    pub async fn get_thread_message_view(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
        message_id: CanonicalMessageId,
    ) -> AppResult<Option<ThreadMessageView>> {
        self.readable_thread(
            viewer,
            scope.inbox.company_id,
            scope.inbox.target,
            scope.thread_id,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
        let message = self
            .thread_persistence
            .get_thread_message_view(scope.thread_id, message_id)
            .await?;
        let projected = self
            .project_messages(viewer, scope, message.into_iter().collect())
            .await?;
        Ok(projected.into_iter().next())
    }

    /// Operational identifiers are visible only while the containing message is visible.
    pub async fn get_message_audit(
        &self,
        viewer: &Viewer,
        scope: ThreadReadScope,
        association_id: Uuid,
    ) -> AppResult<Option<MessageAuditView>> {
        self.readable_thread(
            viewer,
            scope.inbox.company_id,
            scope.inbox.target,
            scope.thread_id,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
        let audit = self
            .thread_persistence
            .get_message_audit(scope.inbox.company_id, association_id)
            .await?
            .filter(|audit| {
                audit.thread_id == scope.thread_id && audit.target == scope.inbox.target
            });
        self.require_readable_thread(viewer, scope).await?;
        let level = self.viewer_level(viewer, scope.inbox.company_id).await?;
        Ok(audit.filter(|audit| visible_to(level, audit.access_level)))
    }
}
