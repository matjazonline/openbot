use super::credentials::envelope::MeetingCredentialSlot;
use std::{collections::BTreeMap, str::FromStr, time::Instant};

use serde::Serialize;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

use super::{
    PostgresPersistence,
    credentials::{
        CredentialCipher, CredentialContext, CredentialFormat, CredentialState, WebhookSecretSlot,
    },
};
use crate::{
    app_error::{AppError, AppResult},
    entities::{
        company_resend_api::ResendApiCredentialKind,
        transport::{IntegrationCredentialKind, TransportKind},
    },
};

const CREDENTIAL_BATCH_SIZE: i64 = 100;
const CREDENTIAL_ROTATION_LOCK_ID: i64 = 0x4352_4544_524f_5441;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CredentialStatus {
    pub active_version: u32,
    pub available_versions: Vec<u32>,
    pub total_rows: u64,
    pub active_rows: u64,
    pub old_rows: u64,
    pub malformed_rows: u64,
    pub unavailable_rows: u64,
    pub versions: BTreeMap<u32, u64>,
    pub unavailable_versions: BTreeMap<u32, u64>,
}

impl CredentialStatus {
    pub fn is_valid(&self) -> bool {
        self.malformed_rows == 0 && self.unavailable_rows == 0
    }

    pub fn satisfies_required_version(&self, required_version: u32) -> bool {
        self.is_valid()
            && self.available_versions.contains(&required_version)
            && self
                .versions
                .iter()
                .all(|(version, count)| *version == required_version || *count == 0)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CredentialRotationReport {
    pub target_version: u32,
    pub scanned: u64,
    pub rotated: u64,
    pub cas_conflicts: u64,
    pub invalid_rows: u64,
    pub malformed_rows: u64,
    pub unavailable_rows: u64,
    pub batches: u64,
    pub duration_ms: u64,
    pub complete: bool,
    pub final_status: CredentialStatus,
}

/// The tables that hold a protected secret.
///
/// Status and rotation walk every one of them. A table added here but not to this list is a table
/// whose rows never rotate, and nothing else in the system would notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CredentialTable {
    MeetingApiKeys,
    MeetingWebhookSecrets,
    MeetingJoinUrls,
    MeetingConfirmationUrls,
    MeetingCaptureUploadSessions,
    MeetingExportUploadSessions,
    MeetingCalendarReplayKeys,
    IntegrationAccounts,
    ConnectAttempts,
    TypeSafeCredentials,
    WorkflowHttpCredentials,
    CompanyMcpCredentials,
    /// `company_model_connections.api_key` — the legacy `enc:v1` direct-key format.
    ModelConnections,
    /// `integration_credentials.envelope` — `enc:v2`, rotated by rewrapping the data key.
    IntegrationCredentials,
    /// `company_resend_api_integrations.api_key` and `.signing_secret` — two `enc:v2` columns of one
    /// row, walked as the two credentials they are.
    CompanyResendApiIntegrations,
    /// `memory_namespaces.credential_envelope` — one `enc:v2` client token per namespace.
    MemoryClientCredentials,
    /// `workflow_webhook_triggers.encrypted_primary_secret` — nullable `enc:v2` primary signing secret.
    WorkflowWebhookPrimarySecrets,
    /// `workflow_webhook_triggers.encrypted_secondary_secret` — nullable `enc:v2` grace-window secondary secret.
    WorkflowWebhookSecondarySecrets,
}

impl CredentialTable {
    const ALL: &'static [Self] = &[
        Self::MeetingApiKeys,
        Self::MeetingWebhookSecrets,
        Self::MeetingJoinUrls,
        Self::MeetingConfirmationUrls,
        Self::MeetingCaptureUploadSessions,
        Self::MeetingExportUploadSessions,
        Self::MeetingCalendarReplayKeys,
        Self::IntegrationAccounts,
        Self::ConnectAttempts,
        Self::TypeSafeCredentials,
        Self::WorkflowHttpCredentials,
        Self::CompanyMcpCredentials,
        Self::ModelConnections,
        Self::IntegrationCredentials,
        Self::CompanyResendApiIntegrations,
        Self::MemoryClientCredentials,
        Self::WorkflowWebhookPrimarySecrets,
        Self::WorkflowWebhookSecondarySecrets,
    ];
}

/// Where one credential lives, in the terms its own table keys it by.
///
/// Doubles as the keyset cursor: both tables are scanned in their primary-key order, so the last
/// key of a batch is exactly where the next batch starts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CredentialKey {
    Meeting {
        company_id: Uuid,
        row_id: Uuid,
        slot: MeetingCredentialSlot,
    },
    ConnectAttempt {
        id: Uuid,
    },
    IntegrationAccount {
        id: Uuid,
    },
    TypeSafeCredential {
        company_id: Uuid,
        connection_id: Uuid,
    },
    WorkflowHttpCredential {
        company_id: Uuid,
        connection_id: Uuid,
    },
    CompanyMcpCredential {
        company_id: Uuid,
        connection_id: Uuid,
    },
    MemoryClientCredential {
        company_id: Uuid,
        namespace_id: Uuid,
    },
    ModelConnection {
        company_id: Uuid,
        provider: String,
    },
    IntegrationCredential {
        company_id: Uuid,
        installation_id: Uuid,
        credential_kind: String,
    },
    /// Two secrets share one row, so the kind is part of the key -- and, being the column name, it
    /// is also what says which column a rotation writes back to.
    CompanyResendApiCredential {
        company_id: Uuid,
        kind: ResendApiCredentialKind,
    },
    WorkflowWebhookSecret {
        company_id: Uuid,
        trigger_id: Uuid,
        slot: WebhookSecretSlot,
    },
}

