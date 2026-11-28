//! The rooms JSON API's addressed message (09R-P05-D2 D2.1): the composer's ingest, with an
//! idempotency key whose replay is decided before any preflight runs.
use sha2::{Digest, Sha256};

use super::*;
use crate::entities::room_addressing::MentionSpan;
use crate::entities::room_timeline::AddressedVia;

/// The largest message body the API takes (05B.1 bounds).
pub const MAX_ROOM_API_TEXT_BYTES: usize = 65_536;
/// RFC 5322's line limit is the subject's.
pub const MAX_ROOM_API_SUBJECT_BYTES: usize = 998;
pub const MAX_ROOM_API_KEY_BYTES: usize = 128;

/// One addressed message as the API received it; mentions are byte offsets of `text_body`.
#[derive(Debug, Clone)]
pub struct RoomApiPost {
    pub thread_id: Option<Uuid>,
    pub subject: Option<String>,
    pub text_body: String,
    pub mentions: Vec<MentionSpan>,
    pub reply_to_message_id: Option<Uuid>,
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomApiPosted {
    Created {
        message_id: Uuid,
        thread_id: Uuid,
    },
    /// The key's earlier message, which this request repeats.
    Replayed {
        message_id: Uuid,
        thread_id: Uuid,
    },
}

fn room_not_found() -> AppError {
    AppError::NotFound("Room not found".into())
}

fn key_reused() -> AppError {
    AppError::Conflict("This key was used for a different message.".into())
}

impl RoomApiPost {
    /// The bounds a boundary owes before any read (05B.1).
    pub fn check_bounds(&self) -> AppResult<()> {
        let key = self.key.as_bytes();
        if key.is_empty()
            || key.len() > MAX_ROOM_API_KEY_BYTES
            || !key.iter().all(|byte| byte.is_ascii_graphic())
        {
            return Err(AppError::BadRequest(
                "Idempotency-Key must be 1 to 128 visible ASCII characters.".into(),
            ));
        }
        if self.text_body.trim().is_empty() || self.text_body.len() > MAX_ROOM_API_TEXT_BYTES {
            return Err(AppError::BadRequest(
                "text_body must be 1 to 65,536 bytes.".into(),
            ));
        }
        if self
            .subject
            .as_ref()
            .is_some_and(|subject| subject.len() > MAX_ROOM_API_SUBJECT_BYTES)
        {
            return Err(AppError::BadRequest(
                "subject must be at most 998 bytes.".into(),
            ));
        }
        if self.mentions.len() > crate::entities::room_addressing::MAX_ROOM_ADDRESSEES {
            return Err(AppError::BadRequest(
                "A room message can address at most 16 members.".into(),
            ));
        }
        Ok(())
    }
}

/// The application Message-ID's nonce for this caller's key in this room: SHA-256 over the four
/// facts, as a version-8 UUID, so it never equals a `new_v4` nonce.
pub fn room_api_nonce(company_id: Uuid, room_id: Uuid, user_id: Uuid, key: &str) -> Uuid {
    let mut digest = Sha256::new();
    digest.update(b"openbot room api v1\0");
    digest.update(company_id.as_bytes());
    digest.update(room_id.as_bytes());
    digest.update(user_id.as_bytes());
    digest.update(key.as_bytes());
    let bytes: [u8; 16] = digest.finalize()[..16]
        .try_into()
        .expect("a SHA-256 digest has 32 bytes");
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

impl ThreadUseCases {
    /// Post an addressed message into a room as the caller, idempotently.
    ///
    /// Order (D2.1): the caller must read and participate in the room — a non-member or removed
    /// member is answered not-found before the key is looked at; then a stored message under the
    /// key is compared with this request and answered without any preflight; only then does the
    /// composer's ingest run. A concurrent request that stored the key first is compared the same
    /// way.
    pub async fn post_room_message(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        room_id: Uuid,
        post: RoomApiPost,
    ) -> AppResult<RoomApiPosted> {
        post.check_bounds()?;
        let scope = InboxReadScope {
            company_id,
            target: AddressTarget::Desk(room_id),
        };
        let room = match self.require_readable_inbox(viewer, scope).await {
            Ok(room) => room.filter(Channel::is_room).ok_or_else(room_not_found)?,
            Err(AppError::NotFound(_) | AppError::Forbidden(_)) => return Err(room_not_found()),
            Err(error) => return Err(error),
        };
        let context = self
            .participant_persistence
            .access_context_for_user(company_id, viewer.user_id)
            .await?
            .ok_or_else(room_not_found)?;
        if !room.participant_access(context).authorized {
            return Err(room_not_found());
        }
        let caller = context.principal_id.ok_or_else(room_not_found)?;
        let company = self
            .company_persistence
            .get_by_id(company_id)
            .await?
            .ok_or_else(room_not_found)?;
        let nonce = room_api_nonce(company_id, room_id, viewer.user_id, &post.key);
        let key = self.application_message_key(&company.slug, nonce)?;
        let binding = self
            .inbound_binding(&company, &Inbox::Desk(Box::new(room.clone())))
            .await?
            .ok_or_else(room_not_found)?;
        if let Some(stored) = self
            .correlation_store
            .message_for_external_key(binding, &key)
            .await?
        {
            let thread_id = self
                .correlation_store
                .thread_for_message_keys(binding, std::slice::from_ref(&key))
                .await?
                .ok_or_else(key_reused)?;
            if !self
                .stored_post_matches(viewer, caller, &room, thread_id, stored, &post)
                .await?
            {
                return Err(key_reused());
            }
            return Ok(RoomApiPosted::Replayed {
                message_id: stored.as_uuid(),
                thread_id,
            });
        }

        let author = qualified_email_identity(viewer.email.as_str())?;
        let mut ingress = CanonicalMessageIngress::new(
            company_id,
            AddressTarget::Desk(room_id),
            author,
            post.text_body.clone(),
            IngressOrigin::TrustedApplication,
        )
        .with_idempotency(nonce)
        .with_reply_delivery(ReplyDelivery::InAppOnly)
        .with_mentions(post.mentions.clone());
        if let Some(subject) = &post.subject {
            ingress = ingress.with_subject(subject.clone());
        }
        if let Some(thread) = post.thread_id {
            ingress = ingress.with_target_thread(thread);
        }
        if let Some(parent) = post.reply_to_message_id {
            ingress = ingress.with_reply_to_message(CanonicalMessageId::new(parent));
        }
        let ingest = match self.ingest_canonical(ingress).await {
            Ok(ingest) => ingest,
            // A concurrent request with this key and another body stored first.
            Err(AppError::Conflict(_)) => return Err(key_reused()),
            Err(error) => return Err(error),
        };
        let (Some(thread), Some(message)) =
            (ingest.thread.as_ref(), ingest.inbound_message.as_ref())
        else {
            return Err(match ingest.rejection {
                Some(IngestRejection::UnknownRecipient) | None => room_not_found(),
                Some(rejection) => AppError::BadRequest(rejection.as_str().into()),
            });
        };
        // A concurrent request with this key and this body stored first: the commit recognised
        // it, so this answers with that message; compare all the same (D2.1).
        if !self
            .stored_post_matches(
                viewer,
                caller,
                &room,
                thread.id,
                message.canonical_id,
                &post,
            )
            .await?
        {
            return Err(key_reused());
        }
        Ok(RoomApiPosted::Created {
            message_id: message.canonical_id.as_uuid(),
            thread_id: thread.id,
        })
    }

    /// Whether the stored message is this caller's application post of `post`: posted through
    /// the product by `caller` (an inbound email carrying the same Message-ID is never a replay,
    /// D2.1), in the same thread (an absent `thread_id` matches the one the first request opened),
    /// with the same subject as the ingest defaults it, the same submitted body (compared before
    /// the ingest's quoted-history strip, which may shorten what it stores), the same `mention`
    /// addressees by principal in position order (the author is never its own addressee), and the
    /// same reply target. Offsets are not compared: they are not stored and a span must spell the
    /// handle, so equal text and principals have one effect.
    async fn stored_post_matches(
        &self,
        viewer: &Viewer,
        caller: crate::entities::transport::PrincipalId,
        room: &Channel,
        thread_id: Uuid,
        stored: CanonicalMessageId,
        post: &RoomApiPost,
    ) -> AppResult<bool> {
        if post.thread_id.is_some_and(|thread| thread != thread_id) {
            return Ok(false);
        }
        let author = self
            .thread_persistence
            .room_application_post_author(room.company_id, room.id, thread_id, stored)
            .await?;
        if author != Some(caller) {
            return Ok(false);
        }
        let Some(message) = self
            .thread_persistence
            .get_thread_message(thread_id, stored)
            .await?
        else {
            return Ok(false);
        };
        let thread = self
            .thread_persistence
            .get_thread_by_id(room.company_id, thread_id)
            .await?;
        // The ingest defaults the subject from the thread the post continues (directly or through
        // its reply target), else as a new conversation's.
        let continues = post.thread_id.is_some() || post.reply_to_message_id.is_some();
        let subject = super::ingest::canonical_subject(
            post.subject.clone(),
            thread.as_ref().filter(|_| continues),
        );
        let content = CanonicalContent::parse(subject, post.text_body.clone())
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let submitted = self
            .thread_persistence
            .get_message_protocol_extension(room.company_id, stored)
            .await?;
        let submitted = submitted
            .email_metadata()
            .and_then(|email| email.raw_text_body.as_deref());
        if message.subject != content.subject() || submitted != Some(post.text_body.as_str()) {
            return Ok(false);
        }
        let entry = self
            .thread_persistence
            .room_timeline(
                room.company_id,
                room.id,
                thread_id,
                &[stored.as_uuid()],
                viewer.user_id,
            )
            .await?
            .remove(&stored.as_uuid())
            .unwrap_or_default();
        let stored_mentions: Vec<_> = entry
            .addressees
            .iter()
            .filter(|addressee| addressee.via == AddressedVia::Mention)
            .map(|addressee| addressee.principal_id)
            .collect();
        let mut requested = Vec::new();
        for span in &post.mentions {
            if span.principal != caller && !requested.contains(&span.principal) {
                requested.push(span.principal);
            }
        }
        if stored_mentions != requested {
            return Ok(false);
        }
        // A named reply target must be the stored one (the ingest keeps it only when it is in
        // the thread). An absent one matches what the ingest inferred, the thread's latest turn
        // when the first request landed, which a later retry cannot reconstruct.
        let stored_reply = entry.reply_to.map(|reply| reply.message_id);
        Ok(post.reply_to_message_id.is_none() || stored_reply == post.reply_to_message_id)
    }
}
