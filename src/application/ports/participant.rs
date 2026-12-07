//! Shared principal-access facts and observed identity contract.
use crate::{
    app_error::AppResult,
    entities::{
        participant::{
            IdentityClaimMetadata, IdentityProvenance, Principal, PrincipalAccessContext,
            PrincipalIdentity,
        },
        transport::{IdentityNamespace, IdentitySubject, QualifiedIdentity, TransportKind},
        value_objects::ChannelSlug,
    },
};
use async_trait::async_trait;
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

/// Explicit member identity linking and provider-profile-claim recording for installed chat
/// transports (Slack, Microsoft Teams, WhatsApp).
///
/// Provider profile emails are recorded strictly as `provider_profile_claim` metadata and NEVER
/// auto-merge into a `person` principal or confer authorization.
#[async_trait]
pub trait ParticipantIdentityLinker: Send + Sync {
    /// Explicitly links `identity` to the active company member `user_id`'s `person` principal as
    /// `status = 'verified'`, `provenance = 'account'`. Refuses hijacking an identity already
    /// verified to another person principal (`Conflict`).
    async fn link_verified_identity(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        identity: &QualifiedIdentity,
        display_label: Option<&str>,
        claimed_email: Option<&str>,
    ) -> AppResult<PrincipalIdentity>;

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