/// One credential row, with the format its column is written in.
///
/// The format comes from the *table*, never from the stored string: letting a value pick its own
/// reader is how a plaintext row talks its way past a validity check.
#[derive(Debug, Clone)]
struct InventoryRow {
    key: CredentialKey,
    format: CredentialFormat,
    stored: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ModelConnectionRow {
    company_id: Uuid,
    provider: String,
    api_key: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct CompanyResendApiCredentialRow {
    company_id: Uuid,
    kind: String,
    envelope: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct IntegrationCredentialRow {
    company_id: Uuid,
    installation_id: Uuid,
    credential_kind: String,
    envelope: String,
    transport: String,
}

impl From<ModelConnectionRow> for InventoryRow {
    fn from(row: ModelConnectionRow) -> Self {
        Self {
            key: CredentialKey::ModelConnection {
                company_id: row.company_id,
                provider: row.provider,
            },
            format: CredentialFormat::LegacyDirectKey,
            stored: row.api_key,
        }
    }
}

impl TryFrom<IntegrationCredentialRow> for InventoryRow {
    type Error = AppError;

    /// A transport or credential kind the current build does not know is schema drift, not a bad
    /// credential: both columns are `CHECK`-constrained, so reaching this arm means the database
    /// was edited past what this build understands. Failing the scan is the honest answer.
    fn try_from(row: IntegrationCredentialRow) -> AppResult<Self> {
        let transport = TransportKind::from_str(&row.transport).map_err(|error| {
            AppError::Internal(format!(
                "Invalid integration_installations.transport: {error}"
            ))
        })?;
        let credential_kind =
            IntegrationCredentialKind::from_str(&row.credential_kind).map_err(|error| {
                AppError::Internal(format!(
                    "Invalid integration_credentials.credential_kind: {error}"
                ))
            })?;
        Ok(Self {
            format: CredentialFormat::Envelope(CredentialContext::integration_credential(
                row.company_id,
                row.installation_id,
                transport,
                credential_kind,
            )),
            key: CredentialKey::IntegrationCredential {
                company_id: row.company_id,
                installation_id: row.installation_id,
                credential_kind: row.credential_kind,
            },
            stored: row.envelope,
        })
    }
}

impl TryFrom<CompanyResendApiCredentialRow> for InventoryRow {
    type Error = AppError;

    /// The kind comes back as the column the value was read from, so an unknown one means the
    /// unpivot below and [`ResendApiCredentialKind`] have drifted apart -- schema drift, not a bad
    /// credential, and failing the scan is the honest answer.
    fn try_from(row: CompanyResendApiCredentialRow) -> AppResult<Self> {
        let kind = ResendApiCredentialKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.as_str() == row.kind)
            .ok_or_else(|| {
                AppError::Internal(format!(
                    "Invalid company_resend_api_integrations credential kind: {}",
                    row.kind
                ))
            })?;
        Ok(Self {
            format: CredentialFormat::Envelope(CredentialContext::company_resend_api_credential(
                row.company_id,
                kind,
            )),
            key: CredentialKey::CompanyResendApiCredential {
                company_id: row.company_id,
                kind,
            },
            stored: row.envelope,
        })
    }
}

#[derive(Debug, Default)]
struct RotationTotals {
    scanned: u64,
    rotated: u64,
    cas_conflicts: u64,
    malformed_rows: u64,
    unavailable_rows: u64,
    batches: u64,
}

#[derive(Debug, Default)]
struct RotationPassOutcome {
    scanned: u64,
    rotated: u64,
    cas_conflicts: u64,
    malformed_rows: u64,
    unavailable_rows: u64,
    batches: u64,
}

#[derive(Debug, Default)]
struct RotationBatchOutcome {
    rotated: u64,
    cas_conflicts: u64,
    malformed_rows: u64,
    unavailable_rows: u64,
}

impl RotationTotals {
    fn add_pass(&mut self, pass: &RotationPassOutcome) {
        self.scanned += pass.scanned;
        self.rotated += pass.rotated;
        self.cas_conflicts += pass.cas_conflicts;
        self.malformed_rows += pass.malformed_rows;
        self.unavailable_rows += pass.unavailable_rows;
        self.batches += pass.batches;
    }
}

impl PostgresPersistence {
    pub async fn credential_status(&self) -> AppResult<CredentialStatus> {
        let cipher = self.credential_cipher()?;
        let mut connection = self.pool.acquire().await.map_err(AppError::from)?;
        credential_status_on_connection(&mut connection, cipher).await
    }

    pub async fn rotate_credentials(&self) -> AppResult<CredentialRotationReport> {
        let cipher = self.credential_cipher()?;
        let mut connection = self.pool.acquire().await.map_err(AppError::from)?;
        if !try_acquire_rotation_lock(&mut connection).await? {
            return Err(AppError::Conflict(
                "Another credential rotation currently owns the database lock".into(),
            ));
        }

        let result = rotate_locked(&mut connection, cipher).await;
        let unlock_result = release_rotation_lock(&mut connection).await;
        match (result, unlock_result) {
            (result, Ok(())) => result,
            (Err(error), Err(_)) => {
                connection.close().await.ok();
                Err(error)
            }
            (Ok(_), Err(error)) => {
                connection.close().await.ok();
                Err(error)
            }
        }
    }
}

async fn rotate_locked(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
) -> AppResult<CredentialRotationReport> {
    let started = Instant::now();
    let mut totals = RotationTotals::default();

    loop {
        let pass = run_rotation_pass(connection, cipher).await?;
        let pass_changed_rows = pass.rotated > 0;
        let pass_has_invalid_rows = pass.malformed_rows > 0 || pass.unavailable_rows > 0;
        totals.add_pass(&pass);

        if pass_changed_rows && !pass_has_invalid_rows {
            continue;
        }

        let final_status = credential_status_on_connection(connection, cipher).await?;
        let complete = final_status.is_valid() && final_status.old_rows == 0;
        if complete || pass_has_invalid_rows {
            return Ok(rotation_report(
                started,
                totals,
                complete,
                final_status,
                cipher,
            ));
        }
    }
}

fn rotation_report(
    started: Instant,
    totals: RotationTotals,
    complete: bool,
    final_status: CredentialStatus,
    cipher: &CredentialCipher,
) -> CredentialRotationReport {
    let invalid_rows = final_status.malformed_rows + final_status.unavailable_rows;
    CredentialRotationReport {
        target_version: cipher.active_version(),
        scanned: totals.scanned,
        rotated: totals.rotated,
        cas_conflicts: totals.cas_conflicts,
        invalid_rows,
        malformed_rows: final_status.malformed_rows,
        unavailable_rows: final_status.unavailable_rows,
        batches: totals.batches,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        complete,
        final_status,
    }
}

async fn run_rotation_pass(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
) -> AppResult<RotationPassOutcome> {
    let mut outcome = RotationPassOutcome::default();
    for table in CredentialTable::ALL {
        rotate_table(connection, cipher, *table, &mut outcome).await?;
    }
    Ok(outcome)
}

/// Walk one table in keyset-cursored batches, rotating what needs it.
///
/// Bounded on purpose: the batch is capped, the cursor is the primary key, and each batch commits
/// on its own, so a rotation over a large table neither loads it into memory nor holds one
/// transaction open across the whole scan.
async fn rotate_table(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
    table: CredentialTable,
    outcome: &mut RotationPassOutcome,
) -> AppResult<()> {
    let mut cursor = None;
    loop {
        let rows = fetch_credential_batch(connection, table, cursor.as_ref()).await?;
        if rows.is_empty() {
            return Ok(());
        }
        debug_assert!(rows.len() <= usize::try_from(CREDENTIAL_BATCH_SIZE).unwrap_or(usize::MAX));
        cursor = rows.last().map(|row| row.key.clone());
        outcome.batches += 1;
        outcome.scanned += rows.len() as u64;
        let batch = rotate_credential_batch(connection, cipher, rows).await?;
        outcome.rotated += batch.rotated;
        outcome.cas_conflicts += batch.cas_conflicts;
        outcome.malformed_rows += batch.malformed_rows;
        outcome.unavailable_rows += batch.unavailable_rows;
    }
}

async fn rotate_credential_batch(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
    rows: Vec<InventoryRow>,
) -> AppResult<RotationBatchOutcome> {
    let mut outcome = RotationBatchOutcome::default();
    let mut transaction = connection.begin().await.map_err(AppError::from)?;
    for row in rows {
        match cipher.classify(&row.format, &row.stored) {
            CredentialState::Active { .. } => {}
            CredentialState::Old { .. } => {
                let rotated = cipher.rotate_to_active(&row.format, &row.stored)?;
                if store_rotated_credential(&mut transaction, &row, &rotated).await? {
                    outcome.rotated += 1;
                } else {
                    outcome.cas_conflicts += 1;
                }
            }
            CredentialState::Unavailable { .. } => outcome.unavailable_rows += 1,
            CredentialState::Malformed => outcome.malformed_rows += 1,
        }
    }
    transaction.commit().await.map_err(AppError::from)?;
    Ok(outcome)
}

/// Compare-and-swap on the stored value, so a rotation that read a row before a normal writer
/// replaced it loses rather than clobbering the newer credential.
async fn store_rotated_credential(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    row: &InventoryRow,
    rotated: &str,
) -> AppResult<bool> {
    let changed = match &row.key {
        CredentialKey::Meeting { company_id, row_id, slot } => {
            let statement = match slot {
                MeetingCredentialSlot::CalendarReplayKey => "UPDATE company_meeting_settings SET encrypted_calendar_replay_key=$3 WHERE company_id=$1 AND company_id=$2 AND encrypted_calendar_replay_key=$4",
                MeetingCredentialSlot::ApiKey => "UPDATE company_meeting_settings SET encrypted_provider_api_key=$3 WHERE company_id=$1 AND provider_account_id=$2 AND encrypted_provider_api_key=$4",
                MeetingCredentialSlot::WebhookSecret => "UPDATE company_meeting_settings SET encrypted_webhook_secret=$3 WHERE company_id=$1 AND provider_account_id=$2 AND encrypted_webhook_secret=$4",
                MeetingCredentialSlot::JoinUrl => "UPDATE meeting_sessions SET encrypted_join_url=$3 WHERE company_id=$1 AND id=$2 AND encrypted_join_url=$4",
                MeetingCredentialSlot::ConfirmationUrl => "UPDATE meeting_join_confirmations SET encrypted_join_url=$3 WHERE company_id=$1 AND id=$2 AND encrypted_join_url=$4",
                MeetingCredentialSlot::CaptureUploadSession => "UPDATE meeting_objects SET encrypted_upload_session=$3 WHERE company_id=$1 AND id=$2 AND encrypted_upload_session=$4 AND kind='audio_chunk'",
                MeetingCredentialSlot::MeetingExportUploadSession => "UPDATE meeting_objects SET encrypted_upload_session=$3 WHERE company_id=$1 AND id=$2 AND encrypted_upload_session=$4 AND export_manifest_id IS NOT NULL",
            };
            sqlx::query(statement).bind(company_id).bind(row_id).bind(rotated)
                .bind(&row.stored).execute(&mut **transaction).await
        }
        CredentialKey::ConnectAttempt {id} => super::integrations::connect::inventory::rewrap(transaction,*id,&row.stored,rotated).await,
        CredentialKey::IntegrationAccount { id } => {
            super::integrations::inventory::rewrap(transaction,*id,&row.stored,rotated).await
        }

        CredentialKey::TypeSafeCredential { company_id, connection_id } => {
            sqlx::query("UPDATE company_typesafe_connections SET envelope=$3 WHERE company_id=$1 AND id=$2 AND envelope=$4")
                .bind(company_id).bind(connection_id).bind(rotated).bind(&row.stored).execute(&mut **transaction).await
        }
        CredentialKey::WorkflowHttpCredential { company_id, connection_id } => {
            sqlx::query("UPDATE workflow_http_credentials SET envelope=$3 WHERE company_id=$1 AND connection_id=$2 AND envelope=$4")
                .bind(company_id).bind(connection_id).bind(rotated).bind(&row.stored).execute(&mut **transaction).await
        }
        CredentialKey::MemoryClientCredential { company_id, namespace_id } => {
            super::memory::inventory::rewrap(transaction, *company_id, *namespace_id, &row.stored, rotated).await
        }
        CredentialKey::CompanyMcpCredential { company_id, connection_id } => {
            sqlx::query("UPDATE company_mcp_credentials SET envelope = $3 WHERE company_id = $1 AND connection_id = $2 AND envelope = $4")
                .bind(company_id).bind(connection_id).bind(rotated).bind(&row.stored).execute(&mut **transaction).await
        }

        CredentialKey::ModelConnection {
            company_id,
            provider,
        } => {
            sqlx::query(
                r#"UPDATE company_model_connections AS connection
               SET api_key = $3, updated_at = CURRENT_TIMESTAMP
               WHERE connection.company_id = $1
                 AND connection.provider = $2
                 AND connection.api_key = $4"#,
            )
            .bind(company_id)
            .bind(provider)
            .bind(rotated)
            .bind(&row.stored)
            .execute(&mut **transaction)
            .await
        }
        CredentialKey::IntegrationCredential {
            company_id,
            installation_id,
            credential_kind,
        } => {
            sqlx::query(
                r#"UPDATE integration_credentials AS credential
               SET envelope = $4, updated_at = CURRENT_TIMESTAMP
               WHERE credential.company_id = $1
                 AND credential.installation_id = $2
                 AND credential.credential_kind = $3
                 AND credential.envelope = $5"#,
            )
            .bind(company_id)
            .bind(installation_id)
            .bind(credential_kind)
            .bind(rotated)
            .bind(&row.stored)
            .execute(&mut **transaction)
            .await
        }
        CredentialKey::CompanyResendApiCredential { company_id, kind } => {
            // The column is chosen by the kind rather than interpolated from it: a column name
            // cannot be a bind parameter, and a `match` is what keeps that from becoming a format
            // string over a value read out of the database.
            let statement = match kind {
                ResendApiCredentialKind::ApiKey => {
                    r#"UPDATE company_resend_api_integrations AS integration
                       SET api_key = $2, updated_at = CURRENT_TIMESTAMP
                       WHERE integration.company_id = $1 AND integration.api_key = $3"#
                }
                ResendApiCredentialKind::SigningSecret => {
                    r#"UPDATE company_resend_api_integrations AS integration
                       SET signing_secret = $2, updated_at = CURRENT_TIMESTAMP
                       WHERE integration.company_id = $1 AND integration.signing_secret = $3"#
                }
            };
            sqlx::query(statement)
                .bind(company_id)
                .bind(rotated)
                .bind(&row.stored)
                .execute(&mut **transaction)
                .await
        }
        CredentialKey::WorkflowWebhookSecret {
            company_id,
            trigger_id,
            slot,
        } => {
            let statement = match slot {
                WebhookSecretSlot::Primary => {
                    r#"UPDATE workflow_webhook_triggers AS trigger_row
                       SET encrypted_primary_secret = $3, updated_at = CURRENT_TIMESTAMP
                       WHERE trigger_row.company_id = $1
                         AND trigger_row.id = $2
                         AND trigger_row.encrypted_primary_secret = $4"#
                }
                WebhookSecretSlot::Secondary => {
                    r#"UPDATE workflow_webhook_triggers AS trigger_row
                       SET encrypted_secondary_secret = $3, updated_at = CURRENT_TIMESTAMP
                       WHERE trigger_row.company_id = $1
                         AND trigger_row.id = $2
                         AND trigger_row.encrypted_secondary_secret = $4"#
                }
            };
            sqlx::query(statement)
                .bind(company_id)
                .bind(trigger_id)
                .bind(rotated)
                .bind(&row.stored)
                .execute(&mut **transaction)
                .await
        }
    }
    .map_err(AppError::from)?
    .rows_affected();

    Ok(changed == 1)
}

async fn credential_status_on_connection(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
) -> AppResult<CredentialStatus> {
    let mut status = CredentialStatus {
        active_version: cipher.active_version(),
        available_versions: cipher.available_versions(),
        total_rows: 0,
        active_rows: 0,
        old_rows: 0,
        malformed_rows: 0,
        unavailable_rows: 0,
        versions: BTreeMap::new(),
        unavailable_versions: BTreeMap::new(),
    };
    for table in CredentialTable::ALL {
        let mut cursor = None;
        loop {
            let rows = fetch_credential_batch(connection, *table, cursor.as_ref()).await?;
            if rows.is_empty() {
                break;
            }
            debug_assert!(
                rows.len() <= usize::try_from(CREDENTIAL_BATCH_SIZE).unwrap_or(usize::MAX)
            );
            cursor = rows.last().map(|row| row.key.clone());
            for row in rows {
                status.total_rows += 1;
                match cipher.classify(&row.format, &row.stored) {
                    CredentialState::Active { version } => {
                        status.active_rows += 1;
                        *status.versions.entry(version).or_default() += 1;
                    }
                    CredentialState::Old { version } => {
                        status.old_rows += 1;
                        *status.versions.entry(version).or_default() += 1;
                    }
                    CredentialState::Unavailable { version } => {
                        status.unavailable_rows += 1;
                        *status.versions.entry(version).or_default() += 1;
                        *status.unavailable_versions.entry(version).or_default() += 1;
                    }
                    CredentialState::Malformed => status.malformed_rows += 1,
                }
            }
        }
    }
    Ok(status)
}

/// One bounded batch of `table`, starting after `cursor` in primary-key order.
///
/// The cursor is the table's own key rather than an offset, so a scan stays O(batch) however far
/// into the table it has walked, and a row inserted behind the cursor is picked up by the next
/// full pass rather than shifting the window.
async fn fetch_credential_batch(
    connection: &mut PgConnection,
    table: CredentialTable,
    cursor: Option<&CredentialKey>,
) -> AppResult<Vec<InventoryRow>> {
    match table {
        CredentialTable::MeetingApiKeys => {
            fetch_meeting_credential_batch(connection, cursor, MeetingCredentialSlot::ApiKey).await
        }
        CredentialTable::MeetingWebhookSecrets => {
            fetch_meeting_credential_batch(connection, cursor, MeetingCredentialSlot::WebhookSecret)
                .await
        }
        CredentialTable::MeetingJoinUrls => {
            fetch_meeting_credential_batch(connection, cursor, MeetingCredentialSlot::JoinUrl).await
        }
        CredentialTable::MeetingCaptureUploadSessions => {
            fetch_meeting_credential_batch(
                connection,
                cursor,
                MeetingCredentialSlot::CaptureUploadSession,
            )
            .await
        }
        CredentialTable::MeetingCalendarReplayKeys => {
            fetch_meeting_credential_batch(
                connection,
                cursor,
                MeetingCredentialSlot::CalendarReplayKey,
            )
            .await
        }
        CredentialTable::MeetingExportUploadSessions => {
            fetch_meeting_credential_batch(
                connection,
                cursor,
                MeetingCredentialSlot::MeetingExportUploadSession,
            )
            .await
        }
        CredentialTable::MeetingConfirmationUrls => {
            fetch_meeting_credential_batch(
                connection,
                cursor,
                MeetingCredentialSlot::ConfirmationUrl,
            )
            .await
        }
        CredentialTable::ConnectAttempts => {
            let after = match cursor {
                Some(CredentialKey::ConnectAttempt { id }) => Some(*id),
                None => None,
                _ => return Err(AppError::Internal("Invalid connect rotation cursor".into())),
            };
            Ok(super::integrations::connect::inventory::page(
                connection,
                after,
                CREDENTIAL_BATCH_SIZE,
            )
            .await?
            .into_iter()
            .map(|r| InventoryRow {
                key: CredentialKey::ConnectAttempt { id: r.id },
                format: CredentialFormat::Envelope(r.context),
                stored: r.envelope,
            })
            .collect())
        }
        CredentialTable::IntegrationAccounts => {
            let after = match cursor {
                Some(CredentialKey::IntegrationAccount { id }) => Some(*id),
                None => None,
                _ => return Err(AppError::Internal("Invalid vault rotation cursor".into())),
            };
            Ok(
                super::integrations::inventory::page(connection, after, CREDENTIAL_BATCH_SIZE)
                    .await?
                    .into_iter()
                    .map(|row| InventoryRow {
                        key: CredentialKey::IntegrationAccount { id: row.id },
                        format: CredentialFormat::Envelope(row.context),
                        stored: row.envelope,
                    })
                    .collect(),
            )
        }
        CredentialTable::TypeSafeCredentials => {
            fetch_typesafe_credential_batch(connection, cursor).await
        }
        CredentialTable::WorkflowHttpCredentials => {
            fetch_http_credential_batch(connection, cursor).await
        }
        CredentialTable::CompanyMcpCredentials => {
            fetch_mcp_credential_batch(connection, cursor).await
        }
        CredentialTable::ModelConnections => fetch_model_connection_batch(connection, cursor).await,
        CredentialTable::IntegrationCredentials => {
            fetch_integration_credential_batch(connection, cursor).await
        }
        CredentialTable::CompanyResendApiIntegrations => {
            fetch_company_resend_api_credential_batch(connection, cursor).await
        }
        CredentialTable::MemoryClientCredentials => {
            let after = match cursor {
                Some(CredentialKey::MemoryClientCredential {
                    company_id,
                    namespace_id,
                }) => Some((*company_id, *namespace_id)),
                None => None,
                _ => return Err(AppError::Internal("Invalid memory rotation cursor".into())),
            };
            Ok(
                super::memory::inventory::page(connection, after, CREDENTIAL_BATCH_SIZE)
                    .await?
                    .into_iter()
                    .map(|entry| InventoryRow {
                        key: CredentialKey::MemoryClientCredential {
                            company_id: entry.company_id,
                            namespace_id: entry.namespace_id,
                        },
                        format: CredentialFormat::Envelope(entry.context),
                        stored: entry.envelope,
                    })
                    .collect(),
            )
        }
        CredentialTable::WorkflowWebhookPrimarySecrets => {
            fetch_workflow_webhook_secret_batch(connection, cursor, WebhookSecretSlot::Primary)
                .await
        }
        CredentialTable::WorkflowWebhookSecondarySecrets => {
            fetch_workflow_webhook_secret_batch(connection, cursor, WebhookSecretSlot::Secondary)
                .await
        }
    }
}

/// One bounded batch of company Resend secrets, unpivoted so that one row's two columns are two
/// credentials.
///
/// Unpivoting in SQL rather than emitting two inventory rows per fetched row is what keeps the
/// batch bound a bound: `(company_id, kind)` is a keyset over exactly the values being classified.
async fn fetch_company_resend_api_credential_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
) -> AppResult<Vec<InventoryRow>> {
    const SELECT: &str = "SELECT credential.company_id, credential.kind, credential.envelope
                            FROM (
                                SELECT company_id, 'api_key' AS kind, api_key AS envelope
                                  FROM company_resend_api_integrations
                                 UNION ALL
                                SELECT company_id, 'signing_secret', signing_secret
                                  FROM company_resend_api_integrations
                            ) AS credential";
    const ORDER: &str = "ORDER BY credential.company_id, credential.kind";
    let rows = match cursor {
        Some(CredentialKey::CompanyResendApiCredential { company_id, kind }) => {
            sqlx::query_as::<_, CompanyResendApiCredentialRow>(&format!(
                "{SELECT}
                  WHERE (credential.company_id, credential.kind) > ($1, $2)
                  {ORDER}
                  LIMIT $3"
            ))
            .bind(company_id)
            .bind(kind.as_str())
            .bind(CREDENTIAL_BATCH_SIZE)
            .fetch_all(&mut *connection)
            .await
        }
        _ => {
            sqlx::query_as::<_, CompanyResendApiCredentialRow>(&format!(
                "{SELECT} {ORDER} LIMIT $1"
            ))
            .bind(CREDENTIAL_BATCH_SIZE)
            .fetch_all(&mut *connection)
            .await
        }
    };
    rows.map_err(AppError::from)?
        .into_iter()
        .map(InventoryRow::try_from)
        .collect()
}

async fn fetch_model_connection_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
) -> AppResult<Vec<InventoryRow>> {
    const COLUMNS: &str = "connection.company_id, connection.provider, connection.api_key";
    let rows = match cursor {
        Some(CredentialKey::ModelConnection {
            company_id,
            provider,
        }) => {
            sqlx::query_as::<_, ModelConnectionRow>(&format!(
                "SELECT {COLUMNS}
                   FROM company_model_connections AS connection
                  WHERE (connection.company_id, connection.provider) > ($1, $2)
                  ORDER BY connection.company_id, connection.provider
                  LIMIT $3"
            ))
            .bind(company_id)
            .bind(provider)
            .bind(CREDENTIAL_BATCH_SIZE)
            .fetch_all(&mut *connection)
            .await
        }
        _ => {
            sqlx::query_as::<_, ModelConnectionRow>(&format!(
                "SELECT {COLUMNS}
                   FROM company_model_connections AS connection
                  ORDER BY connection.company_id, connection.provider
                  LIMIT $1"
            ))
            .bind(CREDENTIAL_BATCH_SIZE)
            .fetch_all(&mut *connection)
            .await
        }
    };
    Ok(rows
        .map_err(AppError::from)?
        .into_iter()
        .map(InventoryRow::from)
        .collect())
}

