//! Linking a chat account in tests the way production does (finding 01 #2): the member is issued
//! a one-time code, which is then redeemed as if the account had sent it in a 1:1 chat. There is
//! no other way to make a chat identity `verified`.

use chrono::Utc;
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    application::{
        ports::participant::{LinkCodeRedemption, ParticipantIdentityLinker},
        transport::chat_kit::identity_link::issue_identity_link_code,
    },
    entities::transport::{
        IdentityNamespace, IdentitySubject, InstallationId, QualifiedIdentity, TransportKind,
    },
    use_cases::integration::InstallationPersistence,
};

/// The identity a decoder would build for `subject` arriving on `installation_id`.
pub(crate) async fn chat_identity_on(
    persistence: &PostgresPersistence,
    company_id: Uuid,
    installation_id: InstallationId,
    subject: &str,
) -> QualifiedIdentity {
    let installation = persistence
        .get_installation(company_id, installation_id)
        .await
        .expect("read installation")
        .expect("installation exists");
    let (namespace, subject) = match installation.transport {
        TransportKind::WhatsApp => (installation.id.to_string(), subject.to_string()),
        TransportKind::MicrosoftTeams => (
            installation.external_tenant_key.as_str().to_string(),
            subject.to_ascii_lowercase(),
        ),
        _ => (
            installation.external_tenant_key.as_str().to_string(),
            subject.to_string(),
        ),
    };
    QualifiedIdentity::new(
        installation.transport,
        IdentityNamespace::parse(namespace).expect("namespace"),
        IdentitySubject::parse(subject).expect("subject"),
    )
}

/// Links `subject` on `installation_id` to member `user_id` by issuing and redeeming a code.
/// A redemption that does not link is reported as `Conflict`.
pub(crate) async fn link_chat_account(
    persistence: &PostgresPersistence,
    company_id: Uuid,
    user_id: Uuid,
    installation_id: InstallationId,
    subject: &str,
) -> AppResult<()> {
    let issued = issue_identity_link_code(
        persistence,
        company_id,
        user_id,
        installation_id,
        Utc::now(),
    )
    .await?;
    let identity = chat_identity_on(persistence, company_id, installation_id, subject).await;
    match persistence
        .redeem_identity_link_code(company_id, installation_id, &identity, &issued.code, None)
        .await?
    {
        LinkCodeRedemption::Linked => Ok(()),
        other => Err(AppError::Conflict(format!(
            "the link code did not link: {other:?}"
        ))),
    }
}
