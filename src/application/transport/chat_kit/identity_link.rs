//! Issuing chat identity link codes (finding 01 #2).
//!
//! A member asks to link a chat account on one installation; they are shown a one-time code to
//! send, alone, from that account to the bot in a 1:1 conversation. The transport decoders redeem
//! it through [`ParticipantIdentityLinker::redeem_identity_link_code`].

use chrono::{DateTime, Duration, Utc};
use ring::rand::{SecureRandom, SystemRandom};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::ports::participant::{LinkCodeRedemption, ParticipantIdentityLinker},
    entities::{
        participant::PrincipalKind,
        transport::{
            IDENTITY_LINK_CODE_TTL_SECS, IdentityLinkCode, InboundEventIgnoreReason,
            InstallationId, QualifiedIdentity,
        },
    },
};

/// A code just issued: shown to the member once, never stored in this form.
#[derive(Debug, Clone)]
pub struct IssuedLinkCode {
    pub code: IdentityLinkCode,
    pub expires_at: DateTime<Utc>,
}

/// Issues a fresh link code for `user_id` on `installation_id`, replacing any earlier one.
pub async fn issue_identity_link_code(
    linker: &dyn ParticipantIdentityLinker,
    company_id: Uuid,
    user_id: Uuid,
    installation_id: InstallationId,
    now: DateTime<Utc>,
) -> AppResult<IssuedLinkCode> {
    let mut random = [0_u8; 8];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| AppError::Internal("No randomness for a link code".into()))?;
    let code = IdentityLinkCode::from_random(u64::from_le_bytes(random));
    let expires_at = now + Duration::seconds(IDENTITY_LINK_CODE_TTL_SECS);
    linker
        .start_identity_link(
            company_id,
            user_id,
            installation_id,
            &code.digest_hex(),
            expires_at,
        )
        .await?;
    Ok(IssuedLinkCode { code, expires_at })
}

/// Where an inbound chat message was posted, as far as link codes care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatConversation {
    /// Only the sender and the bot can read it: a code here may be redeemed.
    OneToOne,
    /// Others can read it.
    Shared,
}

/// Screens one inbound chat message for link codes, before any binding routing.
///
/// A 1:1 message that is nothing but a code is a redemption attempt; the answer is the ignore
/// reason to finish the event with (the code is never stored as a message). Any other message
/// carrying a code burns it: the people who can read that conversation must not be able to use
/// it. `Ok(None)` means: route the message as usual.
pub async fn screen_link_codes(
    linker: &dyn ParticipantIdentityLinker,
    company_id: Uuid,
    installation_id: InstallationId,
    author: &QualifiedIdentity,
    conversation: ChatConversation,
    text: &str,
    display_label: Option<&str>,
) -> AppResult<Option<InboundEventIgnoreReason>> {
    if conversation == ChatConversation::OneToOne
        && let Some(code) = IdentityLinkCode::sole(text)
    {
        match linker
            .redeem_identity_link_code(company_id, installation_id, author, &code, display_label)
            .await?
        {
            LinkCodeRedemption::Linked => {
                return Ok(Some(InboundEventIgnoreReason::IdentityLinked));
            }
            LinkCodeRedemption::Refused => {
                return Ok(Some(InboundEventIgnoreReason::IdentityLinkRefused));
            }
            LinkCodeRedemption::NoOpenChallenge => {}
        }
    }
    burn_seen_link_codes(linker, company_id, text).await?;
    Ok(None)
}

/// Burns any code in text that others saw but that is not otherwise stored or screened, such as
/// a chat message edited to carry one. Never redeems.
pub async fn burn_seen_link_codes(
    linker: &dyn ParticipantIdentityLinker,
    company_id: Uuid,
    text: &str,
) -> AppResult<()> {
    if !IdentityLinkCode::scan(text).is_empty() {
        linker.burn_exposed_link_codes(company_id, &[text]).await?;
    }
    Ok(())
}

/// Returns `true` iff `identity` is a `verified` external identity linked to a `person` principal
/// backed by a real user account — matching the authoritative predicate in `settle_callback`.
pub async fn is_verified_linked_person(
    linker: &dyn ParticipantIdentityLinker,
    company_id: Uuid,
    identity: &QualifiedIdentity,
) -> AppResult<bool> {
    let found = linker
        .find_verified_principal_for_identity(company_id, identity)
        .await?;
    Ok(matches!(
        found,
        Some((principal, _)) if principal.kind == PrincipalKind::Person && principal.user_id.is_some()
    ))
}