/// The installation join carries the transport, which is part of every envelope's authenticated
/// context: rotation cannot rewrap a row without knowing which account it belongs to, and reading
/// it from the row rather than assuming a literal is what keeps a second provider correct.
async fn fetch_integration_credential_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
) -> AppResult<Vec<InventoryRow>> {
    const SELECT: &str = "SELECT credential.company_id, credential.installation_id,
                                 credential.credential_kind, credential.envelope,
                                 installation.transport
                            FROM integration_credentials AS credential
                            JOIN integration_installations AS installation
                              ON installation.company_id = credential.company_id
                             AND installation.id = credential.installation_id";
    const ORDER: &str = "ORDER BY credential.company_id, credential.installation_id,
                                  credential.credential_kind";
    let rows = match cursor {
        Some(CredentialKey::IntegrationCredential {
            company_id,
            installation_id,
            credential_kind,
        }) => {
            sqlx::query_as::<_, IntegrationCredentialRow>(&format!(
                "{SELECT}
                  WHERE (credential.company_id, credential.installation_id,
                         credential.credential_kind) > ($1, $2, $3)
                  {ORDER}
                  LIMIT $4"
            ))
            .bind(company_id)
            .bind(installation_id)
            .bind(credential_kind)
            .bind(CREDENTIAL_BATCH_SIZE)
            .fetch_all(&mut *connection)
            .await
        }
        _ => {
            sqlx::query_as::<_, IntegrationCredentialRow>(&format!("{SELECT} {ORDER} LIMIT $1"))
                .bind(CREDENTIAL_BATCH_SIZE)
                .fetch_all(&mut *connection)
                .await
        }
    };
    rows.map_err(AppError::from)?
        .into_iter()
        .map(InventoryRow::try_from)
        .collect()
}

