use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::adapters::persistence::PostgresPersistence;
use crate::adapters::protocols::email::EmailIdentity;
use crate::app_error::AppError;
use crate::app_error::AppResult;
use crate::application::ports::participant::IdentityObservation;
use crate::application::ports::participant::ParticipantIdentityLinker;
use crate::application::ports::participant::PrincipalAccessPersistence;
use crate::entities::company_member::CompanyMembership;
use crate::entities::participant::IdentityClaimMetadata;
use crate::entities::participant::IdentityProvenance;
use crate::entities::participant::IdentityStatus;
use crate::entities::participant::Principal;
use crate::entities::participant::PrincipalAccessContext;
use crate::entities::participant::PrincipalGrantAuthority;
use crate::entities::participant::PrincipalIdentity;
use crate::entities::participant::PrincipalKind;
use crate::entities::transport::IdentityNamespace;
use crate::entities::transport::IdentitySubject;
use crate::entities::transport::ParticipantIdentityId;
use crate::entities::transport::PrincipalId;
use crate::entities::transport::QualifiedIdentity;
use crate::entities::transport::TransportKind;
use crate::entities::value_objects::EmailAddress;
use crate::use_cases::channel::person_address_base;
use crate::use_cases::participant::IdentityDirectory;
use crate::use_cases::participant::IdentityResolution;

mod person;

