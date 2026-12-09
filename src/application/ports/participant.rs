//! Shared principal-access facts and observed identity contract.
use crate::{
    app_error::AppResult,
    entities::{
        participant::{
            IdentityClaimMetadata, IdentityProvenance, Principal, PrincipalAccessContext,
            PrincipalIdentity,
        },
        transport::{
            IdentityLinkCode, IdentityNamespace, IdentitySubject, InstallationId,
            QualifiedIdentity, TransportKind,
        },
        value_objects::ChannelSlug,
    },
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A direct inbox may retain history after its address has been retired.
#[derive(Debug, Clone)]
pub struct DirectInbox {
    pub principal: crate::entities::participant::Principal,
    pub slug: Option<crate::entities::value_objects::ChannelSlug>,
}
/// One sighting of a transport handle. Observing confers no grant; it only fixes which principal
/// every later decision about that handle will name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityObservation {
    pub identity: QualifiedIdentity,
    pub display_label: Option<String>,
    pub claim_metadata: IdentityClaimMetadata,
    pub provenance: IdentityProvenance,
}

/// The actor facts channel policy needs, looked up by whichever handle the caller arrived with.
#[async_trait]
pub trait PrincipalAccessPersistence:
    crate::application::ports::administration::AdministrationPersistence
{
    /// Bounded current-viewer listing, including owner-readable archived personal targets.
    async fn direct_inboxes(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        limit: usize,
    ) -> AppResult<Vec<DirectInbox>>;

    /// Whether `user_id` may open `target`'s direct inbox (Plan 11 04F: for an agent target, true
    /// for the owner, a participant on a thread of that agent, or a person admitted to write to it).
    async fn can_open_direct_inbox(
        &self,
        company_id: Uuid,
        target: crate::entities::transport::PrincipalId,
        user_id: Uuid,
    ) -> AppResult<bool>;

    /// Tenant-scoped target lookup. A missing principal never borrows another company's policy.
    async fn principal_by_id(
        &self,
        company_id: Uuid,
        principal_id: crate::entities::transport::PrincipalId,
    ) -> AppResult<Option<crate::entities::participant::Principal>>;

    /// For an inbound message: who this transport handle is to the company.
    async fn access_context_for_identity(
        &self,
        company_id: Uuid,
        identity: &QualifiedIdentity,
    ) -> AppResult<PrincipalAccessContext>;

    /// For a signed-in session: who this account is to the company. `None` means the account has
    /// no principal in it at all. An account whose current email is unverified retains its
    /// principal for attribution and membership, but has withheld grant authority so an email
    /// allowlist cannot authorize it.
    async fn access_context_for_user(
        &self,
        company_id: Uuid,
        user_id: Uuid,
    ) -> AppResult<Option<PrincipalAccessContext>>;
}

/// What redeeming a chat identity link code did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkCodeRedemption {
    /// The sender is now (or, for a retried event, already was) linked by this code.
    Linked,
    /// A challenge matched but may not link this sender; it is burned and the message must not
    /// be stored.
    Refused,
    /// No open, unexpired challenge has this code: handle the message as any other.
    NoOpenChallenge,
}

/// Member identity linking and provider-profile-claim recording for installed chat transports
/// (Slack, Microsoft Teams, WhatsApp).
///
/// A chat identity becomes `verified` only by redeeming a one-time code sent from it, never from
/// a typed account ID. Provider profile emails are recorded strictly as `provider_profile_claim`
/// metadata and NEVER auto-merge into a `person` principal or confer authorization.
#[async_trait]
pub trait ParticipantIdentityLinker: Send + Sync {
    /// Opens a chat identity link challenge for active company member `user_id` on
    /// `installation_id`, keyed by the SHA-256 digest of the one-time code shown to them. Every
    /// other challenge of that member on that installation is removed. Refuses a non-member
    /// (`Forbidden`) and an installation that is missing, unusable or not a chat transport.
    async fn start_identity_link(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        installation_id: InstallationId,
        code_digest: &str,
        expires_at: DateTime<Utc>,
    ) -> AppResult<()>;

    /// Redeems `code`, received from `identity` in a 1:1 conversation on `installation_id`: the
    /// provider authenticated the sender, so a matching open challenge proves the member controls
    /// `identity`, which is then linked to them as `verified` (finding 01 #2). A refused
    /// redemption burns the challenge. See [`LinkCodeRedemption`].
    async fn redeem_identity_link_code(
        &self,
        company_id: Uuid,
        installation_id: InstallationId,
        identity: &QualifiedIdentity,
        code: &IdentityLinkCode,
        display_label: Option<&str>,
    ) -> AppResult<LinkCodeRedemption>;

    /// Burns every open challenge of `company_id` whose code appears in `texts`: the message was
    /// posted where others can read it, so the code no longer proves anything.
    async fn burn_exposed_link_codes(&self, company_id: Uuid, texts: &[&str]) -> AppResult<()>;

    /// Records an observed external identity with `provenance = 'provider_profile_claim'` and
    /// diagnostic email claim metadata without merging into any `person` principal.
    async fn record_provider_profile_claim(
        &self,
        company_id: Uuid,
        identity: &QualifiedIdentity,
        display_label: Option<&str>,
        claimed_email: Option<&str>,
    ) -> AppResult<crate::use_cases::participant::IdentityResolution>;

    /// Lists every verified non-email (or all) external identity linked to `user_id` in `company_id`.
    async fn list_verified_identities_for_user(
        &self,
        company_id: Uuid,
        user_id: Uuid,
    ) -> AppResult<Vec<PrincipalIdentity>>;

    /// Removes a previously linked external identity belonging to `user_id` in `company_id`.
    async fn unlink_verified_identity(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        transport: TransportKind,
        namespace: &IdentityNamespace,
        subject: &IdentitySubject,
    ) -> AppResult<bool>;

    /// Resolves a verified external identity to its `person` principal and primary handle slug, if any.
    async fn find_verified_principal_for_identity(
        &self,
        company_id: Uuid,
        identity: &QualifiedIdentity,
    ) -> AppResult<Option<(Principal, Option<ChannelSlug>)>>;
}