async fn try_acquire_rotation_lock(connection: &mut PgConnection) -> AppResult<bool> {
    sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(CREDENTIAL_ROTATION_LOCK_ID)
        .fetch_one(connection)
        .await
        .map_err(AppError::from)
}

async fn release_rotation_lock(connection: &mut PgConnection) -> AppResult<()> {
    let released: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .bind(CREDENTIAL_ROTATION_LOCK_ID)
        .fetch_one(connection)
        .await
        .map_err(AppError::from)?;
    if !released {
        return Err(AppError::Internal(
            "Credential rotation database lock was lost before release".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "credential_rotation_tests.rs"]
mod tests;

#[derive(sqlx::FromRow)]
struct McpCredentialRow {
    company_id: Uuid,
    connection_id: Uuid,
    envelope: String,
}

async fn fetch_http_credential_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
) -> AppResult<Vec<InventoryRow>> {
    let (company, id) = match cursor {
        None => (None, None),
        Some(CredentialKey::WorkflowHttpCredential {
            company_id,
            connection_id,
        }) => (Some(*company_id), Some(*connection_id)),
        Some(_) => return Err(AppError::Internal("HTTP credential cursor mismatch".into())),
    };
    let rows = sqlx::query_as::<_, McpCredentialRow>("SELECT company_id,connection_id,envelope FROM workflow_http_credentials WHERE $1::uuid IS NULL OR (company_id,connection_id)>($1,$2) ORDER BY company_id,connection_id LIMIT $3")
        .bind(company).bind(id).bind(CREDENTIAL_BATCH_SIZE).fetch_all(connection).await?;
    Ok(rows
        .into_iter()
        .map(|row| InventoryRow {
            key: CredentialKey::WorkflowHttpCredential {
                company_id: row.company_id,
                connection_id: row.connection_id,
            },
            format: CredentialFormat::Envelope(CredentialContext::workflow_http_credential(
                row.company_id,
                row.connection_id,
            )),
            stored: row.envelope,
        })
        .collect())
}

async fn fetch_mcp_credential_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
) -> AppResult<Vec<InventoryRow>> {
    let (company, id) = match cursor {
        None => (None, None),
        Some(CredentialKey::CompanyMcpCredential {
            company_id,
            connection_id,
        }) => (Some(*company_id), Some(*connection_id)),
        Some(_) => return Err(AppError::Internal("MCP credential cursor mismatch".into())),
    };
    let rows = sqlx::query_as::<_, McpCredentialRow>("SELECT company_id, connection_id, envelope FROM company_mcp_credentials WHERE $1::uuid IS NULL OR (company_id, connection_id) > ($1, $2) ORDER BY company_id, connection_id LIMIT $3")
        .bind(company).bind(id).bind(CREDENTIAL_BATCH_SIZE).fetch_all(connection).await?;
    Ok(rows
        .into_iter()
        .map(|row| InventoryRow {
            key: CredentialKey::CompanyMcpCredential {
                company_id: row.company_id,
                connection_id: row.connection_id,
            },
            format: CredentialFormat::Envelope(
                super::credentials::envelope::CredentialContext::company_mcp_credential(
                    row.company_id,
                    row.connection_id,
                ),
            ),
            stored: row.envelope,
        })
        .collect())
}

async fn fetch_typesafe_credential_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
) -> AppResult<Vec<InventoryRow>> {
    let (company, id) = match cursor {
        None => (None, None),
        Some(CredentialKey::TypeSafeCredential {
            company_id,
            connection_id,
        }) => (Some(*company_id), Some(*connection_id)),
        Some(_) => {
            return Err(AppError::Internal(
                "TypeSafe credential cursor mismatch".into(),
            ));
        }
    };
    let rows = sqlx::query_as::<_, McpCredentialRow>("SELECT company_id,id AS connection_id,envelope FROM company_typesafe_connections WHERE $1::uuid IS NULL OR (company_id,id)>($1,$2) ORDER BY company_id,id LIMIT $3")
        .bind(company).bind(id).bind(CREDENTIAL_BATCH_SIZE).fetch_all(connection).await?;
    Ok(rows
        .into_iter()
        .map(|row| InventoryRow {
            key: CredentialKey::TypeSafeCredential {
                company_id: row.company_id,
                connection_id: row.connection_id,
            },
            format: CredentialFormat::Envelope(CredentialContext::typesafe_credential(
                row.company_id,
                row.connection_id,
            )),
            stored: row.envelope,
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct WebhookSecretRow {
    company_id: Uuid,
    trigger_id: Uuid,
    envelope: String,
}

async fn fetch_workflow_webhook_secret_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
    slot: WebhookSecretSlot,
) -> AppResult<Vec<InventoryRow>> {
    let (company, id) = match cursor {
        None => (None, None),
        Some(CredentialKey::WorkflowWebhookSecret {
            company_id,
            trigger_id,
            slot: cursor_slot,
        }) if *cursor_slot == slot => (Some(*company_id), Some(*trigger_id)),
        Some(_) => {
            return Err(AppError::Internal(
                "Webhook trigger secret cursor mismatch".into(),
            ));
        }
    };
    let statement = match slot {
        WebhookSecretSlot::Primary => {
            "SELECT company_id, id AS trigger_id, encrypted_primary_secret AS envelope \
             FROM workflow_webhook_triggers \
             WHERE encrypted_primary_secret IS NOT NULL \
               AND ($1::uuid IS NULL OR (company_id, id) > ($1, $2)) \
             ORDER BY company_id, id LIMIT $3"
        }
        WebhookSecretSlot::Secondary => {
            "SELECT company_id, id AS trigger_id, encrypted_secondary_secret AS envelope \
             FROM workflow_webhook_triggers \
             WHERE encrypted_secondary_secret IS NOT NULL \
               AND ($1::uuid IS NULL OR (company_id, id) > ($1, $2)) \
             ORDER BY company_id, id LIMIT $3"
        }
    };
    let rows = sqlx::query_as::<_, WebhookSecretRow>(statement)
        .bind(company)
        .bind(id)
        .bind(CREDENTIAL_BATCH_SIZE)
        .fetch_all(connection)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| InventoryRow {
            key: CredentialKey::WorkflowWebhookSecret {
                company_id: row.company_id,
                trigger_id: row.trigger_id,
                slot,
            },
            format: CredentialFormat::Envelope(CredentialContext::workflow_webhook_trigger_secret(
                row.company_id,
                row.trigger_id,
                slot,
            )),
            stored: row.envelope,
        })
        .collect())
}

async fn fetch_meeting_credential_batch(
    connection: &mut PgConnection,
    cursor: Option<&CredentialKey>,
    slot: MeetingCredentialSlot,
) -> AppResult<Vec<InventoryRow>> {
    let (company, id) = match cursor {
        None => (None, None),
        Some(CredentialKey::Meeting {
            company_id,
            row_id,
            slot: previous,
        }) if *previous == slot => (Some(*company_id), Some(*row_id)),
        Some(_) => {
            return Err(AppError::Internal(
                "Meeting credential cursor mismatch".into(),
            ));
        }
    };
    let statement = match slot {
        MeetingCredentialSlot::CalendarReplayKey => {
            "SELECT company_id, company_id AS row_id, encrypted_calendar_replay_key AS envelope FROM company_meeting_settings WHERE encrypted_calendar_replay_key IS NOT NULL AND ($1::uuid IS NULL OR (company_id, company_id) > ($1, $2)) ORDER BY company_id LIMIT $3"
        }
        MeetingCredentialSlot::ApiKey => {
            "SELECT company_id, provider_account_id AS row_id, encrypted_provider_api_key AS envelope FROM company_meeting_settings WHERE encrypted_provider_api_key IS NOT NULL AND ($1::uuid IS NULL OR (company_id, provider_account_id) > ($1, $2)) ORDER BY company_id, provider_account_id LIMIT $3"
        }
        MeetingCredentialSlot::WebhookSecret => {
            "SELECT company_id, provider_account_id AS row_id, encrypted_webhook_secret AS envelope FROM company_meeting_settings WHERE encrypted_webhook_secret IS NOT NULL AND ($1::uuid IS NULL OR (company_id, provider_account_id) > ($1, $2)) ORDER BY company_id, provider_account_id LIMIT $3"
        }
        MeetingCredentialSlot::JoinUrl => {
            "SELECT company_id, id AS row_id, encrypted_join_url AS envelope FROM meeting_sessions WHERE encrypted_join_url IS NOT NULL AND ($1::uuid IS NULL OR (company_id, id) > ($1, $2)) ORDER BY company_id, id LIMIT $3"
        }
        MeetingCredentialSlot::CaptureUploadSession => {
            "SELECT company_id, id AS row_id, encrypted_upload_session AS envelope FROM meeting_objects WHERE encrypted_upload_session IS NOT NULL AND kind='audio_chunk' AND ($1::uuid IS NULL OR (company_id, id) > ($1, $2)) ORDER BY company_id,id LIMIT $3"
        }
        MeetingCredentialSlot::MeetingExportUploadSession => {
            "SELECT company_id, id AS row_id, encrypted_upload_session AS envelope FROM meeting_objects WHERE encrypted_upload_session IS NOT NULL AND export_manifest_id IS NOT NULL AND ($1::uuid IS NULL OR (company_id, id) > ($1, $2)) ORDER BY company_id,id LIMIT $3"
        }
        MeetingCredentialSlot::ConfirmationUrl => {
            "SELECT company_id, id AS row_id, encrypted_join_url AS envelope FROM meeting_join_confirmations WHERE encrypted_join_url IS NOT NULL AND ($1::uuid IS NULL OR (company_id, id) > ($1, $2)) ORDER BY company_id, id LIMIT $3"
        }
    };
    #[derive(sqlx::FromRow)]
    struct MeetingEnvelope {
        company_id: Uuid,
        row_id: Uuid,
        envelope: String,
    }
    let rows = sqlx::query_as::<_, MeetingEnvelope>(statement)
        .bind(company)
        .bind(id)
        .bind(CREDENTIAL_BATCH_SIZE)
        .fetch_all(connection)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| InventoryRow {
            key: CredentialKey::Meeting {
                company_id: row.company_id,
                row_id: row.row_id,
                slot,
            },
            format: CredentialFormat::Envelope(
                super::credentials::envelope::CredentialContext::meeting_credential(
                    row.company_id,
                    row.row_id,
                    slot,
                ),
            ),
            stored: row.envelope,
        })
        .collect())
}
