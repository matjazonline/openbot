use secrecy::{ExposeSecret, SecretString};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::meetings::ports::{MeetingProviderKind, ProviderAccount, WebhookAccount},
    domain::workflow::CompanyId,
    entities::{
        meeting::{MeetingJoinUrl, MeetingProviderAccountId, ScopedMeeting},
        value_objects::CompanySlug,
    },
};

use super::super::{
    PostgresPersistence,
    credentials::{CredentialContext, envelope::MeetingCredentialSlot},
};

pub struct MeetingProviderCredentials {
    pub id: MeetingProviderAccountId,
    pub kind: MeetingProviderKind,
    pub api_key: SecretString,
    pub webhook_secret: SecretString,
}

#[derive(sqlx::FromRow)]
struct StoredMeetingCredential {
    company_id: Uuid,
    provider_account_id: Uuid,
    provider_kind: String,
    envelope: String,
}

impl PostgresPersistence {
    /// Configure credentials independently of admission. Only the settings service may activate
    /// capture after checking provider capabilities and the installed consumers.
    pub async fn store_meeting_provider_credentials(
        &self,
        company: CompanyId,
        credentials: &MeetingProviderCredentials,
    ) -> AppResult<()> {
        let cipher = self.credential_cipher()?;
        let tid = company.as_uuid();
        let account = credentials.id.as_uuid();
        let seal = |slot, secret| {
            cipher.seal_envelope(
                &CredentialContext::meeting_credential(tid, account, slot),
                secret,
            )
        };
        let key = seal(MeetingCredentialSlot::ApiKey, &credentials.api_key)?;
        let secret = seal(
            MeetingCredentialSlot::WebhookSecret,
            &credentials.webhook_secret,
        )?;
        let mut tx = self.pool.begin().await?;
        if !super::leases::lock_company_custody(&mut tx, company).await? {
            return Err(AppError::NotFound("Meeting company is unavailable".into()));
        }
        check_provider_replacement(
            self,
            &mut tx,
            tid,
            account,
            credentials.kind,
            &credentials.api_key,
            &credentials.webhook_secret,
        )
        .await?;
        sqlx::query(
            "INSERT INTO company_meeting_settings AS settings
                 (company_id, provider_account_id, provider_kind, encrypted_provider_api_key, encrypted_webhook_secret)
             VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (company_id) DO UPDATE SET
                 provider_account_id=excluded.provider_account_id, provider_kind=excluded.provider_kind,
                 encrypted_provider_api_key=excluded.encrypted_provider_api_key,
                 encrypted_webhook_secret=excluded.encrypted_webhook_secret, revision=settings.revision+1,
                 remote_enabled=settings.remote_enabled AND settings.provider_account_id=excluded.provider_account_id
                     AND settings.provider_kind=excluded.provider_kind",
        ).bind(tid).bind(account).bind(credentials.kind.as_str()).bind(key).bind(secret)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub fn seal_meeting_join_url(
        &self,
        meeting: ScopedMeeting,
        url: &MeetingJoinUrl,
    ) -> AppResult<String> {
        self.credential_cipher()?.seal_envelope(
            &join_context(meeting),
            &SecretString::from(url.provider_value().to_owned()),
        )
    }

    pub async fn meeting_join_url(
        &self,
        meeting: ScopedMeeting,
    ) -> AppResult<Option<MeetingJoinUrl>> {
        self.open_meeting_join_on(&mut *self.pool.acquire().await?, meeting)
            .await
    }

    pub(super) async fn open_meeting_join_on(
        &self,
        tx: &mut sqlx::PgConnection,
        meeting: ScopedMeeting,
    ) -> AppResult<Option<MeetingJoinUrl>> {
        let envelope: Option<String> = sqlx::query_scalar(
            "SELECT encrypted_join_url FROM meeting_sessions WHERE (company_id,id)=($1,$2)
                AND deletion_requested_at IS NULL AND encrypted_join_url IS NOT NULL",
        )
        .bind(meeting.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .fetch_optional(tx)
        .await?;
        envelope
            .map(|stored| {
                let secret = self
                    .credential_cipher()?
                    .open_envelope(&join_context(meeting), &stored)?;
                MeetingJoinUrl::parse(secret.expose_secret())
                    .map_err(|_| AppError::Internal("Stored meeting URL is invalid".into()))
            })
            .transpose()
    }

    pub(super) async fn meeting_webhook_account(
        &self,
        slug: &CompanySlug,
    ) -> AppResult<Option<WebhookAccount>> {
        let row: Option<StoredMeetingCredential> = sqlx::query_as(
            "SELECT settings.company_id, settings.provider_account_id, settings.provider_kind,
                 settings.encrypted_webhook_secret AS envelope
             FROM companies AS company JOIN company_meeting_settings AS settings ON settings.company_id=company.id
             WHERE company.slug=$1 AND settings.provider_account_id IS NOT NULL",
        ).bind(slug.as_str()).fetch_optional(&self.pool).await?;
        row.map(|row| {
            Ok(WebhookAccount {
                company: CompanyId::new(row.company_id),
                id: MeetingProviderAccountId::new(row.provider_account_id),
                kind: provider_kind(&row.provider_kind)?,
                secret: self.open_meeting_credential(&row, MeetingCredentialSlot::WebhookSecret)?,
            })
        })
        .transpose()
    }

    pub(super) async fn meeting_provider_account(
        &self,
        company: CompanyId,
        account: MeetingProviderAccountId,
    ) -> AppResult<Option<ProviderAccount>> {
        self.meeting_provider_account_on(&mut *self.pool.acquire().await?, company, account)
            .await
    }

    pub(super) async fn meeting_provider_account_on(
        &self,
        tx: &mut sqlx::PgConnection,
        company: CompanyId,
        account: MeetingProviderAccountId,
    ) -> AppResult<Option<ProviderAccount>> {
        let row: Option<StoredMeetingCredential> = sqlx::query_as(
            "SELECT company_id, provider_account_id, provider_kind, encrypted_provider_api_key AS envelope
             FROM company_meeting_settings WHERE (company_id,provider_account_id)=($1,$2)",
        ).bind(company.as_uuid()).bind(account.as_uuid()).fetch_optional(tx).await?;
        row.map(|row| {
            Ok(ProviderAccount {
                company,
                id: account,
                kind: provider_kind(&row.provider_kind)?,
                api_key: self.open_meeting_credential(&row, MeetingCredentialSlot::ApiKey)?,
            })
        })
        .transpose()
    }

    fn open_meeting_credential(
        &self,
        row: &StoredMeetingCredential,
        slot: MeetingCredentialSlot,
    ) -> AppResult<SecretString> {
        self.credential_cipher()?.open_envelope(
            &CredentialContext::meeting_credential(row.company_id, row.provider_account_id, slot),
            &row.envelope,
        )
    }
}

fn provider_kind(code: &str) -> AppResult<MeetingProviderKind> {
    MeetingProviderKind::from_code(code)
        .ok_or_else(|| AppError::Internal("Invalid stored meeting provider kind".into()))
}

fn join_context(meeting: ScopedMeeting) -> CredentialContext {
    CredentialContext::meeting_credential(
        meeting.company.as_uuid(),
        meeting.session.as_uuid(),
        MeetingCredentialSlot::JoinUrl,
    )
}

pub(super) async fn install_provider_on(
    p: &PostgresPersistence,
    tx: &mut sqlx::PgConnection,
    company: Uuid,
    existing: Option<Uuid>,
    credentials: crate::application::meetings::dispatch::ProviderCredentials,
) -> AppResult<()> {
    use crate::adapters::meetings::webhook::validate_webhook_secret;
    let key = credentials.api_key.expose_secret();
    if key.is_empty()
        || key.len() > 1024
        || !key.bytes().all(|byte| byte.is_ascii_graphic())
        || !validate_webhook_secret(&credentials.webhook_secret)
    {
        return Err(AppError::BadRequest(
            "Invalid meeting provider credentials.".into(),
        ));
    }
    let id = existing.unwrap_or_else(Uuid::new_v4);
    check_provider_replacement(
        p,
        tx,
        company,
        id,
        credentials.kind,
        &credentials.api_key,
        &credentials.webhook_secret,
    )
    .await?;
    let cipher = p.credential_cipher()?;
    let seal = |slot, secret| {
        cipher.seal_envelope(
            &CredentialContext::meeting_credential(company, id, slot),
            secret,
        )
    };
    let api = seal(MeetingCredentialSlot::ApiKey, &credentials.api_key)?;
    let hook = seal(
        MeetingCredentialSlot::WebhookSecret,
        &credentials.webhook_secret,
    )?;
    sqlx::query(
        "UPDATE company_meeting_settings SET provider_account_id=$2,provider_kind=$3,
        encrypted_provider_api_key=$4,encrypted_webhook_secret=$5 WHERE company_id=$1",
    )
    .bind(company)
    .bind(id)
    .bind(credentials.kind.as_str())
    .bind(api)
    .bind(hook)
    .execute(tx)
    .await?;
    Ok(())
}

// Compare the protected material while holding the same custody lock as dispatch and cleanup.
// A ciphertext rewrap does not change external provider identity.
async fn check_provider_replacement(
    p: &PostgresPersistence,
    tx: &mut sqlx::PgConnection,
    company: Uuid,
    proposed_account: Uuid,
    proposed_kind: MeetingProviderKind,
    proposed_key: &SecretString,
    proposed_webhook: &SecretString,
) -> AppResult<()> {
    let current: Option<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT settings.provider_account_id,settings.provider_kind,
            settings.encrypted_provider_api_key,settings.encrypted_webhook_secret
         FROM company_meeting_settings AS settings WHERE settings.company_id=$1
           AND EXISTS(SELECT 1 FROM meeting_sessions AS session
             WHERE session.company_id=settings.company_id AND session.provider_account_id=settings.provider_account_id
               AND session.status<>'deleted') FOR UPDATE OF settings",
    ).bind(company).fetch_optional(tx).await?;
    let Some((account, kind, key, webhook)) = current else {
        return Ok(());
    };
    let refusal = || AppError::Conflict("The prior provider still owns meeting custody.".into());
    if account != proposed_account || kind != proposed_kind.as_str() {
        return Err(refusal());
    }
    let cipher = p.credential_cipher()?;
    let matches = |slot, envelope, proposed: &SecretString| -> AppResult<subtle::Choice> {
        let saved = cipher.open_envelope(
            &CredentialContext::meeting_credential(company, account, slot),
            envelope,
        )?;
        Ok(saved
            .expose_secret()
            .as_bytes()
            .ct_eq(proposed.expose_secret().as_bytes()))
    };
    if bool::from(
        matches(MeetingCredentialSlot::ApiKey, &key, proposed_key)?
            & matches(
                MeetingCredentialSlot::WebhookSecret,
                &webhook,
                proposed_webhook,
            )?,
    ) {
        Ok(())
    } else {
        Err(refusal())
    }
}
