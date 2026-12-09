//! Chat identity link challenges: a member proves control of a chat account by sending a one-time
//! code from it (finding 01 #2). See `entities::transport::IdentityLinkCode`.
//!
//! Lock order, everywhere a challenge and an identity are both touched: the challenge row first,
//! then the identity key. Burning exposed codes in the inbound commit happens before that commit
//! takes any identity lock, so the two paths never wait on each other in opposite orders.

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::{IdentityDb, checked_label, load_resolution, lock_identity_key};
use crate::{
    app_error::{AppError, AppResult},
    application::ports::participant::LinkCodeRedemption,
    entities::{
        participant::{IdentityClaimMetadata, IdentityStatus},
        transport::{
            IdentityLinkCode, InstallationId, ParticipantIdentityId, QualifiedIdentity,
            TransportKind,
        },
    },
};

/// The active member's `person` principal in `company_id`, or `None` when `user_id` is not an
/// active member.
async fn member_principal_on(
    connection: &mut PgConnection,
    company_id: Uuid,
    user_id: Uuid,
) -> AppResult<Option<Uuid>> {
    sqlx::query_scalar(
        r#"SELECT p.id
             FROM principals AS p
             JOIN LATERAL public.membership_of(p.user_id, p.company_id) AS m ON true
            WHERE p.company_id = $1
              AND p.user_id = $2
              AND p.kind = 'person'"#,
    )
    .bind(company_id)
    .bind(user_id)
    .fetch_optional(&mut *connection)
    .await
    .map_err(AppError::from)
}

/// Whether `principal_id` is still an active member's `person` principal.
async fn principal_is_member_on(
    connection: &mut PgConnection,
    company_id: Uuid,
    principal_id: Uuid,
) -> AppResult<bool> {
    let found: Option<i32> = sqlx::query_scalar(
        r#"SELECT 1
             FROM principals AS p
             JOIN LATERAL public.membership_of(p.user_id, p.company_id) AS m ON true
            WHERE p.company_id = $1
              AND p.id = $2
              AND p.kind = 'person'"#,
    )
    .bind(company_id)
    .bind(principal_id)
    .fetch_optional(&mut *connection)
    .await
    .map_err(AppError::from)?;
    Ok(found.is_some())
}