#[derive(sqlx::FromRow)]
struct PrincipalDb {
    id: Uuid,
    company_id: Uuid,
    kind: String,
    user_id: Option<Uuid>,
    agent_id: Option<Uuid>,
    display_label: String,
    open_to_public: bool,
    settings_revision: i64,
    historical_person_user_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<PrincipalDb> for Principal {
    type Error = AppError;

    fn try_from(row: PrincipalDb) -> AppResult<Self> {
        Ok(Self {
            id: PrincipalId::new(row.id),
            company_id: row.company_id,
            kind: PrincipalKind::from_str(&row.kind).map_err(|error| {
                AppError::Internal(format!("Invalid principals.kind for {}: {error}", row.id))
            })?,
            user_id: row.user_id,
            agent_id: row.agent_id,
            display_label: row.display_label,
            open_to_public: row.open_to_public,
            settings_revision: row.settings_revision,
            historical_person_user_id: row.historical_person_user_id,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct IdentityDb {
    id: Uuid,
    company_id: Uuid,
    principal_id: Uuid,
    transport: String,
    namespace: String,
    subject: String,
    display_label: Option<String>,
    status: String,
    claim_metadata: serde_json::Value,
    provenance: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<IdentityDb> for PrincipalIdentity {
    type Error = AppError;

    fn try_from(row: IdentityDb) -> AppResult<Self> {
        let claim_metadata: IdentityClaimMetadata = serde_json::from_value(row.claim_metadata)
            .map_err(|error| {
                AppError::Internal(format!(
                    "Invalid participant_identities.claim_metadata for {}: {error}",
                    row.id
                ))
            })?;
        if claim_metadata.version() != 1 {
            return Err(AppError::Internal(format!(
                "Unsupported participant_identities.claim_metadata version for {}",
                row.id
            )));
        }

        Ok(Self {
            id: ParticipantIdentityId::new(row.id),
            company_id: row.company_id,
            principal_id: PrincipalId::new(row.principal_id),
            transport: TransportKind::from_str(&row.transport).map_err(|error| {
                AppError::Internal(format!(
                    "Invalid participant_identities.transport for {}: {error}",
                    row.id
                ))
            })?,
            namespace: IdentityNamespace::parse(row.namespace).map_err(|error| {
                AppError::Internal(format!(
                    "Invalid participant_identities.namespace for {}: {error}",
                    row.id
                ))
            })?,
            subject: IdentitySubject::parse(row.subject).map_err(|error| {
                AppError::Internal(format!(
                    "Invalid participant_identities.subject for {}: {error}",
                    row.id
                ))
            })?,
            display_label: row.display_label,
            status: IdentityStatus::from_str(&row.status).map_err(|error| {
                AppError::Internal(format!(
                    "Invalid participant_identities.status for {}: {error}",
                    row.id
                ))
            })?,
            claim_metadata,
            provenance: IdentityProvenance::from_str(&row.provenance).map_err(|error| {
                AppError::Internal(format!(
                    "Invalid participant_identities.provenance for {}: {error}",
                    row.id
                ))
            })?,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

const PRINCIPAL_SELECT: &str = r#"
    SELECT id, company_id, kind, user_id, agent_id, display_label, created_at, updated_at,
           open_to_public, settings_revision, historical_person_user_id
    FROM principals
"#;

const IDENTITY_SELECT: &str = r#"
    SELECT id, company_id, principal_id, transport, namespace, subject, display_label, status,
           claim_metadata, provenance, created_at, updated_at
    FROM participant_identities
"#;

fn checked_label(label: Option<String>, fallback: &str) -> AppResult<String> {
    let label = label
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string());
    if label.len() > 255 {
        return Err(AppError::BadRequest(
            "Identity display label exceeds 255 bytes.".into(),
        ));
    }
    Ok(label)
}

async fn load_resolution(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
    identity: &QualifiedIdentity,
) -> AppResult<Option<IdentityResolution>> {
    let identity_query = format!(
        "{IDENTITY_SELECT} WHERE company_id = $1 AND transport = $2 AND namespace = $3 AND subject = $4"
    );
    let identity_row = sqlx::query_as::<_, IdentityDb>(&identity_query)
        .bind(company_id)
        .bind(identity.transport().as_str())
        .bind(identity.namespace().as_str())
        .bind(identity.subject().as_str())
        .fetch_optional(&mut *connection)
        .await
        .map_err(AppError::from)?;
    let Some(identity_row) = identity_row else {
        return Ok(None);
    };
    let principal_query = format!("{PRINCIPAL_SELECT} WHERE company_id = $1 AND id = $2");
    let principal_row = sqlx::query_as::<_, PrincipalDb>(&principal_query)
        .bind(company_id)
        .bind(identity_row.principal_id)
        .fetch_one(&mut *connection)
        .await
        .map_err(AppError::from)?;
    Ok(Some(IdentityResolution {
        principal: principal_row.try_into()?,
        identity: identity_row.try_into()?,
    }))
}

/// Serialize every writer of one tenant-qualified identity: the outsider resolver, account
/// registration and an account's address change all take this lock before reading the identity.
pub(super) async fn lock_identity_key(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
    identity: &QualifiedIdentity,
) -> AppResult<()> {
    sqlx::query(
        r#"SELECT pg_advisory_xact_lock(hashtextextended(
               $1::text || ':' || $2 || ':' || $3 || ':' || $4, 0))"#,
    )
    .bind(company_id)
    .bind(identity.transport().as_str())
    .bind(identity.namespace().as_str())
    .bind(identity.subject().as_str())
    .execute(&mut *connection)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

/// An account's registered mailbox as the email identity it is known by in every company.
pub(super) fn account_email_identity(email: &str) -> AppResult<QualifiedIdentity> {
    EmailIdentity::parse(EmailAddress::from(email))
        .map(EmailIdentity::qualify_default)
        .map_err(|error| AppError::BadRequest(format!("Invalid account email: {error}")))
}

/// Attach `identity` to the account's person principal as its verified account identity.
///
/// When the identity was somebody else's -- an outsider's address the account has just taken --
/// the messages sent from it move with it in the same statement: a message's author and its
/// authored identity must name the same principal, and the address is what sent them.
pub(super) async fn upsert_account_identity_on(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
    principal_id: PrincipalId,
    identity: &QualifiedIdentity,
    display_label: &str,
) -> AppResult<()> {
    let claims = serde_json::to_value(IdentityClaimMetadata::account())
        .map_err(|error| AppError::Internal(error.to_string()))?;
    sqlx::query(
        r#"WITH account_identity AS (
               INSERT INTO participant_identities
                   (id, company_id, principal_id, transport, namespace, subject, display_label,
                    status, claim_metadata, provenance)
               VALUES ($1, $2, $3, $4, $5, $6, $7, 'verified', $8, 'account')
               ON CONFLICT (company_id, transport, namespace, subject) DO UPDATE SET
                   principal_id = EXCLUDED.principal_id,
                   display_label = EXCLUDED.display_label,
                   status = 'verified', claim_metadata = EXCLUDED.claim_metadata,
                   provenance = 'account', updated_at = CURRENT_TIMESTAMP
               RETURNING id
           )
           UPDATE messages AS message
           SET author_principal_id = $3
           FROM account_identity
           WHERE message.company_id = $2
             AND message.authored_identity_id = account_identity.id
             AND message.author_principal_id <> $3"#,
    )
    .bind(ParticipantIdentityId::random().as_uuid())
    .bind(company_id)
    .bind(principal_id.as_uuid())
    .bind(identity.transport().as_str())
    .bind(identity.namespace().as_str())
    .bind(identity.subject().as_str())
    .bind(display_label)
    .bind(claims)
    .execute(&mut *connection)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

pub(crate) async fn resolve_or_create_external_identity_on(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
    observation: IdentityObservation,
) -> AppResult<IdentityResolution> {
    lock_identity_key(connection, company_id, &observation.identity).await?;

    if let Some(existing) = load_resolution(connection, company_id, &observation.identity).await? {
        return Ok(existing);
    }

    let principal_id = PrincipalId::random();
    let identity_id = ParticipantIdentityId::random();
    let label = checked_label(
        observation.display_label.clone(),
        observation.identity.subject().as_str(),
    )?;
    let claims = serde_json::to_value(&observation.claim_metadata)
        .map_err(|error| AppError::Internal(error.to_string()))?;

    sqlx::query(
        r#"INSERT INTO principals (id, company_id, kind, display_label)
           VALUES ($1, $2, 'external', $3)"#,
    )
    .bind(principal_id.as_uuid())
    .bind(company_id)
    .bind(&label)
    .execute(&mut *connection)
    .await
    .map_err(AppError::from)?;
    sqlx::query(
        r#"INSERT INTO participant_identities
               (id, company_id, principal_id, transport, namespace, subject, display_label,
                status, claim_metadata, provenance)
           VALUES ($1, $2, $3, $4, $5, $6, $7, 'observed', $8, $9)"#,
    )
    .bind(identity_id.as_uuid())
    .bind(company_id)
    .bind(principal_id.as_uuid())
    .bind(observation.identity.transport().as_str())
    .bind(observation.identity.namespace().as_str())
    .bind(observation.identity.subject().as_str())
    .bind(observation.display_label)
    .bind(claims)
    .bind(observation.provenance.as_str())
    .execute(&mut *connection)
    .await
    .map_err(AppError::from)?;

    load_resolution(connection, company_id, &observation.identity)
        .await?
        .ok_or_else(|| AppError::Internal("Created identity was not found.".into()))
}

/// Give an account its company principal, with its mailbox as a verified email identity.
///
/// If that mailbox was already seen as an outsider, the existing external principal is *promoted*
/// rather than duplicated, so the threads it is already a party to stay attached to the person who
/// just joined. The promotion is keyed on the account's own registered address and nothing else --
/// never a display name, and never an email a provider merely claimed on somebody's behalf.
pub(crate) async fn create_person_principal_on(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
    user_id: Uuid,
    display_label: &str,
    email: &str,
) -> AppResult<PrincipalId> {
    let account: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE id=$1 FOR SHARE")
        .bind(user_id)
        .fetch_optional(&mut *connection)
        .await?;
    if account.is_none() {
        return Err(AppError::NotFound("Account is unavailable".into()));
    }
    lock_principal_company_on(connection, company_id).await?;
    let qualified = account_email_identity(email)?;

    let principal_id =
        person::resolve_on(connection, company_id, user_id, display_label, &qualified).await?;

    super::account_identity::adopt_new_address(
        connection,
        company_id,
        principal_id,
        &qualified,
        display_label,
    )
    .await?;
    ensure_person_address_on(connection, company_id, principal_id, display_label).await?;
    super::integration::email_binding::sync_principal_email_binding_on(
        connection,
        company_id,
        principal_id,
    )
    .await?;
    super::memory::ensure_on(
        connection,
        company_id,
        crate::application::memory::NamespaceOwner::Principal(principal_id),
    )
    .await?;
    Ok(principal_id)
}

/// The most numbered suffixes tried after a derived address's base is taken (`base-2` ..).
const PERSON_ADDRESS_SUFFIXES: u32 = 50;

/// Give a person principal its one address in the company unless it already has one.
///
/// A fresh member and a promoted outsider are given one derived from their account name; a
/// person who already has one (a repeated join) keeps it, and someone who left and rejoined lost
/// theirs on demotion and gets a fresh one. A taken base moves to the next suffix rather than
/// failing the join, up to an explicit bound: `base`, `base-2` .. `base-50`, then one random
/// suffix, then a conflict.
async fn ensure_person_address_on(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
    principal_id: PrincipalId,
    username: &str,
) -> AppResult<()> {
    let existing: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM addresses WHERE company_id = $1 AND principal_id = $2)",
    )
    .bind(company_id)
    .bind(principal_id.as_uuid())
    .fetch_one(&mut *connection)
    .await
    .map_err(AppError::from)?;
    if existing {
        return Ok(());
    }
    let base = person_address_base(username);
    let random = format!("{base}-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let candidates = std::iter::once(base.clone())
        .chain((2..=PERSON_ADDRESS_SUFFIXES).map(|n| format!("{base}-{n}")))
        .chain(std::iter::once(random));
    for candidate in candidates {
        let written: Option<String> = sqlx::query_scalar(
            "INSERT INTO addresses (company_id, slug, target_kind, principal_id, is_primary) \
             VALUES ($1, $2, 'principal', $3, true) \
             ON CONFLICT (company_id, slug) DO NOTHING RETURNING slug::text",
        )
        .bind(company_id)
        .bind(&candidate)
        .bind(principal_id.as_uuid())
        .fetch_optional(&mut *connection)
        .await
        .map_err(AppError::from)?;
        if written.is_some() {
            return Ok(());
        }
    }
    Err(AppError::Conflict(format!(
        "No free address could be derived from '{base}' in this company."
    )))
}

/// The company's one system principal: the platform itself, as an author.
///
/// A schedule that runs for nobody in particular and an approval note are said by the platform,
/// not by a mailbox, so they are attributed here rather than to a synthesized channel address.
/// Idempotent by `principals_company_system_key`, so every such message across the company's whole
/// history is attributed to the same actor.
pub(crate) async fn ensure_system_principal_on(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
) -> AppResult<PrincipalId> {
    let id = PrincipalId::random();
    let stored: Uuid = sqlx::query_scalar(
        r#"INSERT INTO principals (id, company_id, kind, display_label)
           VALUES ($1, $2, 'system', 'System')
           ON CONFLICT (company_id) WHERE kind = 'system'
           DO UPDATE SET updated_at = CURRENT_TIMESTAMP
           RETURNING id"#,
    )
    .bind(id.as_uuid())
    .bind(company_id)
    .fetch_one(&mut *connection)
    .await
    .map_err(AppError::from)?;
    Ok(PrincipalId::new(stored))
}

async fn lock_principal_company_on(
    connection: &mut sqlx::PgConnection,
    company: Uuid,
) -> AppResult<()> {
    let found: Option<Uuid> = sqlx::query_scalar("SELECT id FROM companies WHERE id=$1 FOR SHARE")
        .bind(company)
        .fetch_optional(connection)
        .await?;
    found
        .map(|_| ())
        .ok_or_else(|| AppError::NotFound("Company is unavailable".into()))
}

pub(crate) async fn create_agent_principal_on(
    connection: &mut sqlx::PgConnection,
    company_id: Uuid,
    agent_id: Uuid,
    display_label: &str,
) -> AppResult<PrincipalId> {
    // Before an existing principal's UPSERT: deletion takes this same prefix first.
    lock_principal_company_on(connection, company_id).await?;
    let agent: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM agents WHERE company_id=$1 AND id=$2 FOR SHARE")
            .bind(company_id)
            .bind(agent_id)
            .fetch_optional(&mut *connection)
            .await?;
    if agent.is_none() {
        return Err(AppError::NotFound("Agent is unavailable".into()));
    }
    let id = PrincipalId::random();
    let stored: Uuid = sqlx::query_scalar(
        r#"INSERT INTO principals (id, company_id, kind, agent_id, display_label)
           VALUES ($1, $2, 'agent', $3, $4)
           ON CONFLICT (company_id, agent_id) WHERE agent_id IS NOT NULL
           DO UPDATE SET display_label = EXCLUDED.display_label,
                         updated_at = CURRENT_TIMESTAMP
           RETURNING id"#,
    )
    .bind(id.as_uuid())
    .bind(company_id)
    .bind(agent_id)
    .bind(display_label)
    .fetch_one(&mut *connection)
    .await
    .map_err(AppError::from)?;
    let principal = PrincipalId::new(stored);
    super::memory::ensure_on(
        connection,
        company_id,
        crate::application::memory::NamespaceOwner::Principal(principal),
    )
    .await?;
    Ok(principal)
}

#[derive(sqlx::FromRow)]
struct IdentityAccessRow {
    principal_id: Uuid,
    status: String,
    membership: Option<String>,
    access_level: Option<i16>,
}
#[derive(sqlx::FromRow)]
struct UserAccessRow {
    principal_id: Uuid,
    email_proved: bool,
    membership: String,
    access_level: i16,
}
pub(super) fn reader_level(
    principal: impl std::fmt::Display,
    membership: CompanyMembership,
    stored: Option<i16>,
) -> AppResult<crate::entities::access_level::AccessLevel> {
    use crate::entities::access_level::AccessLevel;
    if membership == CompanyMembership::None {
        return Ok(AccessLevel::PUBLIC);
    }
    let stored = stored
        .ok_or_else(|| AppError::Internal(format!("Missing stored principal level {principal}")))?;
    let level = AccessLevel::try_from(stored).map_err(|error| {
        AppError::Internal(format!(
            "Invalid stored principal level {principal}: {error}"
        ))
    })?;
    if membership.is_owner() && level != AccessLevel::MAX {
        return Err(AppError::Internal(format!(
            "Invalid stored owner level {principal}"
        )));
    }
    Ok(level)
}

#[async_trait]
impl IdentityDirectory for PostgresPersistence {
    async fn resolve_or_create_external_identity(
        &self,
        company_id: Uuid,
        observation: IdentityObservation,
    ) -> AppResult<IdentityResolution> {
        let mut transaction = self.pool.begin().await.map_err(AppError::from)?;
        // Serialize only contenders for this tenant-qualified identity. This prevents the usual
        // insert-principal/lose-identity-upsert race from leaking an orphan external principal.
        let created =
            resolve_or_create_external_identity_on(&mut transaction, company_id, observation)
                .await?;
        transaction.commit().await.map_err(AppError::from)?;
        Ok(created)
    }
}

pub(super) fn membership_from_db(value: Option<&str>) -> AppResult<CompanyMembership> {
    match value {
        Some("owner") => Ok(CompanyMembership::Owner),
        Some("admin") => Ok(CompanyMembership::Admin),
        Some("member") => Ok(CompanyMembership::Member),
        None => Ok(CompanyMembership::None),
        Some(other) => Err(AppError::Internal(format!(
            "Invalid company membership role '{other}'"
        ))),
    }
}

#[async_trait]
impl PrincipalAccessPersistence for PostgresPersistence {
    async fn direct_inboxes(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        limit: usize,
    ) -> AppResult<Vec<crate::application::ports::participant::DirectInbox>> {
        #[derive(sqlx::FromRow)]
        struct InboxDb {
            #[sqlx(flatten)]
            principal: PrincipalDb,
            slug: Option<String>,
        }
        let rows = sqlx::query_as::<_, InboxDb>(
            "SELECT target.id,target.company_id,target.kind,target.user_id,target.agent_id, \
             target.display_label,target.created_at,target.updated_at,target.open_to_public, \
             target.settings_revision,target.historical_person_user_id,address.slug \
             FROM principals AS target \
             LEFT JOIN addresses AS address ON address.company_id=target.company_id \
               AND address.principal_id=target.id \
             WHERE target.company_id=$1 AND direct_inbox_can_open($1,target.id, \
               (SELECT viewer.id FROM principals AS viewer \
                WHERE viewer.company_id=$1 AND viewer.user_id=$2 AND viewer.kind='person')) \
             ORDER BY lower(target.display_label),target.id LIMIT $3",
        )
        .bind(company_id)
        .bind(user_id)
        .bind(limit.min(201) as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(crate::application::ports::participant::DirectInbox {
                    principal: Principal::try_from(row.principal)?,
                    slug: row.slug.map(Into::into),
                })
            })
            .collect()
    }

    async fn can_open_direct_inbox(
        &self,
        company_id: Uuid,
        target: PrincipalId,
        user_id: Uuid,
    ) -> AppResult<bool> {
        let allowed: bool = sqlx::query_scalar(
            "SELECT direct_inbox_can_open($1, $2, \
              (SELECT viewer.id FROM principals AS viewer \
                WHERE viewer.company_id = $1 AND viewer.user_id = $3 AND viewer.kind = 'person'))",
        )
        .bind(company_id)
        .bind(target.as_uuid())
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(allowed)
    }

    async fn principal_by_id(
        &self,
        company_id: Uuid,
        principal_id: PrincipalId,
    ) -> AppResult<Option<Principal>> {
        sqlx::query_as::<_, PrincipalDb>(&format!(
            "{PRINCIPAL_SELECT} WHERE company_id = $1 AND id = $2"
        ))
        .bind(company_id)
        .bind(principal_id.as_uuid())
        .fetch_optional(&self.pool)
        .await?
        .map(Principal::try_from)
        .transpose()
    }

    async fn access_context_for_identity(
        &self,
        company_id: Uuid,
        identity: &QualifiedIdentity,
    ) -> AppResult<PrincipalAccessContext> {
        let row = sqlx::query_as::<_, IdentityAccessRow>(
            r#"SELECT principal.id AS principal_id, identity.status,
                      CASE WHEN company.user_id = principal.user_id THEN 'owner' ELSE member.role END AS membership,
                      member.access_level::smallint AS access_level
               FROM participant_identities AS identity
               JOIN principals AS principal ON (principal.company_id, principal.id) = (identity.company_id, identity.principal_id)
               JOIN companies AS company ON company.id = principal.company_id
               LEFT JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS member ON true
               WHERE identity.company_id=$1 AND identity.transport=$2 AND identity.namespace=$3 AND identity.subject=$4"#)
            .bind(company_id).bind(identity.transport().as_str()).bind(identity.namespace().as_str())
            .bind(identity.subject().as_str()).fetch_optional(&self.pool).await?;
        let Some(row) = row else {
            return Ok(PrincipalAccessContext {
                principal_id: None,
                membership: CompanyMembership::None,
                access_level: crate::entities::access_level::AccessLevel::PUBLIC,
                grant_authority: PrincipalGrantAuthority::Available,
            });
        };
        let status = IdentityStatus::from_str(&row.status)
            .map_err(|error| AppError::Internal(error.to_string()))?;
        if status == IdentityStatus::Observed {
            return Ok(PrincipalAccessContext::external(PrincipalId::new(
                row.principal_id,
            )));
        }
        let membership = membership_from_db(row.membership.as_deref())?;
        Ok(PrincipalAccessContext {
            principal_id: Some(PrincipalId::new(row.principal_id)),
            membership,
            access_level: reader_level(row.principal_id, membership, row.access_level)?,
            grant_authority: PrincipalGrantAuthority::Available,
        })
    }

    async fn access_context_for_user(
        &self,
        company_id: Uuid,
        user_id: Uuid,
    ) -> AppResult<Option<PrincipalAccessContext>> {
        let row = sqlx::query_as::<_, UserAccessRow>(
            r#"SELECT principal.id AS principal_id, account.email_verified_at IS NOT NULL AS email_proved,
                      CASE WHEN company.user_id = principal.user_id THEN 'owner' ELSE member.role END AS membership,
                      member.access_level::smallint AS access_level
               FROM principals AS principal
               JOIN users AS account ON account.id=principal.user_id
               JOIN companies AS company ON company.id=principal.company_id
               JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS member ON true
               WHERE principal.company_id=$1 AND principal.user_id=$2"#)
            .bind(company_id).bind(user_id).fetch_optional(&self.pool).await?;
        row.map(|row| {
            let membership = membership_from_db(Some(&row.membership))?;
            Ok(PrincipalAccessContext {
                principal_id: Some(PrincipalId::new(row.principal_id)),
                membership,
                access_level: reader_level(row.principal_id, membership, Some(row.access_level))?,
                grant_authority: if row.email_proved {
                    PrincipalGrantAuthority::Available
                } else {
                    PrincipalGrantAuthority::WithheldUnverifiedEmail
                },
            })
        })
        .transpose()
    }
}

#[async_trait]
impl ParticipantIdentityLinker for PostgresPersistence {
    async fn link_verified_identity(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        identity: &QualifiedIdentity,
        display_label: Option<&str>,
        claimed_email: Option<&str>,
    ) -> AppResult<PrincipalIdentity> {
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;

        let member: Option<Uuid> = sqlx::query_scalar(
            r#"SELECT p.id
                 FROM principals AS p
                 JOIN LATERAL public.membership_of(p.user_id, p.company_id) AS m ON true
                WHERE p.company_id = $1
                  AND p.user_id = $2
                  AND p.kind = 'person'"#,
        )
        .bind(company_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::from)?;
        let Some(principal_uuid) = member else {
            return Err(AppError::Forbidden(
                "Only active members of this company may link an external messaging identity."
                    .into(),
            ));
        };
        let principal_id = PrincipalId::new(principal_uuid);

        lock_identity_key(&mut tx, company_id, identity).await?;

        if let Some(existing) = load_resolution(&mut tx, company_id, identity).await?
            && existing.identity.status == IdentityStatus::Verified
            && existing.principal.id != principal_id
        {
            return Err(AppError::Conflict(
                "That external messaging identity is already linked to another account.".into(),
            ));
        }

        let label = checked_label(
            display_label.map(ToOwned::to_owned),
            identity.subject().as_str(),
        )?;
        let claimed_identity = claimed_email
            .and_then(|raw| EmailIdentity::parse(EmailAddress::from(raw)).ok())
            .map(EmailIdentity::qualify_default);
        let claims = match claimed_identity {
            Some(email) => IdentityClaimMetadata::provider_profile(Some(email)),
            None => IdentityClaimMetadata::account(),
        };
        let claims_json =
            serde_json::to_value(&claims).map_err(|error| AppError::Internal(error.to_string()))?;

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
        .bind(principal_id.as_uuid())
        .bind(identity.transport().as_str())
        .bind(identity.namespace().as_str())
        .bind(identity.subject().as_str())
        .bind(&label)
        .bind(&claims_json)
        .fetch_one(&mut *tx)
        .await
        .map_err(AppError::from)?;

        tx.commit().await.map_err(AppError::from)?;
        row.try_into()
    }

    async fn record_provider_profile_claim(
        &self,
        company_id: Uuid,
        identity: &QualifiedIdentity,
        display_label: Option<&str>,
        claimed_email: Option<&str>,
    ) -> AppResult<IdentityResolution> {
        let claimed_identity = claimed_email
            .and_then(|raw| EmailIdentity::parse(EmailAddress::from(raw)).ok())
            .map(EmailIdentity::qualify_default);
        let observation = IdentityObservation {
            identity: identity.clone(),
            display_label: display_label.map(ToOwned::to_owned),
            claim_metadata: IdentityClaimMetadata::provider_profile(claimed_identity),
            provenance: IdentityProvenance::ProviderProfileClaim,
        };
        let mut tx = self.pool.begin().await.map_err(AppError::from)?;
        let resolution =
            resolve_or_create_external_identity_on(&mut tx, company_id, observation).await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(resolution)
    }

    async fn list_verified_identities_for_user(
        &self,
        company_id: Uuid,
        user_id: Uuid,
    ) -> AppResult<Vec<PrincipalIdentity>> {
        let rows = sqlx::query_as::<_, IdentityDb>(
            r#"SELECT pi.id, pi.company_id, pi.principal_id, pi.transport, pi.namespace,
                      pi.subject, pi.display_label, pi.status, pi.claim_metadata, pi.provenance,
                      pi.created_at, pi.updated_at
                 FROM participant_identities AS pi
                 JOIN principals AS p
                   ON (p.company_id, p.id) = (pi.company_id, pi.principal_id)
                WHERE p.company_id = $1
                  AND p.user_id = $2
                  AND p.kind = 'person'
                  AND pi.status = 'verified'
                ORDER BY pi.transport ASC, pi.created_at ASC"#,
        )
        .bind(company_id)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(AppError::from)?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    async fn unlink_verified_identity(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        transport: TransportKind,
        namespace: &IdentityNamespace,
        subject: &IdentitySubject,
    ) -> AppResult<bool> {
        if transport == TransportKind::Email {
            return Err(AppError::BadRequest(
                "Account email identities cannot be unlinked through the external transport route."
                    .into(),
            ));
        }
        let affected = sqlx::query(
            r#"DELETE FROM participant_identities AS pi
                USING principals AS p
                WHERE pi.company_id = p.company_id
                  AND pi.principal_id = p.id
                  AND p.company_id = $1
                  AND p.user_id = $2
                  AND p.kind = 'person'
                  AND pi.transport = $3
                  AND pi.namespace = $4
                  AND pi.subject = $5
                  AND pi.status = 'verified'"#,
        )
        .bind(company_id)
        .bind(user_id)
        .bind(transport.as_str())
        .bind(namespace.as_str())
        .bind(subject.as_str())
        .execute(&self.pool)
        .await
        .map_err(AppError::from)?
        .rows_affected();
        Ok(affected == 1)
    }

    async fn find_verified_principal_for_identity(
        &self,
        company_id: Uuid,
        identity: &QualifiedIdentity,
    ) -> AppResult<
        Option<(
            Principal,
            Option<crate::entities::value_objects::ChannelSlug>,
        )>,
    > {
        #[derive(sqlx::FromRow)]
        struct VerifiedRow {
            #[sqlx(flatten)]
            principal: PrincipalDb,
            slug: Option<String>,
        }
        let row = sqlx::query_as::<_, VerifiedRow>(
            r#"SELECT p.id, p.company_id, p.kind, p.user_id, p.agent_id, p.display_label,
                      p.created_at, p.updated_at, p.open_to_public, p.settings_revision,
                      p.historical_person_user_id, a.slug::text AS slug
                 FROM participant_identities AS pi
                 JOIN principals AS p
                   ON (p.company_id, p.id) = (pi.company_id, pi.principal_id)
                 LEFT JOIN addresses AS a
                   ON a.company_id = p.company_id
                  AND a.principal_id = p.id
                  AND a.is_primary = true
                WHERE pi.company_id = $1
                  AND pi.transport = $2
                  AND pi.namespace = $3
                  AND pi.subject = $4
                  AND pi.status = 'verified'"#,
        )
        .bind(company_id)
        .bind(identity.transport().as_str())
        .bind(identity.namespace().as_str())
        .bind(identity.subject().as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(AppError::from)?;
        row.map(|row| {
            Ok((
                Principal::try_from(row.principal)?,
                row.slug
                    .map(crate::entities::value_objects::ChannelSlug::from),
            ))
        })
        .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::persistence::test_support::test_pool;
    use crate::application::ports::participant::IdentityObservation;
    use crate::entities::company::CompanyAccess;
    use crate::use_cases::company::{CompanyPersistence, CompanyWrite};
    use crate::use_cases::user::UserPersistence;
    use std::sync::Arc;

    /// One company with a fresh owner, named uniquely because the whole suite shares a database.
    async fn company(persistence: &PostgresPersistence, label: &str) -> (Uuid, Uuid) {
        let suffix = Uuid::new_v4().simple().to_string();
        let username = format!("{label}_{suffix}");
        let email = format!("{username}@example.com");
        persistence
            .create_user(&username, &email, "hash")
            .await
            .unwrap();
        let owner = persistence.get_by_email(&email).await.unwrap().unwrap();
        let company = CompanyPersistence::create(
            persistence,
            owner.id,
            CompanyWrite {
                name: format!("{label} Corp"),
                slug: format!("{label}-{suffix}"),
                ..CompanyWrite::default()
            },
        )
        .await
        .unwrap();
        (company.id, owner.id)
    }

    fn email_identity(address: &str) -> QualifiedIdentity {
        EmailIdentity::parse(EmailAddress::from(address))
            .unwrap()
            .qualify_default()
    }

    fn observation(identity: QualifiedIdentity) -> IdentityObservation {
        IdentityObservation {
            identity,
            display_label: None,
            claim_metadata: IdentityClaimMetadata::observation(),
            provenance: IdentityProvenance::TransportIngress,
        }
    }

    /// Every table in the model is keyed by `(company_id, ...)` and references its parent the same
    /// way, so a row that names another tenant's principal, channel or thread cannot be written at
    /// all -- the check is a foreign key, not application code that could be bypassed.
    #[tokio::test]
    async fn the_database_rejects_every_cross_tenant_participant_row() {
        let Some(pool) = test_pool().await else {
            return;
        };
        let persistence = PostgresPersistence::new(pool.clone());
        let (company_a, owner_a) = company(&persistence, "tenanta").await;
        let (company_b, _) = company(&persistence, "tenantb").await;

        let outsider = persistence
            .resolve_or_create_external_identity(
                company_a,
                observation(email_identity("outsider@partner.test")),
            )
            .await
            .unwrap();

        // A person principal in company B cannot name company A's owner: the composite key points
        // at root membership, where that pair does not exist.
        let cross_tenant_person = sqlx::query(
            r#"INSERT INTO principals (id, company_id, kind, user_id, display_label)
               VALUES ($1, $2, 'person', $3, 'Impostor')"#,
        )
        .bind(Uuid::new_v4())
        .bind(company_b)
        .bind(owner_a)
        .execute(&pool)
        .await;
        assert!(cross_tenant_person.is_err());

        // An identity in company B cannot attach itself to company A's principal.
        let cross_tenant_identity = sqlx::query(
            r#"INSERT INTO participant_identities
                   (id, company_id, principal_id, transport, namespace, subject, status,
                    claim_metadata, provenance)
               VALUES ($1, $2, $3, 'email', 'email', 'stolen@partner.test', 'observed',
                       '{"kind":"observation","version":1}'::jsonb, 'transport_ingress')"#,
        )
        .bind(Uuid::new_v4())
        .bind(company_b)
        .bind(outsider.principal.id.as_uuid())
        .execute(&pool)
        .await;
        assert!(cross_tenant_identity.is_err());

        // Neither can a channel grant nor a thread participant reach across the boundary.
        let cross_tenant_grant = sqlx::query(
            r#"INSERT INTO channel_principal_grants
                   (company_id, channel_id, principal_id, capability, provenance)
               VALUES ($1, $2, $3, 'participate', 'configured_allowlist')"#,
        )
        .bind(company_b)
        .bind(Uuid::new_v4())
        .bind(outsider.principal.id.as_uuid())
        .execute(&pool)
        .await;
        assert!(cross_tenant_grant.is_err());

        let cross_tenant_thread_principal = sqlx::query(
            r#"INSERT INTO thread_principals
                   (company_id, channel_id, thread_id, principal_id, role)
               VALUES ($1, $2, $3, $4, 'participant')"#,
        )
        .bind(company_b)
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(outsider.principal.id.as_uuid())
        .execute(&pool)
        .await;
        assert!(cross_tenant_thread_principal.is_err());
    }

    /// The resolver is the only writer of external identities precisely so that a burst of mail
    /// from one new correspondent cannot leave duplicate principals behind.
    #[tokio::test]
    async fn concurrent_observation_of_one_identity_creates_one_principal() {
        let Some(pool) = test_pool().await else {
            return;
        };
        let persistence = Arc::new(PostgresPersistence::new(pool.clone()));
        let (company_id, _) = company(&persistence, "racers").await;
        let identity = email_identity("first-time@partner.test");

        let mut racers = tokio::task::JoinSet::new();
        for _ in 0..8 {
            let persistence = persistence.clone();
            let identity = identity.clone();
            racers.spawn(async move {
                persistence
                    .resolve_or_create_external_identity(company_id, observation(identity))
                    .await
            });
        }

        let mut resolved = Vec::new();
        while let Some(joined) = racers.join_next().await {
            resolved.push(joined.unwrap().unwrap());
        }
        assert_eq!(resolved.len(), 8);
        let first = resolved[0].principal.id;
        assert!(
            resolved
                .iter()
                .all(|resolution| resolution.principal.id == first),
            "every contender resolves to the same principal"
        );

        let principals: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM principals WHERE company_id = $1 AND kind = 'external'",
        )
        .bind(company_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(principals, 1);
        let identities: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM participant_identities WHERE company_id = $1")
                .bind(company_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        // The owner's own account identity is the other row.
        assert_eq!(identities, 2);
    }

    /// A subject is only unique inside its namespace. Two Slack workspaces can hand out the same
    /// user id, and those are two people.
    #[tokio::test]
    async fn the_same_subject_in_two_namespaces_does_not_collide() {
        let Some(pool) = test_pool().await else {
            return;
        };
        let persistence = PostgresPersistence::new(pool);
        let (company_id, _) = company(&persistence, "namespaces").await;

        let in_workspace = |workspace: &str| {
            QualifiedIdentity::new(
                TransportKind::Slack,
                IdentityNamespace::parse(workspace).unwrap(),
                IdentitySubject::parse("U012ABC").unwrap(),
            )
        };
        let one = persistence
            .resolve_or_create_external_identity(company_id, observation(in_workspace("T-one")))
            .await
            .unwrap();
        let other = persistence
            .resolve_or_create_external_identity(company_id, observation(in_workspace("T-other")))
            .await
            .unwrap();

        assert_ne!(one.principal.id, other.principal.id);
        assert_ne!(one.identity.id, other.identity.id);
    }

    /// A provider's claim about somebody's email address is recorded and then ignored: it does not
    /// find the account principal that owns that address, and it confers none of its membership.
    #[tokio::test]
    async fn a_profile_email_claim_neither_merges_a_principal_nor_grants_access() {
        let Some(pool) = test_pool().await else {
            return;
        };
        let persistence = PostgresPersistence::new(pool);
        let (company_id, owner_id) = company(&persistence, "claims").await;

        let owner_context = persistence
            .access_context_for_user(company_id, owner_id)
            .await
            .unwrap()
            .expect("company creation gives its owner a principal");
        assert_eq!(owner_context.membership, CompanyMembership::Owner);
        let owner_email: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
            .bind(owner_id)
            .fetch_one(&persistence.pool)
            .await
            .unwrap();

        let claimant = persistence
            .resolve_or_create_external_identity(
                company_id,
                IdentityObservation {
                    identity: QualifiedIdentity::new(
                        TransportKind::Slack,
                        IdentityNamespace::parse("T-claims").unwrap(),
                        IdentitySubject::parse("U-claimant").unwrap(),
                    ),
                    display_label: Some("Definitely The Owner".into()),
                    claim_metadata: IdentityClaimMetadata::provider_profile(Some(
                        EmailIdentity::parse(EmailAddress::from(owner_email.clone()))
                            .unwrap()
                            .qualify_default(),
                    )),
                    provenance: IdentityProvenance::ProviderProfileClaim,
                },
            )
            .await
            .unwrap();

        assert_ne!(
            claimant.principal.id,
            owner_context.principal_id.unwrap(),
            "a claimed profile email must not resolve onto the account principal"
        );
        assert_eq!(claimant.principal.kind, PrincipalKind::External);

        let claimed_context = persistence
            .access_context_for_identity(
                company_id,
                &QualifiedIdentity::new(
                    TransportKind::Slack,
                    IdentityNamespace::parse("T-claims").unwrap(),
                    IdentitySubject::parse("U-claimant").unwrap(),
                ),
            )
            .await
            .unwrap();
        assert_eq!(claimed_context.membership, CompanyMembership::None);

        // The real mailbox still belongs to the owner, so email keeps working as one identity.
        let by_email = persistence
            .access_context_for_identity(company_id, &email_identity(&owner_email))
            .await
            .unwrap();
        assert_eq!(by_email.membership, CompanyMembership::Owner);
        assert_eq!(by_email.principal_id, owner_context.principal_id);

        // And company access itself is unchanged by the claim.
        let access: Option<CompanyAccess> = persistence
            .company_access(owner_id, company_id)
            .await
            .unwrap();
        assert!(access.is_some_and(|access| access.membership.is_owner()));
    }
}
