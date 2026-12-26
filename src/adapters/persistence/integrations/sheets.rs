//! Custody-owned storage and owner authority checks for verified Google Sheets files.
use super::{
    PostgresVault,
    accounts::{AccountRead, load, lock_owner, read_lock_owner},
    storage_error,
};
use crate::{application::integrations::VerifiedOwner, domain::integrations::*};
use chrono::{DateTime, Utc};
use sqlx::PgConnection;

#[derive(sqlx::FromRow)]
struct VerifiedSheetRow {
    spreadsheet_id: String,
    title: String,
    verified_at: DateTime<Utc>,
}

impl VerifiedSheetRow {
    fn decode(self) -> IntegrationResult<VerifiedSpreadsheet> {
        VerifiedSpreadsheet::new(
            SpreadsheetId::parse(self.spreadsheet_id)?,
            self.title,
            self.verified_at,
        )
    }
}

pub(super) async fn pending_owner_teardown(
    db: &mut PgConnection,
    owner: &AccountOwner,
) -> IntegrationResult<()> {
    let denied: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM integration_teardown_intents
         WHERE owner_namespace=$1 AND owner_subject=$2 AND kind='owner' AND state IN ('pending','failed'))",
    )
    .bind(owner.namespace.as_str())
    .bind(owner.subject.as_str())
    .fetch_one(db)
    .await
    .map_err(storage_error)?;
    if denied {
        return Err(IntegrationError::Denied);
    }
    Ok(())
}

impl PostgresVault {
    pub(super) async fn owner_sheets_guard(
        &self,
        owner: &AccountOwner,
        account_id: AccountId,
        expected: AuthorizationRevision,
        generation: Option<CredentialGeneration>,
    ) -> IntegrationResult<()> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        read_lock_owner(&mut tx, owner).await?;
        pending_owner_teardown(&mut tx, owner).await?;
        let row = load(&mut tx, owner, account_id, AccountRead::Metadata).await?;
        let current_generation = CredentialGeneration::new(row.credential_generation)?;
        let account = row.decode()?;
        if account.provider_id.as_str() != "google"
            || account.auth_config_id.as_str() != "sheets_mcp"
            || account.status != AccountStatus::Ready
        {
            return Err(IntegrationError::Denied);
        }
        if account.authorization_revision != expected {
            return Err(IntegrationError::Conflict);
        }
        let app = AppId::parse("sheets_mcp")?;
        self.require_screening_acceptance(&mut tx, account.id, &app)
            .await?;
        if let Some(expected_gen) = generation {
            let pending_renewal: bool = sqlx::query_scalar(
                "SELECT renewal_attempt_id IS NOT NULL FROM integration_accounts WHERE id=$1",
            )
            .bind(account.id.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(storage_error)?;
            if current_generation != expected_gen || pending_renewal {
                return Err(IntegrationError::Conflict);
            }
        }
        tx.commit().await.map_err(storage_error)?;
        Ok(())
    }