pub(super) async fn start_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    user_id: Uuid,
    installation_id: InstallationId,
    code_digest: &str,
    expires_at: DateTime<Utc>,
) -> AppResult<()> {
    let Some(principal_id) = member_principal_on(tx, company_id, user_id).await? else {
        return Err(AppError::Forbidden(
            "Only active members of this company may link an external messaging identity.".into(),
        ));
    };
    let installation: Option<(String, String)> = sqlx::query_as(
        "SELECT transport, status FROM integration_installations WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(installation_id.as_uuid())
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let Some((transport, status)) = installation else {
        return Err(AppError::NotFound(
            "Messaging installation not found.".into(),
        ));
    };
    let chat = [
        TransportKind::Slack,
        TransportKind::MicrosoftTeams,
        TransportKind::WhatsApp,
    ]
    .iter()
    .any(|kind| kind.as_str() == transport);
    if !chat || status != "active" {
        return Err(AppError::BadRequest(
            "Chat accounts can be linked only on an active Slack, Teams or WhatsApp installation."
                .into(),
        ));
    }
    // Settled challenges stay a day, so a retried redemption event still finds the one it
    // consumed, then go.
    sqlx::query(
        "DELETE FROM chat_identity_link_challenges \
         WHERE company_id = $1 AND principal_id = $2 AND installation_id = $3 \
           AND settled_at < clock_timestamp() - interval '1 day'",
    )
    .bind(company_id)
    .bind(principal_id)
    .bind(installation_id.as_uuid())
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    // One open challenge per member and installation, held by the partial unique index even
    // when two starts race: the newer code replaces the open one, so only it can be redeemed.
    sqlx::query(
        "INSERT INTO chat_identity_link_challenges \
             (id, company_id, principal_id, installation_id, code_digest, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (company_id, principal_id, installation_id) WHERE state = 'open' \
         DO UPDATE SET code_digest = EXCLUDED.code_digest, expires_at = EXCLUDED.expires_at, \
                       created_at = clock_timestamp()",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(principal_id)
    .bind(installation_id.as_uuid())
    .bind(code_digest)
    .bind(expires_at)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct ChallengeRow {
    id: Uuid,
    principal_id: Uuid,
    installation_id: Uuid,
    state: String,
    expired: bool,
    linked_identity_id: Option<Uuid>,
}

/// A challenge's stored `state`, parsed once at the boundary.
enum ChallengeState {
    Open,
    Linked,
    Burned,
}

impl ChallengeState {
    fn parse(stored: &str) -> AppResult<Self> {
        match stored {
            "open" => Ok(Self::Open),
            "linked" => Ok(Self::Linked),
            "burned" => Ok(Self::Burned),
            other => Err(AppError::Internal(format!(
                "Unknown identity link challenge state '{other}'"
            ))),
        }
    }
}

async fn burn_on(tx: &mut Transaction<'_, Postgres>, company_id: Uuid, id: Uuid) -> AppResult<()> {
    sqlx::query(
        "UPDATE chat_identity_link_challenges \
            SET state = 'burned', settled_at = clock_timestamp() \
          WHERE company_id = $1 AND id = $2 AND state = 'open'",
    )
    .bind(company_id)
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

pub(super) async fn redeem_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    installation_id: InstallationId,
    identity: &QualifiedIdentity,
    code: &IdentityLinkCode,
    display_label: Option<&str>,
) -> AppResult<LinkCodeRedemption> {
    let challenge: Option<ChallengeRow> = sqlx::query_as(
        "SELECT id, principal_id, installation_id, state, \
                expires_at <= clock_timestamp() AS expired, linked_identity_id \
           FROM chat_identity_link_challenges \
          WHERE company_id = $1 AND code_digest = $2 \
          FOR UPDATE",
    )
    .bind(company_id)
    .bind(code.digest_hex())
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let Some(challenge) = challenge else {
        return Ok(LinkCodeRedemption::NoOpenChallenge);
    };

    lock_identity_key(tx, company_id, identity).await?;
    let existing = load_resolution(tx, company_id, identity).await?;

    // Settled first, so a retried event that already linked stays idempotent after expiry.
    match ChallengeState::parse(&challenge.state)? {
        ChallengeState::Linked => {
            let same = existing.as_ref().is_some_and(|found| {
                Some(found.identity.id.as_uuid()) == challenge.linked_identity_id
            });
            return Ok(if same {
                LinkCodeRedemption::Linked
            } else {
                LinkCodeRedemption::Refused
            });
        }
        ChallengeState::Burned => return Ok(LinkCodeRedemption::Refused),
        ChallengeState::Open => {}
    }
    if challenge.expired {
        return Ok(LinkCodeRedemption::NoOpenChallenge);
    }

    let other_owner = existing.as_ref().is_some_and(|found| {
        found.identity.status == IdentityStatus::Verified
            && found.principal.id.as_uuid() != challenge.principal_id
    });
    if challenge.installation_id != installation_id.as_uuid()
        || other_owner
        || !principal_is_member_on(tx, company_id, challenge.principal_id).await?
    {
        burn_on(tx, company_id, challenge.id).await?;
        return Ok(LinkCodeRedemption::Refused);
    }

    let identity_id = link_on(
        tx,
        company_id,
        challenge.principal_id,
        identity,
        display_label,
    )
    .await?;
    sqlx::query(
        "UPDATE chat_identity_link_challenges \
            SET state = 'linked', linked_identity_id = $3, settled_at = clock_timestamp() \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(challenge.id)
    .bind(identity_id)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(LinkCodeRedemption::Linked)
}

/// Links `identity` to `principal_id` as `verified` and re-attributes the messages it authored.
/// Only a redeemed code reaches here: the sender proved control of `identity`, so its earlier
/// messages are the member's too.
async fn link_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    principal_id: Uuid,
    identity: &QualifiedIdentity,
    display_label: Option<&str>,
) -> AppResult<Uuid> {
    let label = checked_label(
        display_label.map(ToOwned::to_owned),
        identity.subject().as_str(),
    )?;
    let claims = serde_json::to_value(IdentityClaimMetadata::account())
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let row: IdentityDb = sqlx::query_as(
        r#"WITH linked AS (
               INSERT INTO participant_identities
                   (id, company_id, principal_id, transport, namespace, subject, display_label,
                    status, claim_metadata, provenance)
               VALUES ($1, $2, $3, $4, $5, $6, $7, 'verified', $8, 'account')
               ON CONFLICT (company_id, transport, namespace, subject) DO UPDATE SET
                   principal_id = EXCLUDED.principal_id,
                   display_label = EXCLUDED.display_label,
                   status = 'verified',
                   claim_metadata = EXCLUDED.claim_metadata,
                   provenance = 'account',
                   updated_at = CURRENT_TIMESTAMP
               RETURNING id, company_id, principal_id, transport, namespace, subject,
                         display_label, status, claim_metadata, provenance,
                         created_at, updated_at
           ),
           reattributed AS (
               UPDATE messages AS message
                  SET author_principal_id = $3
                 FROM linked
                WHERE message.company_id = $2
                  AND message.authored_identity_id = linked.id
                  AND message.author_principal_id <> $3
           )
           SELECT id, company_id, principal_id, transport, namespace, subject, display_label,
                  status, claim_metadata, provenance, created_at, updated_at
             FROM linked"#,
    )
    .bind(ParticipantIdentityId::random().as_uuid())
    .bind(company_id)
    .bind(principal_id)
    .bind(identity.transport().as_str())
    .bind(identity.namespace().as_str())
    .bind(identity.subject().as_str())
    .bind(&label)
    .bind(&claims)
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(row.id)
}

/// Burns every open challenge of `company_id` whose code appears in `texts`. Runs inside the
/// inbound commit, before it takes any identity lock, so a code that reaches a stored message is
/// dead in the same transaction that stores it.
pub(crate) async fn burn_exposed_link_codes_on(
    connection: &mut PgConnection,
    company_id: Uuid,
    texts: &[&str],
) -> AppResult<()> {
    let digests: Vec<String> = texts
        .iter()
        .flat_map(|text| IdentityLinkCode::scan(text))
        .map(|code| code.digest_hex())
        .collect();
    if digests.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE chat_identity_link_challenges \
            SET state = 'burned', settled_at = clock_timestamp() \
          WHERE company_id = $1 AND state = 'open' AND code_digest = ANY($2)",
    )
    .bind(company_id)
    .bind(&digests)
    .execute(&mut *connection)
    .await
    .map_err(AppError::from)?;
    Ok(())
}