    pub(super) async fn list_verified_spreadsheets_inner(
        &self,
        owner: &AccountOwner,
        account_id: AccountId,
    ) -> IntegrationResult<Vec<VerifiedSpreadsheet>> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        read_lock_owner(&mut tx, owner).await?;
        let account = load(&mut tx, owner, account_id, AccountRead::Metadata)
            .await?
            .decode()?;
        if account.provider_id.as_str() != "google"
            || account.auth_config_id.as_str() != "sheets_mcp"
        {
            return Err(IntegrationError::Denied);
        }
        if account.status != AccountStatus::Ready {
            tx.commit().await.map_err(storage_error)?;
            return Ok(Vec::new());
        }
        let rows = sqlx::query_as::<_, VerifiedSheetRow>(
            "SELECT spreadsheet_id, title, verified_at
             FROM integration_account_sheets
             WHERE owner_namespace=$1 AND owner_subject=$2 AND account_id=$3
               AND account_authorization=$4
             ORDER BY title, spreadsheet_id
             LIMIT 256",
        )
        .bind(owner.namespace.as_str())
        .bind(owner.subject.as_str())
        .bind(account.id.as_uuid())
        .bind(account.authorization_revision.get())
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_error)?;
        tx.commit().await.map_err(storage_error)?;
        rows.into_iter().map(VerifiedSheetRow::decode).collect()
    }

    pub(super) async fn remove_verified_spreadsheet_inner(
        &self,
        owner: &AccountOwner,
        account_id: AccountId,
        expected: AuthorizationRevision,
        spreadsheet_id: &SpreadsheetId,
    ) -> IntegrationResult<()> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        lock_owner(&mut tx, owner).await?;
        let account = load(&mut tx, owner, account_id, AccountRead::Locked)
            .await?
            .decode()?;
        if account.provider_id.as_str() != "google"
            || account.auth_config_id.as_str() != "sheets_mcp"
        {
            return Err(IntegrationError::Denied);
        }
        if account.authorization_revision != expected {
            return Err(IntegrationError::Conflict);
        }
        let deleted = sqlx::query(
            "DELETE FROM integration_account_sheets
             WHERE owner_namespace=$1 AND owner_subject=$2 AND account_id=$3 AND spreadsheet_id=$4",
        )
        .bind(owner.namespace.as_str())
        .bind(owner.subject.as_str())
        .bind(account.id.as_uuid())
        .bind(spreadsheet_id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
        if deleted.rows_affected() == 0 {
            return Err(IntegrationError::NotFound);
        }
        tx.commit().await.map_err(storage_error)?;
        Ok(())
    }

    pub(crate) async fn save_verified_spreadsheets_inner(
        &self,
        owner: &VerifiedOwner,
        account_id: AccountId,
        expected: AuthorizationRevision,
        generation: CredentialGeneration,
        verified: &[VerifiedSpreadsheet],
    ) -> IntegrationResult<Vec<VerifiedSpreadsheet>> {
        let owner = owner.owner();
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        lock_owner(&mut tx, owner).await?;
        pending_owner_teardown(&mut tx, owner).await?;
        let row = load(&mut tx, owner, account_id, AccountRead::Locked).await?;
        let current_generation = CredentialGeneration::new(row.credential_generation)?;
        let account = row.decode()?;
        if account.provider_id.as_str() != "google"
            || account.auth_config_id.as_str() != "sheets_mcp"
            || account.status != AccountStatus::Ready
        {
            return Err(IntegrationError::Denied);
        }
        if account.authorization_revision != expected || current_generation != generation {
            return Err(IntegrationError::Conflict);
        }
        let app = AppId::parse("sheets_mcp")?;
        self.require_screening_acceptance(&mut tx, account.id, &app)
            .await?;
        let mut saved = Vec::with_capacity(verified.len());
        for sheet in verified {
            let row = sqlx::query_as::<_, VerifiedSheetRow>(
                "INSERT INTO integration_account_sheets
                    (owner_namespace, owner_subject, account_id, account_authorization, spreadsheet_id, title, verified_at)
                 VALUES ($1, $2, $3, $4, $5, $6, clock_timestamp())
                 ON CONFLICT (account_id, spreadsheet_id) DO UPDATE
                    SET account_authorization = EXCLUDED.account_authorization,
                        title = EXCLUDED.title,
                        verified_at = EXCLUDED.verified_at
                 RETURNING spreadsheet_id, title, verified_at",
            )
            .bind(owner.namespace.as_str())
            .bind(owner.subject.as_str())
            .bind(account.id.as_uuid())
            .bind(account.authorization_revision.get())
            .bind(sheet.spreadsheet_id.as_str())
            .bind(&sheet.title)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage_error)?;
            saved.push(row.decode()?);
        }
        tx.commit().await.map_err(storage_error)?;
        Ok(saved)
    }

    /// Custody-owned check: returns true iff every requested spreadsheet ID is currently
    /// verified on the given Ready `sheets_mcp` account at `expected_authorization`.
    pub(crate) async fn account_has_verified_sheets_on(
        db: &mut PgConnection,
        account_id: AccountId,
        expected_authorization: AuthorizationRevision,
        spreadsheet_ids: &[SpreadsheetId],
    ) -> IntegrationResult<bool> {
        if spreadsheet_ids.is_empty() {
            return Ok(false);
        }
        let mut unique: Vec<&str> = spreadsheet_ids.iter().map(SpreadsheetId::as_str).collect();
        unique.sort_unstable();
        unique.dedup();
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM integration_account_sheets AS sheet
             JOIN integration_accounts AS account
               ON account.id = sheet.account_id
              AND account.owner_namespace = sheet.owner_namespace
              AND account.owner_subject = sheet.owner_subject
             JOIN integration_owner_states AS owner
               ON owner.owner_namespace = account.owner_namespace
              AND owner.owner_subject = account.owner_subject
             WHERE sheet.account_id = $1
               AND sheet.account_authorization = $2
               AND account.authorization_revision = $2
               AND account.auth_config_id = 'sheets_mcp'
               AND account.status = 'ready'
               AND account.envelope IS NOT NULL
               AND NOT owner.retired
               AND sheet.spreadsheet_id = ANY($3)",
        )
        .bind(account_id.as_uuid())
        .bind(expected_authorization.get())
        .bind(&unique)
        .fetch_one(db)
        .await
        .map_err(storage_error)?;
        Ok(count == unique.len() as i64)
    }
}
